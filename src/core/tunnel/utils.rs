use super::constants;
use crate::{
    config::{Config, Tun},
    core::{
        routing,
        socks::{Lease, Proxy},
    },
    error::Error,
};
use anyhow::Result;
use std::{
    net::{IpAddr, SocketAddr},
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};
use tokio_socks::{TargetAddr, tcp::Socks5Stream};

pub(super) fn destination(
    cfg: &Config,
    dst: SocketAddr,
) -> Result<(&str, TargetAddr<'static>, String)> {
    let IpAddr::V4(ip) = dst.ip() else {
        return Err(Error::Unavailable(dst.to_string()).into());
    };
    let (target, endpoint, name) = if cfg.tun.fake_ip_range.contains(&ip) {
        let name = routing::domain(ip).ok_or_else(|| Error::Unavailable(ip.to_string()))?;
        let target = routing::rule(cfg, &name)
            .and_then(|(_, t)| t)
            .ok_or_else(|| Error::Unavailable(name.clone()))?;
        (
            target,
            TargetAddr::Domain(name.clone().into(), dst.port()),
            name,
        )
    } else {
        let target = routing::routes(cfg)
            .filter(|(net, _)| net.contains(&ip))
            .max_by_key(|(net, _)| net.prefix_len())
            .map(|(_, t)| t)
            .ok_or_else(|| Error::Unavailable(ip.to_string()))?;
        (target, TargetAddr::Ip(dst), ip.to_string())
    };
    Ok((target, endpoint, name))
}

pub(super) async fn connect(
    target: &str,
    endpoint: TargetAddr<'static>,
    tun: &Tun,
) -> Result<(tokio::net::TcpStream, Lease)> {
    let first = connect_once(target, endpoint.clone(), tun).await;
    let TargetAddr::Domain(name, port) = endpoint else {
        return first;
    };
    if first.is_ok() {
        return first;
    }
    let ip = crate::core::dns::Server::resolve_ipv4(&name, Some(target)).await?;
    connect_once(target, TargetAddr::Ip((ip, port).into()), tun).await
}

async fn connect_once(
    target: &str,
    endpoint: TargetAddr<'static>,
    tun: &Tun,
) -> Result<(tokio::net::TcpStream, Lease)> {
    let lease = Proxy::acquire(target)?;
    let started = Instant::now();
    let connect = Socks5Stream::connect(lease.0.addr.as_str(), endpoint);
    let result = tokio::time::timeout(constants::CONNECT_TIMEOUT, connect).await;
    if !matches!(result, Ok(Ok(_))) {
        lease.0.errors.fetch_add(1, Relaxed);
    }
    let socket = result??.into_inner();
    lease
        .0
        .latency
        .store(started.elapsed().as_millis() as u64, Relaxed);
    socket.set_nodelay(tun.nodelay)?;
    if tun.keepalive_secs > 0 {
        let keepalive =
            socket2::TcpKeepalive::new().with_time(Duration::from_secs(tun.keepalive_secs));
        socket2::SockRef::from(&socket).set_tcp_keepalive(&keepalive)?;
    }
    Ok((socket, lease))
}
