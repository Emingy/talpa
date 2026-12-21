use super::types::Addresses;
use super::*;

#[test]
fn normalizes_routes() {
    for (raw, expected) in [
        ("192.168.*", "192.168.0.0/16"),
        ("10.*", "10.0.0.0/8"),
        ("1.2.3.4", "1.2.3.4/32"),
        ("10.2.3.*", "10.2.3.0/24"),
    ] {
        assert_eq!(parse_prefix(raw).unwrap().to_string(), expected);
    }
    for bad in ["10.*.4", "1.2.3.4.*", "0.0.0.0/0", "10.0.1.1/16", "256.*"] {
        assert!(parse_prefix(bad).is_none())
    }
}

#[test]
fn never_reassigns_cached_addresses() {
    let mut table = Addresses::default();
    let net = "198.18.0.0/30".parse().unwrap();
    let first = allocate(&mut table, net, "a").unwrap();
    assert_ne!(first, allocate(&mut table, net, "b").unwrap());
    assert!(allocate(&mut table, net, "c").is_err());
    assert_eq!(first, allocate(&mut table, net, "a").unwrap());
}

#[test]
fn rejects_conflicts_and_invalid_masks() {
    let mut cfg = Config::default();
    cfg.tun.static_routes.push("198.18.*".into());
    assert!(validate(&cfg).is_err());
    cfg.tun.static_routes.clear();
    cfg.domains.push("../bad".into());
    assert!(validate(&cfg).is_err());
}

#[test]
fn most_specific_rule_wins() {
    let cfg = Config {
        domains: vec!["**.example.org".into(), "api.dev.example.org".into()],
        direct: vec!["**.dev.example.org".into()],
        ..Default::default()
    };
    assert!(rule(&cfg, "dev.example.org").unwrap().1.is_none());
    assert!(rule(&cfg, "api.dev.example.org").unwrap().1.is_some());
    assert!(!matches("x.y.example.org", "*.example.org"));
}

#[test]
fn protected_domains_override_fallback() {
    let mut cfg = Config {
        direct_on_failure: true,
        protected_domains: vec!["**.private.test".into()],
        ..Default::default()
    };
    assert!(cfg.allow_direct("example.org"));
    assert!(!cfg.allow_direct("in.private.test"));
    cfg.kill_switch = true;
    assert!(!cfg.allow_direct("example.org"));
}
