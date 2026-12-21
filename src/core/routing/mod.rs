#[cfg(test)]
mod tests;
mod types;
mod utils;

use crate::{
    config::{Config, domain_enabled},
    error::Error,
};
use ipnet::Ipv4Net;
use std::{
    net::Ipv4Addr,
    sync::{LazyLock, Mutex},
};
use utils::*;

static TABLE: LazyLock<Mutex<types::Addresses>> = LazyLock::new(Default::default);

pub fn address(net: Ipv4Net, name: &str) -> Result<Ipv4Addr, Error> {
    allocate(&mut TABLE.lock().unwrap(), net, name)
}

pub fn domain(ip: Ipv4Addr) -> Option<String> {
    TABLE.lock().unwrap().by_ip.get(&ip).cloned()
}

pub fn valid_ssh_target(target: &str) -> bool {
    !target.is_empty()
        && !target.starts_with('-')
        && !target.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub fn valid_domain(name: &str) -> bool {
    valid_mask(name) && !name.contains('*') && !name.starts_with('-')
}

pub fn matches(domain: &str, mask: &str) -> bool {
    let mask = mask.to_ascii_lowercase();
    let base = crate::platform::mask_base(&mask);
    if mask.starts_with("**.") {
        return domain == base || domain.ends_with(&format!(".{base}"));
    }
    if mask.starts_with("*.") {
        return domain
            .strip_suffix(&format!(".{base}"))
            .is_some_and(|p| !p.contains('.'));
    }
    domain == base
}

pub fn rule<'a>(cfg: &'a Config, domain: &str) -> Option<(&'a str, Option<&'a str>)> {
    let primary = cfg
        .domains
        .iter()
        .map(|m| (m, Some(cfg.ssh.target.as_str())));
    let profiles = cfg
        .profiles
        .iter()
        .filter(|p| p.enabled)
        .flat_map(|p| p.domains.iter().map(|m| (m, Some(p.target.as_str()))));
    primary
        .chain(profiles)
        .chain(cfg.direct.iter().map(|m| (m, None)))
        .filter(|(m, t)| (t.is_none() || domain_enabled(m)) && matches(domain, m))
        .max_by_key(|(m, t)| {
            (
                crate::platform::mask_base(m).len(),
                !m.starts_with('*'),
                !m.starts_with("**"),
                t.is_none(),
            )
        })
        .map(|(m, t)| (m.as_str(), t))
}

pub fn routes(cfg: &Config) -> impl Iterator<Item = (Ipv4Net, &str)> {
    let primary = cfg
        .tun
        .static_routes
        .iter()
        .map(|s| (s, cfg.ssh.target.as_str()));
    let profiles = cfg
        .profiles
        .iter()
        .filter(|p| p.enabled)
        .flat_map(|p| p.static_routes.iter().map(|s| (s, p.target.as_str())));
    primary
        .chain(profiles)
        .filter_map(|(s, t)| parse_prefix(s).map(|n| (n, t)))
}

pub fn validate(cfg: &Config) -> anyhow::Result<()> {
    validate_limits(cfg)?;
    let mut names = std::collections::HashSet::new();
    if !valid_ssh_target(&cfg.ssh.target) {
        return Err(Error::Invalid("ssh.target".into()).into());
    }
    for p in &cfg.profiles {
        if p.name.trim().is_empty() || !names.insert(&p.name) || !valid_ssh_target(&p.target) {
            return Err(Error::Invalid("profiles".into()).into());
        }
    }
    let masks = cfg
        .domains
        .iter()
        .chain(cfg.profiles.iter().flat_map(|p| &p.domains))
        .chain(&cfg.direct)
        .chain(&cfg.protected_domains)
        .chain(&cfg.fallback_domains);
    if let Some(bad) = masks.into_iter().find(|m| !valid_mask(m)) {
        return Err(Error::Invalid(bad.clone()).into());
    }
    if !cfg.probe_domain.is_empty() && !valid_domain(&cfg.probe_domain) {
        return Err(Error::Invalid("probe_domain".into()).into());
    }
    validate_networks(cfg)
}

pub fn validate_networks(cfg: &Config) -> anyhow::Result<()> {
    let tun = &cfg.tun;
    let fake = tun.fake_ip_range;
    let address = tun
        .address
        .parse()
        .map_err(|_| Error::Invalid("address".into()))?;
    let mask = tun
        .netmask
        .parse()
        .map_err(|_| Error::Invalid("netmask".into()))?;
    let link =
        Ipv4Net::with_netmask(address, mask).map_err(|_| Error::Invalid("netmask".into()))?;
    let gateway = tun
        .gateway
        .parse::<Ipv4Addr>()
        .map_err(|_| Error::Invalid("gateway".into()))?;
    if !(8..=30).contains(&fake.prefix_len())
        || fake != fake.trunc()
        || fake.contains(&link)
        || link.contains(&fake)
        || fake.contains(&gateway)
    {
        return Err(Error::Conflict(fake.to_string()).into());
    }
    let upstream = cfg.dns.upstream_addr.parse::<std::net::SocketAddrV4>()?;
    if fake.contains(upstream.ip()) || routes(cfg).any(|(net, _)| net.contains(upstream.ip())) {
        return Err(Error::Conflict(upstream.to_string()).into());
    }
    for raw in tun
        .static_routes
        .iter()
        .chain(cfg.profiles.iter().flat_map(|p| &p.static_routes))
    {
        let net = parse_prefix(raw).ok_or_else(|| Error::Invalid(raw.clone()))?;
        if fake.contains(&net) || net.contains(&fake) {
            return Err(Error::Conflict(raw.clone()).into());
        }
    }
    Ok(())
}

pub fn check_interfaces(cfg: &Config) -> anyhow::Result<()> {
    let fake = cfg.tun.fake_ip_range;
    for iface in if_addrs::get_if_addrs()? {
        if let if_addrs::IfAddr::V4(v) = iface.addr
            && let Ok(net) = Ipv4Net::with_netmask(v.ip, v.netmask)
            && net.prefix_len() != 0
            && (net.contains(&fake) || fake.contains(&net))
        {
            return Err(Error::Conflict(iface.name).into());
        }
    }
    for target in cfg.targets() {
        if let Ok(ip) = target
            .rsplit('@')
            .next()
            .and_then(|host| host.split(':').next())
            .unwrap_or_default()
            .parse::<Ipv4Addr>()
            && (fake.contains(&ip) || routes(cfg).any(|(net, _)| net.contains(&ip)))
        {
            return Err(Error::Conflict(ip.to_string()).into());
        }
    }
    Ok(())
}
