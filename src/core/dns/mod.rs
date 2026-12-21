use anyhow::Result;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio_util::sync::CancellationToken;

use crate::config::{self, config};
use crate::core::tunnel;
use crate::platform::{self, DnsConfigurator};

mod constants;
mod forwarder;
mod handler;
#[cfg(test)]
mod tests;
mod types;
mod utils;

use handler::Handler;

static DNS_OWNER: tokio::sync::Mutex<bool> = tokio::sync::Mutex::const_new(false);

pub struct Server;

impl Server {
    pub async fn resolve_ipv4(name: &str, target: Option<&str>) -> Result<std::net::Ipv4Addr> {
        use hickory_proto::{
            op::{Message, Query},
            rr::{Name, RData, RecordType},
        };
        let mut request = Message::query();
        request.metadata.recursion_desired = true;
        request.queries.push(Query::query(
            Name::from_ascii(format!("{name}."))?,
            RecordType::A,
        ));
        let reply = utils::cached(&request.to_vec()?, target, request.metadata.id).await?;
        let cfg = config();
        Message::from_vec(&reply)?
            .answers
            .into_iter()
            .filter_map(|r| {
                if let RData::A(a) = r.data {
                    Some(a.0)
                } else {
                    None
                }
            })
            .find(|ip| {
                !ip.is_loopback()
                    && !ip.is_unspecified()
                    && !ip.is_multicast()
                    && !ip.is_link_local()
                    && !cfg.tun.fake_ip_range.contains(ip)
                    && (target.is_some()
                        || !crate::core::routing::routes(&cfg).any(|(net, _)| net.contains(ip)))
            })
            .ok_or_else(|| crate::error::Error::Unavailable(name.into()).into())
    }

    pub async fn probe(target: &str, name: &str) -> Result<()> {
        use hickory_proto::{
            op::{Message, Query, ResponseCode},
            rr::{Name, RecordType},
        };
        let mut request = Message::query();
        request.metadata.recursion_desired = true;
        request.queries.push(Query::query(
            Name::from_ascii(format!("{}.", name.trim_end_matches('.')))?,
            RecordType::A,
        ));
        let packet = request.to_vec()?;
        let response = tokio::time::timeout(
            constants::QUERY_TIMEOUT,
            forwarder::Forwarder::forward_via_socks(&packet, target),
        )
        .await??;
        let reply = Message::from_vec(&response)?;
        if reply.metadata.id != request.metadata.id
            || reply.queries != request.queries
            || reply.metadata.response_code != ResponseCode::NoError
            || reply.answers.is_empty()
        {
            return Err(crate::error::Error::Unavailable("DNS".into()).into());
        }
        Ok(())
    }

    pub async fn start(shutdown: CancellationToken) -> Result<()> {
        let cfg = config();
        let socket = Arc::new(UdpSocket::bind(&cfg.dns.listen_addr).await?);
        // Also listen on TCP: resolvers fall back to DNS-over-TCP when a UDP
        // answer is truncated (TC bit, responses > 512 bytes — common for long
        // CNAME chains / many A records). Without it, Windows' TCP retry hits a
        // closed port and fails the whole lookup with a connection reset.
        let tcp = TcpListener::bind(&cfg.dns.listen_addr).await?;
        let mut active = DNS_OWNER.lock().await;
        *active = true;
        Self::apply_split_dns().await?;
        platform::Sys::flush_cache().await;
        log::info!("DNS proxy running on {} (udp+tcp)", cfg.dns.listen_addr);

        let udp_shutdown = shutdown.clone();
        tokio::spawn(async move {
            let mut buf = vec![0u8; 4096];
            loop {
                tokio::select! {
                    recv = socket.recv_from(&mut buf) => {
                        let (size, client_addr) = match recv {
                            Ok(v) => v,
                            // Windows surfaces the ICMP "port unreachable" from a
                            // previous send_to (client already closed its ephemeral
                            // port) as WSAECONNRESET (10054) on the *next* recv_from.
                            // It is spurious — the socket is still fine — so keep
                            // serving instead of letting the whole listener die.
                            Err(e) => {
                                log::debug!("[DNS] udp recv error (ignored): {e}");
                                continue;
                            }
                        };
                        let packet = buf[..size].to_vec();
                        let socket = socket.clone();
                        let cancel=udp_shutdown.clone();
                        tokio::spawn(async move {
                            tokio::select!{_=cancel.cancelled()=>{},_=Handler::handle(packet,client_addr,socket)=>{}}
                        });
                    }
                    // On stop, break so the socket is dropped and :53 is released.
                    _ = udp_shutdown.cancelled() => break,
                }
            }
        });

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    accept = tcp.accept() => {
                        match accept {
                            Ok((stream, _)) => { let cancel=shutdown.clone();
                                tokio::spawn(async move{
                                    tokio::select!{_=cancel.cancelled()=>{},_=Self::serve_tcp(stream)=>{}}
                                }); }
                            // Don't let a transient accept error kill the listener.
                            Err(e) => log::debug!("[DNS] tcp accept error (ignored): {e}"),
                        }
                    }
                    _ = shutdown.cancelled() => break,
                }
            }
        });

        Ok(())
    }

    /// Serves DNS-over-TCP on one connection: each query is a 2-byte big-endian
    /// length prefix followed by the message; we reply in the same framing and
    /// keep reading until the client closes (resolvers may pipeline queries).
    async fn serve_tcp(mut stream: TcpStream) {
        loop {
            let mut len_buf = [0u8; 2];
            // A clean EOF here just means the client is done with the connection.
            if stream.read_exact(&mut len_buf).await.is_err() {
                break;
            }
            let len = u16::from_be_bytes(len_buf) as usize;
            let mut packet = vec![0u8; len];
            if stream.read_exact(&mut packet).await.is_err() {
                break;
            }

            match Handler::resolve(&packet).await {
                Ok(resp) => {
                    let prefix = (resp.len() as u16).to_be_bytes();
                    if stream.write_all(&prefix).await.is_err()
                        || stream.write_all(&resp).await.is_err()
                    {
                        break;
                    }
                }
                Err(e) => {
                    log::error!("upstream error (tcp): {e}");
                    break;
                }
            }
        }
    }

    /// Points the OS at our server for the currently-enabled domain masks and
    /// clears any disabled ones, via the platform split-DNS backend.
    async fn apply_split_dns() -> Result<()> {
        let cfg = config();
        let tun = tunnel::active_tun();
        let (enabled, disabled): (Vec<String>, Vec<String>) = cfg
            .masks()
            .into_iter()
            .partition(|m| config::domain_enabled(m));

        if !disabled.is_empty() {
            platform::Sys::clear(tun.as_ref(), &disabled).await;
        }
        platform::Sys::apply(tun.as_ref(), &cfg.dns.listen_addr, &enabled).await
    }

    pub async fn flush() {
        utils::clear();
        platform::Sys::flush_cache().await;
    }

    /// Re-applies split-DNS to match the current domain toggles and flushes the
    /// DNS cache. Called by the UI when a domain is toggled while running.
    pub async fn reconcile() {
        let active = DNS_OWNER.lock().await;
        if !*active {
            return;
        }
        if let Err(e) = Self::apply_split_dns().await {
            log::error!("{e}")
        }
        utils::clear();
        platform::Sys::flush_cache().await;
    }

    pub async fn stop() {
        let mut active = DNS_OWNER.lock().await;
        if !*active {
            return;
        }
        *active = false;
        utils::clear();
        let tun = tunnel::active_tun();
        platform::Sys::clear(tun.as_ref(), &config().masks()).await;
        platform::Sys::flush_cache().await;
    }
}
