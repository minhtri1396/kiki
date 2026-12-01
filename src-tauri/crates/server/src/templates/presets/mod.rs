//! Preset agent files copied when a built-in template is applied on a fresh setup.

mod feature_implementation;

use anyhow::Result;
use kiki_agentfile as agentfile;
use kiki_util::path::join;

/// Writes preset agent markdown files that are not already on disk.
pub fn install_agents(template_id: &str, dir: &str) -> Result<()> {
    match template_id {
        "feature-implementation" => feature_implementation::install(dir),
        _ => {
            agentfile::ensure(dir, "cursor")?;
            agentfile::install_missing(dir, "cursor")
        }
    }
}

/// Returns the absolute path for one preset file: `<dir>/<category>/<file>.md`.
pub(crate) fn agent_path(dir: &str, category: &str, file: &str) -> String {
    join(&[dir, category, file])
}
