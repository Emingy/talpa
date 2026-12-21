use super::types::Addresses;
use crate::error::Error;
use ipnet::Ipv4Net;
use std::net::Ipv4Addr;

pub(super) fn allocate(table: &mut Addresses, net: Ipv4Net, name: &str) -> Result<Ipv4Addr, Error> {
    let key = (net, name.to_owned());
    if let Some(ip) = table.by_name.get(&key) {
        return Ok(*ip);
    }
    let offset = table.offsets.entry(net).or_insert(1);
    while *offset < u32::from(net.hostmask()) {
        let ip = Ipv4Addr::from(u32::from(net.network()) + *offset);
        *offset += 1;
        if table.by_ip.contains_key(&ip) {
            continue;
        }
        table.by_ip.insert(ip, name.to_owned());
        table.by_name.insert(key, ip);
        return Ok(ip);
    }
    Err(Error::Exhausted)
}

pub(super) fn parse_prefix(raw: &str) -> Option<Ipv4Net> {
    if let Some(prefix) = raw.strip_suffix(".*") {
        let parts = prefix
            .split('.')
            .map(str::parse::<u8>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        if !(1..=3).contains(&parts.len()) {
            return None;
        }
        let mut bytes = [0; 4];
        bytes[..parts.len()].copy_from_slice(&parts);
        return Ipv4Net::new(bytes.into(), parts.len() as u8 * 8).ok();
    }
    if let Ok(ip) = raw.parse::<Ipv4Addr>() {
        return Some(ip.into());
    }
    raw.parse::<Ipv4Net>()
        .ok()
        .filter(|n| n.prefix_len() > 0 && n.trunc() == *n)
}

pub(super) fn valid_mask(mask: &str) -> bool {
    let base = crate::platform::mask_base(mask);
    !base.is_empty()
        && base.len() <= 253
        && base.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

pub(super) fn validate_limits(cfg: &crate::config::Config) -> anyhow::Result<()> {
    let ssh = &cfg.ssh;
    let tun = &cfg.tun;
    for (field, accepted) in [
        ("max_tunnels", (1..=32).contains(&ssh.max_tunnels)),
        (
            "connections_per_tunnel",
            (1..=100000).contains(&ssh.connections_per_tunnel),
        ),
        ("cooldown_secs", (1..=86400).contains(&ssh.cooldown_secs)),
        ("idle_secs", (1..=86400).contains(&ssh.idle_secs)),
        ("port", cfg.socks.port != 0),
        ("mtu", (576..=9000).contains(&tun.mtu)),
        ("buffer_size", (1024..=1048576).contains(&tun.buffer_size)),
        ("keepalive_secs", tun.keepalive_secs <= 86400),
        ("min_ttl_secs", (1..=86400).contains(&tun.min_ttl_secs)),
    ] {
        if !accepted {
            return Err(Error::Invalid(field.to_owned()).into());
        }
    }
    let remote = &cfg.dns.upstream_socks_addr;
    if !remote.rsplit_once(':').is_some_and(|(host, port)| {
        super::valid_domain(host) && port.parse::<u16>().is_ok_and(|p| p > 0)
    }) {
        return Err(Error::Invalid("dns.upstream_socks_addr".into()).into());
    }
    let listen = cfg
        .dns
        .listen_addr
        .parse::<std::net::SocketAddr>()
        .map_err(|_| Error::Invalid("dns.listen_addr".into()))?;
    if !listen.ip().is_loopback()
        || !listen.is_ipv4()
        || (!cfg!(target_os = "macos") && listen.port() != 53)
        || cfg.dns.upstream_addr == cfg.dns.listen_addr
    {
        return Err(Error::Invalid("dns.listen_addr".into()).into());
    }
    for addr in [&cfg.dns.listen_addr, &cfg.dns.upstream_addr] {
        let socket = addr
            .parse::<std::net::SocketAddr>()
            .map_err(|_| Error::Invalid(addr.clone()))?;
        if !socket.is_ipv4() || socket.port() == 0 {
            return Err(Error::Invalid(addr.clone()).into());
        }
    }
    Ok(())
}
