use super::constants::*;
use crate::{config::Config, error::Error, platform};
use hickory_proto::{
    op::{Message, Query},
    rr::{Name, RData, RecordType},
};
use std::{net::Ipv4Addr, time::Duration};
use tokio::{net::UdpSocket, process::Command, time::timeout};

pub(super) async fn lookup(cfg: &Config, name: &str) -> anyhow::Result<Ipv4Addr> {
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    socket.connect(&cfg.dns.listen_addr).await?;
    let mut request = Message::query();
    request.metadata.recursion_desired = true;
    request.queries.push(Query::query(
        Name::from_ascii(format!("{}.", name.trim_end_matches('.')))?,
        RecordType::A,
    ));
    socket.send(&request.to_vec()?).await?;
    let mut buf = [0; 4096];
    let len = timeout(Duration::from_secs(5), socket.recv(&mut buf)).await??;
    let reply = Message::from_vec(&buf[..len])?;
    if reply.metadata.id != request.metadata.id || reply.queries != request.queries {
        return Err(Error::Unavailable("DNS".into()).into());
    }
    reply
        .answers
        .into_iter()
        .find_map(|r| {
            if let RData::A(ip) = r.data {
                Some(ip.0)
            } else {
                None
            }
        })
        .ok_or_else(|| Error::Unavailable(format!("DNS {:?}", reply.metadata.response_code)).into())
}

pub(super) async fn command(cmd: &mut Command) -> anyhow::Result<String> {
    let out = timeout(
        Duration::from_secs(12),
        platform::quiet(cmd.kill_on_drop(true)).output(),
    )
    .await??;
    let response = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if !out.status.success() {
        return Err(Error::Unavailable(format!(
            "{} {}",
            response,
            String::from_utf8_lossy(&out.stderr)
        ))
        .into());
    }
    Ok(response)
}

pub(super) async fn route(ip: Ipv4Addr) -> anyhow::Result<String> {
    let ip = ip.to_string();
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("route");
    #[cfg(target_os = "macos")]
    cmd.args(["-n", "get", "-host", &ip]);
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new("ip");
    #[cfg(target_os = "linux")]
    cmd.args(["route", "get", &ip]);
    #[cfg(windows)]
    let mut cmd = Command::new("powershell");
    #[cfg(windows)]
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &format!("Find-NetRoute -RemoteIPAddress {ip} | Select-Object InterfaceAlias,NextHop"),
    ]);
    command(&mut cmd).await
}

pub(super) async fn https(name: &str, addr: &str) -> anyhow::Result<String> {
    let mut cmd = Command::new("curl");
    cmd.args([
        "-q",
        "--silent",
        "--show-error",
        "--head",
        "--max-time",
        "9",
        "--noproxy",
        "",
        "--socks5-hostname",
        addr,
        "--output",
        if cfg!(windows) { "NUL" } else { "/dev/null" },
        "--write-out",
        CURL_FORMAT,
        &format!("https://{name}/"),
    ]);
    command(&mut cmd).await
}

pub(super) async fn sample_ping(target: &str) -> Option<(u32, u32)> {
    let ip = target
        .rsplit('@')
        .next()?
        .parse::<Ipv4Addr>()
        .ok()?
        .to_string();
    let mut lost = 0;
    for _ in 0..3 {
        let mut cmd = Command::new("ping");
        #[cfg(windows)]
        cmd.args(["-n", "1", "-w", "1000", &ip]);
        #[cfg(target_os = "macos")]
        cmd.args(["-c", "1", "-W", "1000", &ip]);
        #[cfg(target_os = "linux")]
        cmd.args(["-c", "1", "-W", "1", &ip]);
        cmd.kill_on_drop(true)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        match timeout(Duration::from_secs(2), platform::quiet(&mut cmd).status()).await {
            Ok(Ok(status)) if status.success() => {}
            Ok(Err(_)) => return None,
            _ => lost += 1,
        }
    }
    Some((lost, 3))
}
