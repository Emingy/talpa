use crate::core::socks::Lease;
use std::{
    collections::HashMap,
    sync::{Arc, atomic::AtomicU64},
    time::Instant,
};
use tokio::net::TcpStream;

#[derive(Default)]
pub(super) struct Traffic {
    pub(super) download: AtomicU64,
    pub(super) upload: AtomicU64,
}

pub(super) struct Connection {
    pub(super) domain: String,
    pub(super) lane: String,
    pub(super) started: Instant,
}

#[derive(Default)]
pub(super) struct Session {
    pub(super) started: Option<Instant>,
    pub(super) queries: u64,
    pub(super) errors: u64,
    pub(super) next: u64,
    pub(super) domains: HashMap<String, Arc<Traffic>>,
    pub(super) active: HashMap<u64, Connection>,
    pub(super) last: Option<(Instant, u64, u64)>,
    pub(super) rates: (u64, u64),
}

pub struct Stream {
    pub(super) id: u64,
    pub(super) lease: Lease,
    pub(super) socket: TcpStream,
    pub(super) traffic: Arc<Traffic>,
}
