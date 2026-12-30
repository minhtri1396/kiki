//! Preset agent files a built-in template writes. The first apply leaves a file that is already
//! on disk. Overwrite replaces those files with the template.

mod feature_implementation;

use anyhow::{anyhow, Result};
use kiki_util::path::join;

/// The agent files a template ships, as `(category/file.md, markdown)`.
/// Empty when that template has no baked agent files.
pub(crate) fn sources(template_id: &str) -> &'static [(&'static str, &'static str)] {
    match template_id {
        "feature-implementation" => feature_implementation::sources(),
        _ => &[],
    }
}

/// Writes preset agent markdown files that are not already on disk.
pub fn install_agents(template_id: &str, dir: &str) -> Result<()> {
    write_agents(template_id, dir, false)
}

/// Writes the template's agent files, replacing any file already on disk.
pub fn overwrite_agents(template_id: &str, dir: &str) -> Result<()> {
    write_agents(template_id, dir, true)
}

fn write_agents(template_id: &str, dir: &str, replace: bool) -> Result<()> {
    match template_id {
        "feature-implementation" if replace => feature_implementation::overwrite(dir),
        "feature-implementation" => feature_implementation::install(dir),
        _ => Err(anyhow!("unknown template {template_id}")),
    }
}

/// Returns the absolute path for one preset file: `<dir>/<category>/<file>.md`.
pub(crate) fn agent_path(dir: &str, category: &str, file: &str) -> String {
    join(&[dir, category, file])
}
