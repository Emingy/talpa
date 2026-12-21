//! macOS backend: BSD `route`, `/etc/resolver` split-DNS, `dscacheutil`/
//! `mDNSResponder` cache flush, `kill`, `open`.

use anyhow::{Context, Result};
use tokio::process::Command;

use super::{DnsConfigurator, RouteManager, ShellOpen, TunHandle, mask_base};
use crate::config;

const OWNER: &str = "# Talpa split DNS\n";

pub struct MacOs;

/// `-host` for a single IP, `-net` for a CIDR subnet (`a.b.c.d/n`).
fn route_flag(dst: &str) -> &'static str {
    if dst.contains('/') { "-net" } else { "-host" }
}

#[cfg(test)]
mod tests;

fn route_query(dst: &str) -> [&str; 4] {
    ["-n", "get", route_flag(dst), dst]
}

fn route_matches_tun(output: &str, tun: &TunHandle) -> bool {
    let mut fields = output.lines().filter_map(|line| {
        let (key, value) = line.split_once(':')?;
        Some((key.trim(), value.trim()))
    });
    fields
        .clone()
        .any(|field| field == ("gateway", tun.gateway.as_str()))
        && fields.any(|field| field == ("interface", tun.name.as_str()))
}

impl RouteManager for MacOs {
    async fn add_route(tun: &TunHandle, dst: &str) -> Result<()> {
        // Skip if it already points through us, so we don't log "File exists".
        if Self::route_present(tun, dst).await {
            return Ok(());
        }
        let status = Command::new("route")
            .args(["add", route_flag(dst), dst, &tun.gateway])
            .status()
            .await
            .context("failed to run route add")?;
        if !status.success() {
            anyhow::bail!("route add failed for {dst}");
        }
        Ok(())
    }

    async fn del_route(tun: &TunHandle, dst: &str) -> Result<()> {
        Command::new("route")
            .args(["delete", route_flag(dst), dst, &tun.gateway])
            .status()
            .await
            .context("failed to run route delete")?;
        Ok(())
    }

    async fn route_present(tun: &TunHandle, dst: &str) -> bool {
        Command::new("route")
            .args(route_query(dst))
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .output()
            .await
            .is_ok_and(|o| {
                o.status.success() && route_matches_tun(&String::from_utf8_lossy(&o.stdout), tun)
            })
    }

    fn configure_tun(c: &mut tun::Configuration, tun: &config::Tun) {
        // utun on macOS uses a peer (destination) address; the route target is
        // that gateway. The crate strips/adds the 4-byte AF header itself
        // (packet_information defaults to true), so ipstack PI stays false.
        c.address(&tun.address)
            .netmask(&tun.netmask)
            .destination(&tun.gateway)
            .mtu(tun.mtu);
    }
}

impl DnsConfigurator for MacOs {
    /// Writes a `/etc/resolver/<base>` file per enabled mask so macOS resolves
    /// those domains via us, and removes the file for disabled ones.
    async fn apply(_tun: Option<&TunHandle>, listen_addr: &str, masks: &[String]) -> Result<()> {
        tokio::fs::create_dir_all("/etc/resolver").await?;
        let socket = listen_addr.parse::<std::net::SocketAddr>()?;
        let body = format!(
            "{OWNER}nameserver {}\nport {}\n",
            socket.ip(),
            socket.port()
        );
        for mask in masks {
            let path = format!("/etc/resolver/{}", mask_base(mask));
            match tokio::fs::read_to_string(&path).await {
                Ok(existing) if existing == body => continue,
                Ok(existing) if existing.starts_with(OWNER) => {
                    tokio::fs::remove_file(&path).await?
                }
                Ok(_) => return Err(crate::error::Error::Conflict(path).into()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            use tokio::io::AsyncWriteExt;
            let mut file = tokio::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(path)
                .await?;
            file.write_all(body.as_bytes()).await?;
            file.flush().await?;
        }
        Ok(())
    }

    async fn clear(_tun: Option<&TunHandle>, masks: &[String]) {
        for mask in masks {
            let path = format!("/etc/resolver/{}", mask_base(mask));
            if tokio::fs::read_to_string(&path)
                .await
                .is_ok_and(|s| s.starts_with(OWNER))
            {
                let _ = tokio::fs::remove_file(path).await;
            }
        }
    }

    async fn flush_cache() {
        let _ = Command::new("dscacheutil")
            .arg("-flushcache")
            .status()
            .await;
        let _ = Command::new("killall")
            .args(["-HUP", "mDNSResponder"])
            .status()
            .await;
        log::info!("[DNS] cache flushed");
    }
}

impl ShellOpen for MacOs {
    fn open_path(path: &str) -> Result<()> {
        std::process::Command::new("open")
            .args(["-t", path])
            .spawn()?;
        Ok(())
    }

    fn open_url(url: &str) -> Result<()> {
        // No `-t`: let the default browser handle the URL.
        std::process::Command::new("open").arg(url).spawn()?;
        Ok(())
    }
}
