mod constants;
mod utils;

use crate::{
    config::{Config, config},
    core::{dns::Server, routing, socks::Proxy},
    error::Error,
};
use constants::*;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

static HEALTH: Mutex<String> = Mutex::new(String::new());

pub fn degraded() -> bool {
    !HEALTH.lock().unwrap().starts_with(READY)
}

pub fn health() -> String {
    HEALTH.lock().unwrap().clone()
}

pub fn cli(args: Vec<String>) -> anyhow::Result<()> {
    let path = args
        .get(1)
        .map(std::path::PathBuf::from)
        .unwrap_or_else(crate::paths::default_config_path);
    Config::load(path)?;
    let cfg = config();
    let name = args.first().unwrap_or(&cfg.probe_domain);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let report = rt.block_on(report(name))?;
    println!("{report}");
    Ok(())
}

pub async fn report(name: &str) -> anyhow::Result<String> {
    let cfg = config();
    let start = Instant::now();
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if !name.is_empty() && !routing::valid_domain(&name) {
        return Err(Error::Invalid("domain".into()).into());
    }
    let addr = cfg.socks.addr();
    let (handshake, ping) = tokio::join!(Proxy::check(&addr), utils::sample_ping(&cfg.ssh.target));
    let mut rows = vec![format!("SOCKS5 {addr} · {handshake:?}")];
    if let Some((lost, sent)) = ping {
        rows.push(format!("ICMP · {LOST} {lost}/{sent}"))
    }
    if name.is_empty() {
        rows.push(format!(
            "{ROUTE} {}",
            utils::route(cfg.tun.fake_ip_range.network())
                .await
                .unwrap_or_else(|e| e.to_string())
        ));
    }
    if name.is_empty() {
        rows.push(NO_DOMAIN.into())
    } else {
        let (mask, target) =
            routing::rule(&cfg, &name).ok_or_else(|| Error::Invalid("domain".into()))?;
        rows.push(format!("{RULE} {mask}"));
        let target = target.ok_or_else(|| Error::Invalid("direct".into()))?;
        let lease = Proxy::acquire(target);
        let addr = lease
            .as_ref()
            .map(|l| l.0.addr.clone())
            .map_err(|e| Error::Unavailable(e.to_string()))
            .or_else(|e| {
                if target == cfg.ssh.target {
                    Ok(addr)
                } else {
                    Err(e)
                }
            })?;
        let before = Instant::now();
        match utils::lookup(&cfg, &name).await {
            Ok(ip) => {
                rows.push(format!("DNS {ip} · {:?}", before.elapsed()));
                rows.push(format!(
                    "{ROUTE} {}",
                    utils::route(ip).await.unwrap_or_else(|e| e.to_string())
                ));
            }
            Err(e) => rows.push(format!("DNS {e}")),
        }
        let started = Instant::now();
        let probe = tokio_socks::tcp::Socks5Stream::connect(addr.as_str(), (name.as_str(), 443));
        match tokio::time::timeout(Duration::from_secs(5), probe).await {
            Ok(Ok(_)) => rows.push(format!("SOCKS5 CONNECT · {:?}", started.elapsed())),
            Ok(Err(e)) => rows.push(format!("SOCKS5 {e}")),
            Err(e) => rows.push(format!("SOCKS5 {e}")),
        }
        rows.push(
            utils::https(&name, &addr)
                .await
                .unwrap_or_else(|e| e.to_string()),
        );
    }
    rows.push(format!("{TOTAL} {:?}", start.elapsed()));
    Ok(rows.join("\n"))
}

pub fn monitor(stop: CancellationToken) {
    *HEALTH.lock().unwrap() = READY.into();
    tokio::spawn(async move {
        let mut last = Vec::new();
        let mut sampled = std::time::SystemTime::now();
        loop {
            tokio::select! {
                _=stop.cancelled()=>break,
                _=tokio::time::sleep(Duration::from_secs(15))=>{}
            }
            let mut network = if_addrs::get_if_addrs()
                .unwrap_or_default()
                .into_iter()
                .map(|i| (i.name.clone(), i.ip()))
                .collect::<Vec<_>>();
            network.sort();
            let resumed = sampled
                .elapsed()
                .is_ok_and(|elapsed| elapsed.as_secs() > 40);
            sampled = std::time::SystemTime::now();
            let restored =
                match crate::core::tunnel::Tunnel::restore_if_missing(&stop, &network).await {
                    Ok(restored) => restored,
                    Err(e) => {
                        *HEALTH.lock().unwrap() = format!("{DEGRADED} · TUN · {e}");
                        continue;
                    }
                };
            if restored || resumed || (!last.is_empty() && network != last) {
                Server::reconcile().await
            }
            last = network;
            let state = tokio::select! {_=stop.cancelled()=>break,s=check()=>s};
            if stop.is_cancelled() {
                break;
            }
            *HEALTH.lock().unwrap() = state.unwrap_or_else(|e| format!("{DEGRADED} · {e}"));
        }
    });
}

async fn check() -> anyhow::Result<String> {
    let cfg = config();
    for target in cfg.targets() {
        if !Proxy::available(target) {
            return Ok(OFFLINE.into());
        }
        Proxy::dns_addr(target)?;
    }
    Proxy::check_workers().await?;
    let tun = crate::core::tunnel::active_tun().ok_or_else(|| Error::Unavailable("TUN".into()))?;
    use crate::platform::{RouteManager, Sys};
    if !Sys::route_present(&tun, &cfg.tun.fake_ip_range.to_string()).await {
        return Err(Error::Conflict(tun.name).into());
    }
    let name = &cfg.probe_domain;
    if !name.is_empty() {
        let target = routing::rule(&cfg, name)
            .and_then(|(_, t)| t)
            .ok_or_else(|| Error::Invalid("probe_domain".into()))?;
        let lane = Proxy::acquire(target)?;
        Server::probe(target, name).await?;
        utils::https(name, &lane.0.addr).await?;
        if let Some((lost, sent)) = utils::sample_ping(target).await {
            return Ok(format!(
                "{READY} · DNS ✓ HTTPS ✓ · ICMP {LOST} {lost}/{sent}"
            ));
        }
    }
    Ok(READY.into())
}
