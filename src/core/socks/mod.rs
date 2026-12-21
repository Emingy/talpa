mod constants;
pub mod guardian;
#[cfg(test)]
mod tests;
mod types;
mod utils;

use crate::{config::config, error::Error};
use anyhow::Result;
use std::sync::{Mutex, atomic::Ordering::Relaxed};
use tokio_util::sync::CancellationToken;
pub use types::{Lease, Proxy};
use types::{Manager, Worker};

static WORKERS: Mutex<Vec<Worker>> = Mutex::new(Vec::new());
static MANAGER: tokio::sync::Mutex<Option<Manager>> = tokio::sync::Mutex::const_new(None);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Relaxed);
    }
}

impl Proxy {
    pub async fn check(addr: &str) -> Result<()> {
        tokio::time::timeout(std::time::Duration::from_secs(2), utils::verify_socks(addr))
            .await??;
        Ok(())
    }

    pub async fn start() -> Result<()> {
        let mut manager = MANAGER.lock().await;
        if manager.is_some() {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
        }
        let cfg = config();
        crate::core::routing::check_interfaces(&cfg)?;
        let stop = CancellationToken::new();
        let mut targets = Vec::new();
        let mut workers = Vec::new();
        for target in cfg.targets() {
            if targets.iter().any(|t| t == target) {
                continue;
            }
            let addr = targets.is_empty().then(|| cfg.socks.addr());
            for (addr, dns) in [(addr, false), (None, true)] {
                match utils::launch(target, addr, dns, &stop).await {
                    Ok(worker) => workers.push(worker),
                    Err(e) => {
                        utils::finish(workers).await;
                        return Err(e.into());
                    }
                }
            }
            targets.push(target.to_string());
        }
        *WORKERS.lock().unwrap() = workers;
        let token = stop.clone();
        let task = tokio::spawn(async move {
            let mut managers = tokio::task::JoinSet::new();
            for target in targets {
                managers.spawn(utils::manage(target, cfg.ssh.clone(), token.clone()));
            }
            while managers.join_next().await.is_some() {}
        });
        *manager = Some(Manager { stop, task });
        Ok(())
    }

    pub fn available(target: &str) -> bool {
        WORKERS.lock().unwrap().iter().any(|w| {
            w.lane.target == target
                && !w.lane.dns
                && !w.lane.draining.load(Relaxed)
                && w.lane.ready.load(Relaxed)
        })
    }

    pub fn dns_addr(target: &str) -> Result<String> {
        WORKERS
            .lock()
            .unwrap()
            .iter()
            .find(|w| w.lane.dns && w.lane.target == target && w.lane.ready.load(Relaxed))
            .map(|w| w.lane.addr.clone())
            .ok_or_else(|| Error::Unavailable(target.into()).into())
    }

    pub fn acquire(target: &str) -> Result<Lease> {
        let workers = WORKERS.lock().unwrap();
        let lane = workers
            .iter()
            .map(|w| &w.lane)
            .filter(|l| {
                !l.dns && !l.draining.load(Relaxed) && l.target == target && l.ready.load(Relaxed)
            })
            .min_by_key(|l| utils::score(l))
            .ok_or_else(|| Error::Unavailable(target.into()))?;
        lane.active.fetch_add(1, Relaxed);
        lane.arrivals.fetch_add(1, Relaxed);
        Ok(Lease(lane.clone()))
    }

    pub fn latency() -> u64 {
        WORKERS
            .lock()
            .unwrap()
            .iter()
            .filter(|w| !w.lane.dns && w.lane.ready.load(Relaxed))
            .map(|w| w.lane.latency.load(Relaxed))
            .max()
            .unwrap_or_default()
    }

    pub async fn check_workers() -> Result<()> {
        let lanes: Vec<_> = WORKERS
            .lock()
            .unwrap()
            .iter()
            .filter(|w| w.lane.ready.load(Relaxed))
            .map(|w| w.lane.clone())
            .collect();
        for lane in lanes {
            if Self::check(&lane.addr).await.is_err()
                && Self::check(&lane.addr).await.is_err()
                && lane.ready.swap(false, Relaxed)
            {
                lane.restart.notify_one();
                return Err(Error::Unavailable(lane.addr.clone()).into());
            }
        }
        Ok(())
    }

    pub fn summary() -> Vec<String> {
        WORKERS
            .lock()
            .unwrap()
            .iter()
            .map(|w| {
                let l = &w.lane;
                let role = if l.dns {
                    constants::DNS
                } else {
                    constants::TRAFFIC
                };
                let icon = if l.draining.load(Relaxed) {
                    "◌"
                } else if l.ready.load(Relaxed) {
                    "●"
                } else {
                    "○"
                };
                format!(
                    "{icon} {role} {} · {} · {} ms · {} B",
                    l.addr,
                    l.active.load(Relaxed),
                    l.latency.load(Relaxed),
                    l.bytes.load(Relaxed)
                )
            })
            .collect()
    }

    pub async fn stop() {
        let mut manager = MANAGER.lock().await;
        if let Some(manager) = manager.take() {
            manager.stop.cancel();
            let _ = manager.task.await;
        }
        let workers = std::mem::take(&mut *WORKERS.lock().unwrap());
        utils::finish(workers).await;
        log::info!("{}", constants::STOPPED);
    }
}
