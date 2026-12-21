use hickory_proto::op::Message;
use std::{collections::HashMap, sync::Arc, time::Instant};
use tokio::sync::Mutex;

pub(super) struct Entry {
    pub(super) reply: Message,
    pub(super) received: Instant,
    pub(super) ttl: u32,
}
#[derive(Default)]
pub(super) struct Cached {
    pub(super) entry: Option<Entry>,
    pub(super) retry_after: Option<Instant>,
}
pub(super) type Slot = Arc<Mutex<Cached>>;
pub(super) type Cache = HashMap<(String, Vec<u8>), Slot>;
