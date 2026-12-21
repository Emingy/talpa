use std::time::Duration;

pub(super) const QUERY_TIMEOUT: Duration = Duration::from_secs(2);
pub(super) const RETRY_DELAY: Duration = Duration::from_millis(150);
pub(super) const UPSTREAM_ERROR: &str = "[DNS] upstream error: {}";
pub(super) const MAX_KEYS: usize = 2048;
pub(super) const STALE_SECS: u32 = 30;
