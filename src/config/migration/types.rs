use crate::config::Config;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub(super) struct Document<'a> {
    pub(super) schema_version: u64,
    #[serde(flatten)]
    pub(super) settings: &'a Config,
}

#[derive(Deserialize)]
pub(super) struct LegacyConfig {
    pub(super) domains: Vec<String>,
    #[serde(default)]
    pub(super) ips: Vec<String>,
    pub(super) ssh_tunnel: LegacySsh,
    pub(super) dns: Option<LegacyDns>,
}

#[derive(Deserialize)]
pub(super) struct LegacySsh {
    pub(super) user: String,
    pub(super) host: String,
    pub(super) ssh_port: u16,
    pub(super) local_port: u16,
}

#[derive(Deserialize)]
pub(super) struct LegacyDns {
    pub(super) upstream_dns: String,
    pub(super) fallback_dns: String,
    pub(super) listen_port: u16,
}
