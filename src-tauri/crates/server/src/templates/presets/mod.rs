//! Preset agent files copied when a built-in template is applied on a fresh setup.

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
    match template_id {
        "feature-implementation" => feature_implementation::install(dir),
        _ => Err(anyhow!("unknown template {template_id}")),
    }
}

/// Returns the absolute path for one preset file: `<dir>/<category>/<file>.md`.
pub(crate) fn agent_path(dir: &str, category: &str, file: &str) -> String {
    join(&[dir, category, file])
}
