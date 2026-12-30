//! The plugins turned on for this computer, in plugins.yaml.

use std::fs;

use anyhow::{anyhow, Result};
use kiki_plugin::Selection;
use kiki_yaml::{Mapping, Value};

use super::lenient::{get_strings, read_map};
use crate::fsutil;
use crate::store::Store;
use kiki_util::path::{dir, join};

impl Store {
    fn plugins_path(&self) -> String {
        join(&[&dir(&self.path), "plugins.yaml"])
    }

    /// Plugins reads the plugins turned on for this computer.
    /// A missing file means KIKI task is on. An empty `enabled` list means every plugin is off.
    pub fn plugins(&self) -> Result<Selection> {
        let _guard = self.lock();
        self.read_plugins()
    }

    fn read_plugins(&self) -> Result<Selection> {
        let raw = match fs::read(self.plugins_path()) {
            Ok(raw) => raw,
            Err(err) => {
                if fsutil::not_exist(&err) {
                    return Ok(Selection::defaults());
                }
                return Err(err.into());
            }
        };
        parse_plugins(&String::from_utf8_lossy(&raw)).map_err(|err| anyhow!("read plugin settings: {err}"))
    }

    /// SavePlugins stores which plugins are turned on.
    /// An empty selection is still written, so a later read does not turn KIKI task back on.
    /// Agents read the setup file, not this one.
    pub fn save_plugins(&self, cfg: &Selection) -> Result<()> {
        let _guard = self.lock();
        self.write_plugins(cfg)
    }

    fn write_plugins(&self, cfg: &Selection) -> Result<()> {
        let path = self.plugins_path();
        let ids: Vec<Value> = cfg.enabled_ids().into_iter().map(Value::from).collect();
        let text = format!(
            "# Plugins turned on for this computer. Agents do not read this file.\n{}",
            Mapping::new().set("enabled", Value::Seq(ids)).emit()
        );
        let tmp = format!("{path}.tmp");
        fsutil::write_file(&tmp, text.as_bytes(), 0o644)?;
        if let Err(err) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(err.into());
        }
        Ok(())
    }
}

fn parse_plugins(raw: &str) -> Result<Selection> {
    let map = read_map(raw)?;
    let ids = get_strings(&map, "enabled")?.unwrap_or_default();
    Ok(Selection::from_ids(ids))
}
