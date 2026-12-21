use ipnet::Ipv4Net;
use std::{collections::HashMap, net::Ipv4Addr};

#[derive(Default)]
pub(super) struct Addresses {
    pub(super) by_name: HashMap<(Ipv4Net, String), Ipv4Addr>,
    pub(super) by_ip: HashMap<Ipv4Addr, String>,
    pub(super) offsets: HashMap<Ipv4Net, u32>,
}
