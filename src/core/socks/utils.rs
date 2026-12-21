use std::io::{Error, ErrorKind, Result};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;

use super::{WORKERS, constants::*, types::*};
use crate::config::Ssh;

use std::sync::{Arc, atomic::Ordering::Relaxed};
use std::time::Instant;

pub(super) async fn verify_socks(addr: &str) -> Result<()> {
    let mut socket = loop {
        match TcpStream::connect(addr).await {
            Ok(socket) => break socket,
            Err(e) if e.kind() == ErrorKind::ConnectionRefused => sleep(POLL_INTERVAL).await,
            Err(e) => return Err(e),
        }
    };
    socket.write_all(&[5, 1, 0]).await?;
    if socket.read_u16().await? != 0x0500 {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub(super) async fn connect(
    addr: &str,
    target: &str,
    shutdown: &CancellationToken,
) -> Result<Process> {
    drop(TcpListener::bind(addr).await?);
    let mut child = super::guardian::start(addr, target).await?;
    let result = tokio::select! {
        biased;
        _ = shutdown.cancelled() => Err(ErrorKind::Interrupted.into()),
        status = child.child.wait() => return Err(Error::other(status?.to_string())),
        ready = timeout(READY_TIMEOUT, verify_socks(addr)) => ready.unwrap_or_else(|_| Err(ErrorKind::TimedOut.into())),
    };
    if let Err(error) = result {
        super::guardian::stop(&mut child).await?;
        return Err(error);
    }
    log::info!("{}", READY.replace("{}", addr));
    Ok(child)
}

async fn reconnect(addr: &str, target: &str, shutdown: &CancellationToken) -> Option<Process> {
    let mut delay = Duration::from_secs(1);
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => return None,
            _ = sleep(delay) => {}
        }
        match connect(addr, target, shutdown).await {
            Ok(child) => return Some(child),
            Err(_) if shutdown.is_cancelled() => return None,
            Err(e) => log::error!("{}", FAILED.replace("{}", &e.to_string())),
        }
        delay = (delay * 2).min(MAX_BACKOFF);
    }
}

pub(super) async fn supervise(mut child: Process, lane: Arc<Lane>, shutdown: CancellationToken) {
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => {
                if let Err(e) = super::guardian::stop(&mut child).await {
                    log::error!("{}", FAILED.replace("{}", &e.to_string()));
                }
                return;
            }
            _ = lane.restart.notified() => {
                if let Err(e)=super::guardian::stop(&mut child).await{log::error!("{e}")}
            }
            status = child.child.wait() => log::error!("{}", FAILED.replace("{}", &format!("{status:?}"))),
        }
        lane.ready.store(false, Relaxed);
        let Some(next) = reconnect(&lane.addr, &lane.target, &shutdown).await else {
            return;
        };
        lane.ready.store(true, Relaxed);
        child = next;
    }
}

pub(super) async fn launch(
    target: &str,
    addr: Option<String>,
    dns: bool,
    parent: &CancellationToken,
) -> Result<Worker> {
    let addr = match addr {
        Some(addr) => addr,
        None => TcpListener::bind("127.0.0.1:0")
            .await?
            .local_addr()?
            .to_string(),
    };
    let stop = parent.child_token();
    let child = connect(&addr, target, &stop).await?;
    let lane = Arc::new(Lane {
        target: target.into(),
        addr,
        dns,
        ..Default::default()
    });
    lane.ready.store(true, Relaxed);
    let task = tokio::spawn(supervise(child, lane.clone(), stop.clone()));
    Ok(Worker { lane, stop, task })
}

pub(super) async fn finish(workers: Vec<Worker>) {
    for w in &workers {
        w.stop.cancel()
    }
    for w in workers {
        if let Err(e) = w.task.await {
            log::error!("{}", FAILED.replace("{}", &e.to_string()))
        }
    }
}

pub(super) fn score(l: &Lane) -> u64 {
    l.active.load(Relaxed) as u64 * 100
        + l.latency.load(Relaxed).min(1000)
        + (l.rate.load(Relaxed) / 65536).min(500)
        + l.errors.load(Relaxed).min(10) * 100
}

fn sample(target: &str) -> Load {
    let mut load = Load::default();
    let workers = WORKERS.lock().unwrap();
    for l in workers
        .iter()
        .map(|w| &w.lane)
        .filter(|l| !l.dns && l.target == target)
    {
        load.count += 1;
        load.active += l.active.load(Relaxed);
        load.arrivals += l.arrivals.swap(0, Relaxed);
        load.latency = load.latency.max(l.latency.load(Relaxed));
        let bytes = l.bytes.load(Relaxed);
        let rate = bytes.saturating_sub(l.previous.swap(bytes, Relaxed)) / SAMPLE;
        l.rate.store(rate, Relaxed);
        load.rate += rate;
        load.errors += l.errors.swap(0, Relaxed);
    }
    load
}

pub(super) fn decision(state: &mut Policy, load: &Load, ssh: &Ssh, now: Instant) -> i8 {
    let threshold = load.count * ssh.connections_per_tunnel;
    let elevated =
        state.baseline > 0 && load.latency > state.baseline * 2 && load.active > threshold / 2;
    if load.latency > 0 {
        state.baseline = if state.baseline == 0 {
            load.latency
        } else {
            (state.baseline * 7 + load.latency) / 8
        }
    }
    state.busy = if load.active >= threshold || elevated {
        state.busy + 1
    } else {
        0
    };
    if load.count > 1
        && load.arrivals < threshold
        && load.active * 2 < (load.count - 1) * ssh.connections_per_tunnel
    {
        state.idle.get_or_insert(now);
    } else {
        state.idle = None
    }
    if state.next.is_some_and(|t| now < t) {
        return 0;
    }
    if state
        .idle
        .is_some_and(|t| now.duration_since(t).as_secs() >= ssh.idle_secs)
    {
        return -1;
    }
    if let Some(old) = state.before.take()
        && load.latency >= old.latency
        && load.rate <= old.rate
        && load.errors >= old.errors
    {
        state.next = Some(now + Duration::from_secs(ssh.cooldown_secs * 2));
        return 0;
    }
    i8::from(load.count < ssh.max_tunnels && (state.busy >= 2 || load.arrivals >= threshold * 2))
}

fn retire_idle(target: &str) -> Option<Worker> {
    let mut workers = WORKERS.lock().unwrap();
    let mut lanes = workers
        .iter()
        .enumerate()
        .filter(|(_, w)| !w.lane.dns && w.lane.target == target);
    lanes.next()?;
    let (index, w) =
        lanes.min_by_key(|(_, w)| (!w.lane.draining.load(Relaxed), w.lane.active.load(Relaxed)))?;
    w.lane.draining.store(true, Relaxed);
    if w.lane.active.load(Relaxed) != 0 {
        return None;
    }
    Some(workers.remove(index))
}

pub(super) async fn manage(target: String, ssh: Ssh, stop: CancellationToken) {
    let mut state = Policy::default();
    loop {
        tokio::select! {_=stop.cancelled()=>break,_=sleep(Duration::from_secs(SAMPLE))=>{}}
        let load = sample(&target);
        let change = decision(&mut state, &load, &ssh, Instant::now());
        if load.active * 2 >= (load.count.saturating_sub(1)) * ssh.connections_per_tunnel {
            for w in WORKERS
                .lock()
                .unwrap()
                .iter()
                .filter(|w| w.lane.target == target)
            {
                w.lane.draining.store(false, Relaxed);
            }
        }
        if change == 0 {
            continue;
        }
        state.next = Some(Instant::now() + Duration::from_secs(ssh.cooldown_secs));
        state.busy = 0;
        state.idle = None;
        if change < 0 {
            if let Some(worker) = retire_idle(&target) {
                log::info!("{} {} {}", target, worker.lane.addr, SHRINK);
                finish(vec![worker]).await
            } else {
                state.next = None;
                state.idle = Instant::now().checked_sub(Duration::from_secs(ssh.idle_secs));
            }
        } else {
            match launch(&target, None, false, &stop).await {
                Ok(worker) => {
                    log::info!("{} {} {}", target, worker.lane.addr, GROW);
                    WORKERS.lock().unwrap().push(worker);
                    state.before = Some(load);
                }
                Err(e) => log::error!("{}", FAILED.replace("{}", &e.to_string())),
            }
        }
    }
}
