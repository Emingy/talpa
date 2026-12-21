use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize},
    },
    time::Instant,
};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub struct Proxy;

#[derive(Default)]
pub struct Lane {
    pub addr: String,
    pub target: String,
    pub dns: bool,
    pub ready: AtomicBool,
    pub(super) restart: tokio::sync::Notify,
    pub draining: AtomicBool,
    pub active: AtomicUsize,
    pub arrivals: AtomicUsize,
    pub latency: AtomicU64,
    pub bytes: AtomicU64,
    pub rate: AtomicU64,
    pub errors: AtomicU64,
    pub(super) previous: AtomicU64,
}

pub struct Lease(pub Arc<Lane>);

pub(super) struct Worker {
    pub(super) lane: Arc<Lane>,
    pub(super) stop: CancellationToken,
    pub(super) task: JoinHandle<()>,
}

pub(super) struct Manager {
    pub(super) stop: CancellationToken,
    pub(super) task: JoinHandle<()>,
}

#[derive(Default)]
pub(super) struct Load {
    pub(super) count: usize,
    pub(super) active: usize,
    pub(super) arrivals: usize,
    pub(super) latency: u64,
    pub(super) rate: u64,
    pub(super) errors: u64,
}

#[derive(Default)]
pub(super) struct Policy {
    pub(super) baseline: u64,
    pub(super) busy: usize,
    pub(super) idle: Option<Instant>,
    pub(super) next: Option<Instant>,
    pub(super) before: Option<Load>,
}

#[derive(Debug)]
pub(super) struct Process {
    pub(super) child: tokio::process::Child,
    pub(super) pipe: Option<tokio::process::ChildStdin>,
}
