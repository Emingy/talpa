use crate::{config::config, core::socks::Proxy};
use anyhow::Result;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio_socks::tcp::Socks5Stream;

static IDLE: LazyLock<Mutex<HashMap<String, TcpStream>>> = LazyLock::new(Default::default);

pub struct Forwarder;

impl Forwarder {
    pub fn clear() {
        IDLE.lock().unwrap().clear()
    }

    pub async fn forward(packet: &[u8]) -> Result<Vec<u8>> {
        let upstream = UdpSocket::bind("0.0.0.0:0").await?;
        upstream.connect(&config().dns.upstream_addr).await?;
        upstream.send(packet).await?;
        let mut buf = vec![0; 65535];
        let size = upstream.recv(&mut buf).await?;
        buf.truncate(size);
        Ok(buf)
    }

    pub async fn forward_via_socks(packet: &[u8], target: &str) -> Result<Vec<u8>> {
        let addr = Proxy::dns_addr(target)?;
        let upstream = &config().dns.upstream_socks_addr;
        let key = format!("{target}/{addr}/{upstream}");
        let idle = IDLE.lock().unwrap().remove(&key);
        let mut stream = match idle {
            Some(s) => s,
            None => Socks5Stream::connect(addr.as_str(), upstream.as_str())
                .await?
                .into_inner(),
        };
        stream.set_nodelay(true)?;
        stream.write_u16(packet.len().try_into()?).await?;
        stream.write_all(packet).await?;
        let mut response = vec![0; stream.read_u16().await? as usize];
        stream.read_exact(&mut response).await?;
        IDLE.lock().unwrap().insert(key, stream);
        Ok(response)
    }
}
