pub mod migration;
use crate::core::routing;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock};

// The live config, swappable so the UI can reload from disk at runtime.
static CONFIG: OnceLock<RwLock<Arc<Config>>> = OnceLock::new();

// Runtime overlay: masks the UI has toggled off. Independent of the YAML file
// so a reload starts from a clean slate (see `Config::replace`).
static DISABLED_DOMAINS: LazyLock<Mutex<HashSet<String>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

fn slot() -> &'static RwLock<Arc<Config>> {
    CONFIG
        .get()
        .expect("config not loaded; call Config::load() first")
}

/// Returns a snapshot of the loaded configuration. Cheap (an `Arc` clone).
/// Panics if [`Config::load`] was not called first.
pub fn config() -> Arc<Config> {
    slot().read().unwrap().clone()
}

/// Whether a domain mask is currently active. The UI can toggle masks off at
/// runtime without rewriting the YAML file.
pub fn domain_enabled(mask: &str) -> bool {
    !DISABLED_DOMAINS.lock().unwrap().contains(mask)
}

/// Toggle a domain mask on/off at runtime.
pub fn set_domain_enabled(mask: &str, enabled: bool) {
    let mut set = DISABLED_DOMAINS.lock().unwrap();
    if enabled {
        set.remove(mask);
    } else {
        set.insert(mask.to_string());
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub ssh: Ssh,
    pub socks: Socks,
    pub tun: Tun,
    pub dns: Dns,
    /// Domain masks routed through the proxy. See `dns::utils` for syntax.
    pub domains: Vec<String>,
    pub direct: Vec<String>,
    pub profiles: Vec<Profile>,
    pub kill_switch: bool,
    pub direct_on_failure: bool,
    pub fallback_domains: Vec<String>,
    pub protected_domains: Vec<String>,
    pub probe_domain: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub enabled: bool,
    pub target: String,
    pub domains: Vec<String>,
    pub static_routes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ssh {
    /// `user@host` passed to ssh.
    pub target: String,
    pub max_tunnels: usize,
    pub connections_per_tunnel: usize,
    pub cooldown_secs: u64,
    pub idle_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Socks {
    /// Local port the ssh `-D` SOCKS5 proxy listens on.
    pub port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tun {
    /// Address assigned to the TUN interface (e.g. `10.0.0.2`).
    pub address: String,
    /// Gateway / peer address used as the route target (e.g. `10.0.0.1`).
    pub gateway: String,
    pub netmask: String,
    pub mtu: u16,
    pub fake_ip_range: ipnet::Ipv4Net,
    pub buffer_size: usize,
    pub nodelay: bool,
    pub keepalive_secs: u64,
    /// Floor for DNS-derived route TTLs, in seconds.
    pub min_ttl_secs: u64,
    /// Always-present routes. Single IP (`1.2.3.4`) or CIDR (`1.2.3.0/24`).
    pub static_routes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Dns {
    /// Address the local DNS proxy binds to (e.g. `127.0.0.1:53`).
    pub listen_addr: String,
    /// Upstream resolver for non-matched domains.
    pub upstream_addr: String,
    /// Upstream resolver reached over SOCKS for matched domains.
    pub upstream_socks_addr: String,
}

impl Socks {
    /// `127.0.0.1:<port>` — the address clients use to reach the SOCKS proxy.
    pub fn addr(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }
}

impl Config {
    pub fn targets(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.ssh.target.as_str()).chain(
            self.profiles
                .iter()
                .filter(|p| p.enabled)
                .map(|p| p.target.as_str()),
        )
    }

    pub fn masks(&self) -> Vec<String> {
        self.domains
            .iter()
            .chain(
                self.profiles
                    .iter()
                    .filter(|p| p.enabled)
                    .flat_map(|p| &p.domains),
            )
            .cloned()
            .collect()
    }

    pub fn allow_direct(&self, domain: &str) -> bool {
        let matches = |mask: &String| routing::matches(domain, mask);
        !self.kill_switch
            && !self.protected_domains.iter().any(matches)
            && (self.direct_on_failure || self.fallback_domains.iter().any(matches))
    }

    /// Reads and parses config from `path`, falling back to built-in defaults
    /// when the file is absent.
    pub fn read_from(path: &Path) -> Result<Config> {
        if path.exists() {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("failed to read config {}", path.display()))?;
            migration::parse(&raw)
                .with_context(|| format!("failed to parse config {}", path.display()))
        } else {
            log::info!("[CONFIG] {} not found, using defaults", path.display());
            Ok(Config::default())
        }
    }

    /// Loads config into the process-global slot. Call once at startup.
    pub fn load(path: impl AsRef<Path>) -> Result<()> {
        let cfg = Self::read_from(path.as_ref())?;
        CONFIG.get_or_init(|| RwLock::new(Arc::new(cfg)));
        Ok(())
    }

    pub fn check_saved_version(&self, path: &Path) -> Result<()> {
        if path.exists()
            && serde_json::to_value(Self::read_from(path)?)? != serde_json::to_value(self)?
        {
            return Err(crate::error::Error::ConfigChanged.into());
        }
        Ok(())
    }

    pub fn toggle_kill_switch(path: &Path, enabled: bool) -> Result<()> {
        let mut next = (*config()).clone();
        next.check_saved_version(path)?;
        next.kill_switch = enabled;
        next.save(path)?;
        *slot().write().unwrap() = Arc::new(next);
        Ok(())
    }

    pub fn replace(cfg: Arc<Self>) {
        *slot().write().unwrap() = cfg;
        DISABLED_DOMAINS.lock().unwrap().clear();
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        migration::save(self, path)
    }
}

impl Default for Ssh {
    fn default() -> Self {
        Self {
            target: "user@192.168.0.1".into(),
            max_tunnels: 4,
            connections_per_tunnel: 30,
            cooldown_secs: 15,
            idle_secs: 120,
        }
    }
}

impl Default for Socks {
    fn default() -> Self {
        Self { port: 1080 }
    }
}

impl Default for Tun {
    fn default() -> Self {
        Self {
            address: "10.0.0.2".into(),
            gateway: "10.0.0.1".into(),
            netmask: "255.255.255.0".into(),
            mtu: 1500,
            fake_ip_range: "198.18.0.0/15".parse().unwrap(),
            buffer_size: 32768,
            nodelay: true,
            keepalive_secs: 30,
            min_ttl_secs: 60,
            static_routes: vec![],
        }
    }
}

impl Default for Dns {
    fn default() -> Self {
        Self {
            listen_addr: "127.0.0.1:53".into(),
            upstream_addr: "1.1.1.1:53".into(),
            upstream_socks_addr: "8.8.8.8:53".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let raw =
            std::fs::read_to_string("config.example.yml").expect("config.example.yml present");
        let cfg: Config = migration::parse(&raw).expect("config.example.yml parses");
        assert_eq!(cfg.socks.addr(), format!("127.0.0.1:{}", cfg.socks.port));
        assert!(!cfg.domains.is_empty());
        routing::validate(&cfg).unwrap();
    }

    #[test]
    fn empty_yaml_yields_defaults() {
        let cfg: Config = serde_yaml::from_str("{}").unwrap();
        assert_eq!(cfg.socks.port, 1080);
        assert_eq!(cfg.tun.gateway, "10.0.0.1");
    }
}
