use super::{
    constants::VERSION,
    types::{Document, LegacyConfig},
};
use crate::{config::Config, core::routing, error::Error};
use anyhow::Result;
use std::{
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) fn decode(raw: &str) -> Result<(u64, Config)> {
    let mut fields: serde_yaml::Mapping = serde_yaml::from_str(raw)?;
    let version = match fields.remove("schema_version") {
        None => 0,
        Some(value) => value
            .as_u64()
            .ok_or_else(|| Error::Invalid("schema_version".into()))?,
    };
    if version > VERSION {
        return Err(Error::NewerSchema(version).into());
    }
    let cfg: Config = serde_yaml::from_value(fields.into())?;
    routing::validate(&cfg)?;
    Ok((version, cfg))
}

fn convert_toml(raw: &str) -> Result<Config> {
    let old: LegacyConfig =
        toml::from_str(raw).map_err(|_| Error::Invalid("config.toml / ssh_tunnel".into()))?;
    let ssh = old.ssh_tunnel;
    if ssh.user.is_empty() || ssh.host.is_empty() || ssh.ssh_port == 0 {
        return Err(Error::Invalid("ssh_tunnel".into()).into());
    }
    let mut cfg = Config {
        domains: old.domains,
        ..Default::default()
    };
    cfg.ssh.target = if ssh.ssh_port == 22 {
        format!("{}@{}", ssh.user, ssh.host)
    } else {
        format!("ssh://{}@{}:{}", ssh.user, ssh.host, ssh.ssh_port)
    };
    cfg.socks.port = ssh.local_port;
    cfg.tun.static_routes = old.ips;
    if let Some(dns) = old.dns {
        cfg.dns.upstream_socks_addr = dns.upstream_dns;
        cfg.dns.upstream_addr = dns.fallback_dns;
        if cfg!(target_os = "macos") {
            cfg.dns.listen_addr = format!("127.0.0.1:{}", dns.listen_port)
        }
    }
    routing::validate(&cfg)?;
    Ok(cfg)
}

pub(super) fn stage(cfg: &Config, path: &Path) -> Result<NamedTempFile> {
    routing::validate(cfg)?;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = NamedTempFile::new_in(dir)?;
    serde_yaml::to_writer(
        &mut file,
        &Document {
            schema_version: VERSION,
            settings: cfg,
        },
    )?;
    match path.symlink_metadata() {
        Ok(meta) if !meta.file_type().is_file() => {
            return Err(std::io::Error::from(ErrorKind::InvalidInput).into());
        }
        #[cfg(unix)]
        Ok(meta) => {
            use std::os::unix::fs::MetadataExt;
            std::os::unix::fs::fchown(file.as_file(), Some(meta.uid()), Some(meta.gid()))?;
            file.as_file().set_permissions(meta.permissions())?;
        }
        #[cfg(not(unix))]
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    file.as_file().sync_all()?;
    Ok(file)
}

fn backup(path: &Path, raw: &str, version: u64) -> Result<PathBuf> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut copy = NamedTempFile::new_in(dir)?;
    copy.write_all(raw.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = path.metadata()?;
        std::os::unix::fs::fchown(copy.as_file(), Some(meta.uid()), Some(meta.gid()))?;
    }
    copy.as_file().sync_all()?;
    let base = path.as_os_str();
    for index in 0..1000 {
        let mut name = base.to_os_string();
        name.push(format!(".v{version}.bak"));
        if index > 0 {
            name.push(format!(".{index}"))
        }
        match copy.persist_noclobber(&name) {
            Ok(_) => return Ok(name.into()),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => copy = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
    Err(std::io::Error::from(ErrorKind::AlreadyExists).into())
}

pub(super) fn upgrade_yaml(path: &Path) -> Result<Option<PathBuf>> {
    let raw = std::fs::read_to_string(path)?;
    let (version, cfg) = decode(&raw)?;
    if version == VERSION {
        return Ok(None);
    }
    let file = stage(&cfg, path)?;
    let backup = backup(path, &raw, version)?;
    if std::fs::read(path)? != raw.as_bytes() {
        return Err(Error::ConfigChanged.into());
    }
    file.persist(path)?;
    Ok(Some(backup))
}

pub(super) fn import_toml(source: &Path, path: &Path) -> Result<()> {
    let cfg = convert_toml(&std::fs::read_to_string(source)?)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?
    }
    stage(&cfg, path)?.persist_noclobber(path)?;
    Ok(())
}
