mod types;
use super::socks::Lease;
use std::{
    io::Result,
    pin::Pin,
    sync::{LazyLock, Mutex, atomic::Ordering::Relaxed},
    task::{Context, Poll},
    time::Instant,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
};
use types::*;

static SESSION: LazyLock<Mutex<Session>> = LazyLock::new(Default::default);

pub fn reset() {
    let mut s = SESSION.lock().unwrap();
    *s = Session {
        started: Some(Instant::now()),
        last: Some((Instant::now(), 0, 0)),
        next: s.next,
        ..Default::default()
    };
}

pub fn dns_query() {
    SESSION.lock().unwrap().queries += 1;
}
pub fn dns_error() {
    SESSION.lock().unwrap().errors += 1;
}

pub fn track(socket: TcpStream, lease: Lease, domain: String) -> Stream {
    let mut s = SESSION.lock().unwrap();
    s.next += 1;
    let id = s.next;
    let traffic = s.domains.entry(domain.clone()).or_default().clone();
    s.active.insert(
        id,
        Connection {
            domain,
            lane: lease.0.addr.clone(),
            started: Instant::now(),
        },
    );
    Stream {
        id,
        lease,
        socket,
        traffic,
    }
}

pub fn sample() {
    let mut s = SESSION.lock().unwrap();
    let (down, up) = s.domains.values().fold((0, 0), |(d, u), t| {
        (d + t.download.load(Relaxed), u + t.upload.load(Relaxed))
    });
    let now = Instant::now();
    if let Some((then, d, u)) = s.last {
        let dt = now.duration_since(then).as_secs_f64();
        if dt > 0.0 {
            s.rates = (
                ((down - d) as f64 / dt) as u64,
                ((up - u) as f64 / dt) as u64,
            );
            s.last = Some((now, down, up));
        }
    } else {
        s.last = Some((now, down, up))
    }
}

pub fn summary() -> String {
    let s = SESSION.lock().unwrap();
    let age = s.started.map_or(0, |t| t.elapsed().as_secs());
    format!(
        "{}:{:02}:{:02} · {} TCP · ↓ {} ↑ {} KiB/s · DNS {}/{}",
        age / 3600,
        age / 60 % 60,
        age % 60,
        s.active.len(),
        s.rates.0 / 1024,
        s.rates.1 / 1024,
        s.errors,
        s.queries
    )
}

pub fn details() -> Vec<String> {
    let s = SESSION.lock().unwrap();
    let mut rows: Vec<_> = s
        .active
        .values()
        .map(|c| {
            format!(
                "{} → {} · {} s",
                c.domain,
                c.lane,
                c.started.elapsed().as_secs()
            )
        })
        .collect();
    rows.extend(s.domains.iter().map(|(name, t)| {
        format!(
            "{} · ↓ {} ↑ {} B",
            name,
            t.download.load(Relaxed),
            t.upload.load(Relaxed)
        )
    }));
    rows
}

impl Drop for Stream {
    fn drop(&mut self) {
        SESSION.lock().unwrap().active.remove(&self.id);
    }
}

impl AsyncRead for Stream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<Result<()>> {
        let start = buf.filled().len();
        let poll = Pin::new(&mut self.socket).poll_read(cx, buf);
        let n = (buf.filled().len() - start) as u64;
        self.traffic.download.fetch_add(n, Relaxed);
        self.lease.0.bytes.fetch_add(n, Relaxed);
        poll
    }
}
impl AsyncWrite for Stream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize>> {
        let poll = Pin::new(&mut self.socket).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = poll {
            self.traffic.upload.fetch_add(n as u64, Relaxed);
            self.lease.0.bytes.fetch_add(n as u64, Relaxed);
        }
        poll
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<()>> {
        Pin::new(&mut self.socket).poll_shutdown(cx)
    }
}
