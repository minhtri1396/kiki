//! Moves an old flat agent file into its category folder.

use std::fs;

use anyhow::{anyhow, Result};
use kiki_agentdef as agentdef;
use kiki_util::path::{is_abs, join};

use crate::disk::{has_agent_markdown, mkdir_all, move_file, not_exist, path_err};

/// Creates the agent folder when it is missing, and moves a top-level `<id>.md`
/// into its category folder. It does not write agent files. A template does that.
pub fn ensure(dir: &str, _default_tool: &str) -> Result<()> {
    let dir = dir.trim();
    if dir.is_empty() || !is_abs(dir) {
        return Err(anyhow!("agent path is not set"));
    }
    mkdir_all(dir)?;
    if !has_agent_markdown(dir)? {
        return Ok(());
    }
    for agent in agentdef::CATALOG.iter() {
        adopt_flat_file(dir, agent)?;
    }
    Ok(())
}

fn category_name(group: &str) -> String {
    group.trim().to_lowercase()
}

/// `<dir>/<category>/<id>.md` for a catalog agent.
fn category_path(dir: &str, agent: &agentdef::Agent) -> String {
    join(&[dir, &category_name(&agent.group), &format!("{}.md", agent.id)])
}

/// Moves `<dir>/<id>.md` into the agent's category folder unless a file is already there.
fn adopt_flat_file(dir: &str, agent: &agentdef::Agent) -> Result<()> {
    let dest = category_path(dir, agent);
    match fs::metadata(&dest) {
        Ok(_) => return Ok(()),
        Err(e) if !not_exist(&e) => return Err(path_err("stat", &dest, &e)),
        Err(_) => {}
    }
    let legacy = join(&[dir, &format!("{}.md", agent.id)]);
    match fs::metadata(&legacy) {
        Ok(_) => {}
        Err(e) if not_exist(&e) => return Ok(()),
        Err(e) => return Err(path_err("stat", &legacy, &e)),
    }
    move_file(&legacy, &dest)
}
