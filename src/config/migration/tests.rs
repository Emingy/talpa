use super::*;
use std::fs;
use tempfile::tempdir;

const OLD: &str = r#"# old Talpa
ssh:
  target: "alex@10.10.0.5"
socks:
  port: 11080
tun:
  mtu: 1350
  static_routes: ["192.168.*", "10.8.0.0/16", "10.20.3.8"]
dns:
  upstream_socks_addr: "10.10.0.2:53"
domains: ["**.example.org"]
"#;

#[test]
fn upgrades_once_without_overwriting_backups() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("custom.yml");
    let existing = dir.path().join("custom.yml.v0.bak");
    fs::write(&existing, "previous")?;
    fs::write(&path, OLD)?;
    let before = Config::read_from(&path)?;
    assert_eq!(fs::read_to_string(&path)?, OLD);
    prepare(&path, None)?;
    let upgraded = fs::read_to_string(&path)?;
    assert_eq!(fs::read_to_string(existing)?, "previous");
    assert_eq!(
        fs::read_to_string(dir.path().join("custom.yml.v0.bak.1"))?,
        OLD
    );
    assert_eq!(utils::decode(&upgraded)?.0, constants::VERSION);
    assert_eq!(
        serde_json::to_value(before)?,
        serde_json::to_value(Config::read_from(&path)?)?
    );
    prepare(&path, None)?;
    assert_eq!(fs::read_to_string(&path)?, upgraded);
    assert_eq!(fs::read_dir(dir.path())?.count(), 3);
    Ok(())
}

#[test]
fn preserves_custom_settings_and_empty_legacy_lists() -> Result<()> {
    let (version, cfg) = utils::decode(
        "tun:\n  static_routes:\n  mtu: 1400\nkill_switch: true\nssh:\n  max_tunnels: 6\nprofiles:\n  - name: dev\n    target: u@dev\n    enabled: true\n",
    )?;
    assert_eq!(version, 0);
    assert!(cfg.tun.static_routes.is_empty());
    assert!(cfg.kill_switch && cfg.profiles[0].enabled);
    assert_eq!(cfg.ssh.max_tunnels, 6);
    Ok(())
}

#[test]
fn rejects_future_or_broken_files_without_changes() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("config.yml");
    for raw in [
        "schema_version: 99",
        "schema_version: invalid",
        "domains: [",
        "unknown: value",
        "ssh: {max_tunnels: 0}",
    ] {
        fs::write(&path, raw)?;
        assert!(prepare(&path, None).is_err());
        assert_eq!(fs::read_to_string(&path)?, raw);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    }
    Ok(())
}

#[test]
fn initializes_current_template_and_keeps_version_after_edit() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("config.yml");
    prepare(&path, None)?;
    let original = fs::read_to_string(&path)?;
    prepare(&path, None)?;
    assert_eq!(fs::read_to_string(&path)?, original);
    let mut cfg = Config::read_from(&path)?;
    cfg.kill_switch = true;
    cfg.save(&path)?;
    assert_eq!(
        utils::decode(&fs::read_to_string(&path)?)?.0,
        constants::VERSION
    );
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}

#[test]
fn imports_toml_only_when_yaml_missing() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("config.yml");
    let source = path.with_extension("toml");
    let raw = r#"domains=["**.corp.test"]
ips=["172.16.*"]
[ssh_tunnel]
user="alex"
host="gateway.test"
ssh_port=2222
local_port=11111
password="not-copied"
[dns]
listen_port=5300
upstream_dns="dns.corp.test:53"
fallback_dns="1.1.1.1:53"
"#;
    fs::write(&source, raw)?;
    prepare(&path, Some(&source))?;
    assert_eq!(fs::read_to_string(&source)?, raw);
    assert!(!fs::read_to_string(&path)?.contains("not-copied"));
    let cfg = Config::read_from(&path)?;
    assert_eq!(cfg.ssh.target, "ssh://alex@gateway.test:2222");
    assert_eq!(cfg.socks.port, 11111);
    assert_eq!(cfg.tun.static_routes, ["172.16.*"]);
    assert_eq!(cfg.dns.upstream_socks_addr, "dns.corp.test:53");
    fs::write(&path, OLD)?;
    prepare(&path, Some(&source))?;
    assert_eq!(Config::read_from(&path)?.socks.port, 11080);
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_symlink_without_replacing_target() -> Result<()> {
    let dir = tempdir()?;
    let file = dir.path().join("original.yml");
    let link = dir.path().join("config.yml");
    fs::write(&file, OLD)?;
    std::os::unix::fs::symlink(&file, &link)?;
    assert!(prepare(&link, None).is_err());
    assert_eq!(fs::read_to_string(file)?, OLD);
    assert!(link.is_symlink());
    Ok(())
}

#[test]
fn does_not_overwrite_unrecognized_toml() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("config.yml");
    let old = path.with_extension("toml");
    fs::write(&old, "domains=[]")?;
    assert!(prepare(&path, Some(&old)).is_err());
    assert!(!path.exists());
    assert_eq!(fs::read_to_string(old)?, "domains=[]");
    Ok(())
}
