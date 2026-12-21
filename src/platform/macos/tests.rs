use super::*;

#[test]
fn queries_full_subnet_and_explicit_hosts() {
    assert_eq!(
        route_query("198.18.0.0/15"),
        ["-n", "get", "-net", "198.18.0.0/15"]
    );
    assert_eq!(route_query("10.0.1.0"), ["-n", "get", "-host", "10.0.1.0"]);
}

#[test]
fn requires_exact_gateway_and_interface() {
    let tun = TunHandle {
        name: "utun6".into(),
        gateway: "10.0.0.1".into(),
    };
    let route = "destination: 198.18.0.0\n    gateway: 10.0.0.1\n  interface: utun6\n";
    assert!(route_matches_tun(route, &tun));
    assert!(!route_matches_tun(&route.replace("utun6", "utun60"), &tun));
    assert!(!route_matches_tun(&route.replace("0.1\n", "0.10\n"), &tun));
    assert!(!route_matches_tun("gateway: 10.0.0.1", &tun));
}
