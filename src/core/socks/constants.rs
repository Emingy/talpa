use std::time::Duration;

pub(super) const READY_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const POLL_INTERVAL: Duration = Duration::from_millis(100);
pub(super) const MAX_BACKOFF: Duration = Duration::from_secs(30);
pub(super) const READY: &str = "[SOCKS5] proxy ready on {}";
pub(super) const STOPPED: &str = "[SOCKS5] tunnel stopped";
pub(super) const FAILED: &str = "[SOCKS5] SSH: {}";
pub(super) const SAMPLE: u64 = 5;
pub(super) const GROW: &str = "рост нагрузки";
pub(super) const SHRINK: &str = "простой";
pub(super) const DNS: &str = "DNS";
pub(super) const TRAFFIC: &str = "TCP";
