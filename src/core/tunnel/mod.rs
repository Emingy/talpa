mod constants;
mod device;
#[cfg(test)]
mod tests;
mod utils;

use anyhow::{Context, Result};
use ipstack::{IpStack, IpStackConfig, IpStackStream};

use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use tokio_util::sync::CancellationToken;
use tun::{AbstractDevice, Configuration};

use crate::config::config;
use crate::platform::{self, RouteManager, TunHandle};

use crate::core::{routing, socks::Proxy, stats};
use crate::error::Error;
use std::net::SocketAddr;

use tokio_socks::TargetAddr;

static LIFECYCLE: tokio::sync::Mutex<Option<(CancellationToken, tokio::task::JoinHandle<()>)>> =
    tokio::sync::Mutex::const_new(None);
static INSTALLED: tokio::sync::Mutex<Vec<String>> = tokio::sync::Mutex::const_new(Vec::new());
static ACTIVE_TUN: LazyLock<Mutex<Option<TunHandle>>> = LazyLock::new(|| Mutex::new(None));

/// A snapshot of the live TUN interface, or `None` if the pipeline is stopped.
pub fn active_tun() -> Option<TunHandle> {
    ACTIVE_TUN.lock().unwrap().clone()
}

pub struct Tunnel;

impl Tunnel {
    pub async fn start(parent: CancellationToken) -> Result<()> {
        let mut lifecycle = LIFECYCLE.lock().await;
        let shutdown = parent.child_token();
        let task = Self::create(shutdown.clone()).await?;
        *lifecycle = Some((shutdown, task));
        stats::reset();
        Ok(())
    }

    pub async fn restore_if_missing(
        parent: &CancellationToken,
        network: &[(String, std::net::IpAddr)],
    ) -> Result<bool> {
        let mut lifecycle = LIFECYCLE.lock().await;
        if parent.is_cancelled() || network.is_empty() {
            return Ok(false);
        }
        let address = config().tun.address.parse::<std::net::IpAddr>()?;
        let present = network.iter().any(|(_, ip)| *ip == address);
        if present
            && lifecycle
                .as_ref()
                .is_some_and(|(_, task)| !task.is_finished())
        {
            return Ok(false);
        }
        Self::release(lifecycle.take()).await;
        if parent.is_cancelled() {
            return Ok(false);
        }
        let token = parent.child_token();
        let task = Self::create(token.clone()).await?;
        *lifecycle = Some((token, task));
        Ok(true)
    }

    async fn create(shutdown: CancellationToken) -> Result<tokio::task::JoinHandle<()>> {
        let cfg = config();

        let mut tun_config = Configuration::default();
        platform::Sys::configure_tun(&mut tun_config, &cfg.tun);

        let tun = tun::create_as_async(&tun_config).context("failed to create tun")?;

        // Record the live interface so routing & split-DNS can target it.
        let handle = TunHandle {
            name: tun.tun_name().context("failed to read tun name")?,
            gateway: cfg.tun.gateway.clone(),
        };
        log::info!("[TUN] interface {}", handle.name);
        *ACTIVE_TUN.lock().unwrap() = Some(handle);

        let mut stack_config = IpStackConfig::default();
        stack_config.mtu(cfg.tun.mtu);
        // The `tun` crate normalises the 4-byte PI header per OS, so ipstack must
        // not do its own handling (see platform::RouteManager::ipstack_packet_information).
        stack_config.packet_information(platform::Sys::ipstack_packet_information());

        let mut ip_stack = IpStack::new(stack_config, device::Device(tun));

        log::info!("[TUN] ipstack started");

        if let Err(e) = Self::install_routes().await {
            Self::release(None).await;
            return Err(e);
        }

        let watcher_shutdown = shutdown.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(10));
            loop {
                tokio::select! {
                    _ = interval.tick() => if !watcher_shutdown.is_cancelled(){Self::revalidate_routes().await},
                    _ = watcher_shutdown.cancelled() => break,
                }
            }
        });

        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    result = ip_stack.accept() => {
                        match result {
                            Ok(IpStackStream::Tcp(tcp)) => {
                                let dst = tcp.peer_addr();
                                log::info!("[TUN] new TCP -> {dst}");
                                let cancel=shutdown.clone();
                                tokio::spawn(async move{
                                    tokio::select!{
                                        _=cancel.cancelled()=>{},
                                        result=Self::proxy_tcp(tcp,dst)=>if let Err(e)=result{log::debug!("{dst} {e}")}
                                    }
                                });
                            }
                            Ok(_) => {}
                            Err(e) => {log::error!("[TUN] accept error: {e}");break},
                        }
                    }
                    _ = shutdown.cancelled() => break,
                }
            }
        });

        Ok(task)
    }

    async fn install_routes() -> Result<()> {
        let cfg = config();
        let tun = active_tun().ok_or_else(|| Error::Unavailable("TUN".into()))?;
        let mut installed = INSTALLED.lock().await;
        let mut specs = vec![cfg.tun.fake_ip_range.to_string()];
        specs.extend(routing::routes(&cfg).map(|(n, _)| {
            if n.prefix_len() == 32 {
                n.addr().to_string()
            } else {
                n.to_string()
            }
        }));
        for spec in specs {
            if installed.contains(&spec) {
                continue;
            }
            platform::Sys::add_route(&tun, &spec).await?;
            installed.push(spec);
        }
        Ok(())
    }

    pub async fn stop() {
        let mut lifecycle = LIFECYCLE.lock().await;
        Self::release(lifecycle.take()).await;
    }

    async fn release(worker: Option<(CancellationToken, tokio::task::JoinHandle<()>)>) {
        if let Some((token, task)) = worker {
            token.cancel();
            let _ = task.await;
        }
        let mut installed = INSTALLED.lock().await;
        let Some(tun) = ACTIVE_TUN.lock().unwrap().take() else {
            return;
        };
        for spec in installed.drain(..).rev() {
            if let Err(e) = platform::Sys::del_route(&tun, &spec).await {
                log::error!("{e}")
            }
        }
    }

    async fn revalidate_routes() {
        let installed = INSTALLED.lock().await;
        let Some(tun) = active_tun() else { return };
        for spec in installed.iter() {
            if !platform::Sys::route_present(&tun, spec).await
                && let Err(e) = platform::Sys::add_route(&tun, spec).await
            {
                log::error!("{e}")
            }
        }
    }

    async fn proxy_tcp(mut tcp: ipstack::IpStackTcpStream, dst: SocketAddr) -> Result<()> {
        let cfg = config();
        let (target, endpoint, name) = utils::destination(&cfg, dst)?;
        if matches!(endpoint, TargetAddr::Domain(..))
            && !Proxy::available(target)
            && cfg.allow_direct(&name)
        {
            let address = crate::core::dns::Server::resolve_ipv4(&name, None).await?;
            let mut socket = tokio::time::timeout(
                constants::CONNECT_TIMEOUT,
                tokio::net::TcpStream::connect((address, dst.port())),
            )
            .await??;
            tokio::io::copy_bidirectional(&mut tcp, &mut socket).await?;
            return Ok(());
        }
        let (socket, lease) = utils::connect(target, endpoint, &cfg.tun).await?;
        let mut stream = stats::track(socket, lease, name);
        let size = cfg.tun.buffer_size;
        tokio::io::copy_bidirectional_with_sizes(&mut tcp, &mut stream, size, size).await?;
        Ok(())
    }
}
