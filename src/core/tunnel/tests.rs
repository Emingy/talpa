use super::device::reject_quic;
use etherparse::PacketBuilder;

#[test]
fn rejects_only_quic_and_quotes_original_datagram() {
    let mut packet = Vec::new();
    PacketBuilder::ipv4([10, 0, 0, 2], [198, 18, 0, 1], 64)
        .udp(40000, 443)
        .write(&mut packet, &[1; 32])
        .unwrap();
    let reply = reject_quic(&packet).unwrap();
    assert_eq!(&reply[12..16], &packet[16..20]);
    assert_eq!(&reply[16..20], &packet[12..16]);
    assert_eq!(&reply[20..22], &[3, 3]);
    assert_eq!(&reply[28..], &packet[..28]);
    assert!(reject_quic(&packet[..27]).is_none());
    packet[23] = 0;
    assert!(reject_quic(&packet).is_none());
}

#[test]
fn routes_domains_and_static_addresses_separately() {
    use crate::{
        config::{Config, Profile},
        core::routing,
    };
    use tokio_socks::TargetAddr;
    let mut cfg = Config {
        domains: vec!["**.example.org".into()],
        ..Default::default()
    };
    cfg.tun.static_routes.push("192.168.*".into());
    cfg.profiles.push(Profile {
        name: "dev".into(),
        enabled: true,
        target: "dev".into(),
        static_routes: vec!["192.168.10.0/24".into()],
        ..Default::default()
    });
    let ip = routing::address(cfg.tun.fake_ip_range, "dev.example.org").unwrap();
    let dst = (ip, 443).into();
    let (_, endpoint, _) = super::utils::destination(&cfg, dst).unwrap();
    assert!(matches!(endpoint,TargetAddr::Domain(name,443) if name=="dev.example.org"));
    let dst = "192.168.10.5:80".parse().unwrap();
    let (target, endpoint, _) = super::utils::destination(&cfg, dst).unwrap();
    assert_eq!(target, "dev");
    assert!(matches!(endpoint,TargetAddr::Ip(ip) if ip==dst));
    assert!(super::utils::destination(&cfg, "203.0.113.1:80".parse().unwrap()).is_err());
}
