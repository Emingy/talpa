use super::{constants::*, forwarder::Forwarder, handler::query_with_retry, types::*};
use crate::core::routing;
use anyhow::Result;
use hickory_proto::{
    op::{Message, MessageType, ResponseCode},
    rr::{RData, Record, RecordType, rdata::A},
};
use std::{
    io::ErrorKind,
    sync::{Arc, LazyLock, Mutex},
    time::Instant,
};

static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);

pub(super) fn clear() {
    CACHE.lock().unwrap().clear();
    Forwarder::clear();
}

pub(super) fn synthetic(
    request: &Message,
    net: ipnet::Ipv4Net,
    domain: &str,
    ttl: u32,
) -> Result<Vec<u8>> {
    let q = &request.queries[0];
    let mut reply = Message::response(request.metadata.id, request.metadata.op_code);
    reply.metadata.recursion_desired = request.metadata.recursion_desired;
    reply.metadata.recursion_available = true;
    reply.queries = request.queries.clone();
    if q.query_type() == RecordType::A {
        let ip = routing::address(net, domain)?;
        reply
            .answers
            .push(Record::from_rdata(q.name().clone(), ttl, RData::A(A(ip))));
    }
    Ok(reply.to_vec()?)
}

pub(super) fn render(entry: &Entry, id: u16, elapsed: u32) -> Result<Vec<u8>> {
    let mut reply = entry.reply.clone();
    reply.metadata.id = id;
    for rr in reply
        .answers
        .iter_mut()
        .chain(&mut reply.authorities)
        .chain(&mut reply.additionals)
    {
        rr.ttl = rr.ttl.saturating_sub(elapsed);
    }
    Ok(reply.to_vec()?)
}

fn slot(packet: &[u8], target: Option<&str>) -> Slot {
    let mut cache = CACHE.lock().unwrap();
    let key = (target.unwrap_or_default().to_owned(), packet[2..].to_vec());
    if let Some(slot) = cache.get(&key) {
        return slot.clone();
    }
    if cache.len() >= MAX_KEYS
        && let Some(old) = cache.keys().next().cloned()
    {
        cache.remove(&old);
    }
    cache.entry(key).or_default().clone()
}

async fn fetch(packet: &[u8], target: Option<&str>) -> Result<Entry> {
    let request = Message::from_vec(packet)?;
    let reply = query_with_retry(|| async {
        let bytes = match target {
            Some(t) => Forwarder::forward_via_socks(packet, t).await?,
            None => Forwarder::forward(packet).await?,
        };
        let response = Message::from_vec(&bytes)?;
        if response.metadata.message_type != MessageType::Response
            || request.metadata.id != response.metadata.id
            || request.queries != response.queries
        {
            return Err(std::io::Error::from(ErrorKind::InvalidData).into());
        }
        Ok(bytes)
    })
    .await?;
    let reply = Message::from_vec(&reply)?;
    let ttl = if reply.metadata.response_code == ResponseCode::NoError && !reply.metadata.truncation
    {
        reply
            .answers
            .iter()
            .chain(&reply.authorities)
            .chain(&reply.additionals)
            .map(|r| r.ttl)
            .min()
            .unwrap_or(0)
            .min(3600)
    } else {
        0
    };
    Ok(Entry {
        reply,
        ttl,
        received: Instant::now(),
    })
}

fn refresh(slot: Slot, packet: Vec<u8>, target: Option<String>, received: Instant) {
    tokio::spawn(async move {
        let Ok(next) = fetch(&packet, target.as_deref()).await else {
            return;
        };
        let mut current = slot.lock().await;
        if next.ttl > 0
            && current
                .entry
                .as_ref()
                .is_some_and(|e| e.received == received)
        {
            current.entry = Some(next)
        }
    });
}

pub(super) async fn cached(packet: &[u8], target: Option<&str>, id: u16) -> Result<Vec<u8>> {
    let slot = slot(packet, target);

    let mut current = slot.lock().await;
    if let Some(entry) = current.entry.as_ref() {
        let age = entry.received.elapsed().as_secs() as u32;
        if age < entry.ttl {
            if age * 5 >= entry.ttl * 4 && Arc::strong_count(&slot) == 2 {
                refresh(
                    slot.clone(),
                    packet.to_vec(),
                    target.map(str::to_owned),
                    entry.received,
                );
            }
            return render(entry, id, age);
        }
    }
    if current.retry_after.is_some_and(|t| Instant::now() < t) {
        return stale(
            &current,
            std::io::Error::from(ErrorKind::TimedOut).into(),
            id,
        );
    }
    match fetch(packet, target).await {
        Ok(next) => {
            let bytes = render(&next, id, 0)?;
            current.retry_after = None;
            current.entry = (next.ttl > 0).then_some(next);
            Ok(bytes)
        }
        Err(e) => {
            current.retry_after = Some(Instant::now() + std::time::Duration::from_secs(1));
            stale(&current, e, id)
        }
    }
}

fn stale(current: &Cached, e: anyhow::Error, id: u16) -> Result<Vec<u8>> {
    match current.entry.as_ref() {
        Some(old) if old.received.elapsed().as_secs() < u64::from(old.ttl + STALE_SECS) => {
            render(old, id, u32::MAX)
        }
        _ => Err(e),
    }
}
