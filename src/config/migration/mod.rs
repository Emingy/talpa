mod constants;
#[cfg(test)]
mod tests;
mod types;
mod utils;

use super::Config;
use anyhow::Result;
pub use constants::FAILED;
use std::path::Path;

pub(super) fn parse(raw: &str) -> Result<Config> {
    Ok(utils::decode(raw)?.1)
}

pub(super) fn save(cfg: &Config, path: &Path) -> Result<()> {
    utils::stage(cfg, path)?.persist(path)?;
    Ok(())
}

pub fn prepare(path: &Path, legacy: Option<&Path>) -> Result<()> {
    if path.try_exists()? {
        if let Some(backup) = utils::upgrade_yaml(path)? {
            log::info!(
                "{}",
                constants::MIGRATED.replace("{}", &backup.to_string_lossy())
            );
        }
    } else if let Some(source) = legacy
        && source.try_exists()?
    {
        utils::import_toml(source, path)?;
        log::info!(
            "{}",
            constants::IMPORTED.replace("{}", &source.to_string_lossy())
        );
    } else {
        crate::paths::create_default_config(path)?;
    }
    Ok(())
}
