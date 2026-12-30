//! The plugin KIKI ships. The files are compiled into the app and written under the home folder
//! when an AI tool installs the plugin from a local path.

use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};

use crate::spec::Spec;

const KIKI_TASK_FILES: &[(&str, &str)] = &[
    (
        ".claude-plugin/plugin.json",
        include_str!("../builtin/kiki-task/.claude-plugin/plugin.json"),
    ),
    (
        ".claude-plugin/marketplace.json",
        include_str!("../builtin/kiki-task/.claude-plugin/marketplace.json"),
    ),
    (
        ".codex-plugin/plugin.json",
        include_str!("../builtin/kiki-task/.codex-plugin/plugin.json"),
    ),
    (
        ".cursor-plugin/plugin.json",
        include_str!("../builtin/kiki-task/.cursor-plugin/plugin.json"),
    ),
    (
        "skills/kiki-task/SKILL.md",
        include_str!("../builtin/kiki-task/skills/kiki-task/SKILL.md"),
    ),
];

/// Writes the shipped files for `plugin` under `home/.kiki/plugins/<id>` and returns that directory.
/// A later install replaces the files, so a newer app updates the copy the CLIs read.
pub fn materialize(home: &Path, plugin: Spec) -> Result<PathBuf> {
    let files = files(plugin.id).ok_or_else(|| anyhow!("{} has no files to install", plugin.id))?;
    let dir = plugin_dir(home, plugin.id)?;
    for (rel, body) in files {
        let path = dir.join(rel);
        if !path.starts_with(&dir) {
            return Err(anyhow!("plugin file {rel:?} is not valid"));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o644)
            .open(&path)?;
        file.write_all(body.as_bytes())?;
    }
    Ok(dir)
}

fn files(id: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match id {
        "kiki-task" => Some(KIKI_TASK_FILES),
        _ => None,
    }
}

/// `home/.kiki/plugins/<id>`. The id is a catalog id, so it cannot leave that directory.
pub fn plugin_dir(home: &Path, id: &str) -> Result<PathBuf> {
    if id.is_empty() || id.contains('/') || id.contains('\\') || id.contains("..") {
        return Err(anyhow!("plugin id is not valid"));
    }
    Ok(home.join(".kiki").join("plugins").join(id))
}
