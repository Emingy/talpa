use super::constants::*;
use anyhow::Result;
use hickory_proto::op::{Message, ResponseCode};
use std::{net::SocketAddr, sync::Arc};
use tokio::net::UdpSocket;
use tokio::time::{sleep, timeout};

use super::utils;
use crate::{
    config::config,
    core::{routing, stats},
};
use hickory_proto::rr::{DNSClass, RecordType};
pub struct Handler;

impl Handler {
    /// Handle a single UDP query: resolve and send the answer back to the client.
    pub async fn handle(packet: Vec<u8>, client_addr: SocketAddr, socket: Arc<UdpSocket>) {
        match Self::resolve(&packet).await {
            Ok(resp) => {
                let _ = socket.send_to(&resp, client_addr).await;
            }
            Err(e) => log::error!("upstream error: {e}"),
        }
    }

    pub async fn resolve(packet: &[u8]) -> Result<Vec<u8>> {
        let request = Message::from_vec(packet)?;
        stats::dns_query();
        match Self::lookup(packet, &request).await {
            Ok(resp) => Ok(resp),
            Err(error) => {
                stats::dns_error();
                log::error!("{}", UPSTREAM_ERROR.replace("{}", &error.to_string()));
                server_failure(packet)
            }
        }
    }

    async fn lookup(packet: &[u8], request: &Message) -> Result<Vec<u8>> {
        let [q] = request.queries.as_slice() else {
            return server_failure(packet);
        };
        let domain = q
            .name()
            .to_ascii()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let cfg = config();
        let target = routing::rule(&cfg, &domain).and_then(|(_, t)| t);
        if target.is_some()
            && q.query_class() == DNSClass::IN
            && matches!(
                q.query_type(),
                RecordType::A
                    | RecordType::AAAA
                    | RecordType::HTTPS
                    | RecordType::SVCB
                    | RecordType::ANY
            )
        {
            return utils::synthetic(
                request,
                cfg.tun.fake_ip_range,
                &domain,
                cfg.tun.min_ttl_secs.max(1) as u32,
            );
        }
        utils::cached(packet, target, request.metadata.id).await
    }
}

pub(super) async fn query_with_retry<F, Fut>(mut query: F) -> Result<Vec<u8>>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Vec<u8>>>,
{
    if let Ok(Ok(response)) = timeout(QUERY_TIMEOUT, query()).await {
        return Ok(response);
    }
    sleep(RETRY_DELAY).await;
    timeout(QUERY_TIMEOUT, query()).await?
}

pub(super) fn server_failure(packet: &[u8]) -> Result<Vec<u8>> {
    let request = Message::from_vec(packet)?;
    let header = request.metadata;
    let mut reply = Message::error_msg(header.id, header.op_code, ResponseCode::ServFail);
    reply.metadata.recursion_desired = header.recursion_desired;
    reply.metadata.recursion_available = true;
    reply.queries = request.queries;
    Ok(reply.to_vec()?)
}
