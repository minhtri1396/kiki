//! Removing the Orca state of a finished task: its terminals and worktrees. The sidebar folder and the
//! projects are shared by every task, so they stay.

#[cfg(test)]
mod tests;

use crate::backend::Backend;
use crate::names::task_worktree_name;
use crate::names::{feature_branch, valid_branch_slug};
use crate::wire::{json_ok, orca_gone};
use crate::worktrees::{locate, task_worktree};
use anyhow::{anyhow, Result};
use kiki_util::Ctx;
use std::collections::{BTreeMap, HashSet};

/// TaskScope is the Orca state created for one Kiki task.
/// ID is the task id: the worktree of each repo is named `{id}-{repo}`.
/// Folders maps a repo kind to that repo's folder, which can sit inside a larger git checkout.
#[derive(Clone, Debug, Default)]
pub struct TaskScope {
    pub id: String,
    pub slug: String,
    pub ticket: String,
    pub repos: Vec<String>,
    pub folders: BTreeMap<String, String>,
    pub terminals: Vec<String>,
}

/// The distinct non-blank entries, trimmed, in order.
fn distinct_trimmed(items: &[String]) -> Vec<&str> {
    let mut seen: HashSet<&str> = HashSet::new();
    items
        .iter()
        .map(|item| item.trim())
        .filter(|item| !item.is_empty() && seen.insert(item))
        .collect()
}

pub(crate) struct Cleanup {
    backend: Backend,
}

impl Cleanup {
    pub(crate) fn new(backend: Backend) -> Cleanup {
        Cleanup { backend }
    }

    /// Closes the task's agent terminals and removes its worktrees.
    /// The sidebar folder and the projects always stay.
    pub(crate) fn remove_task(&self, ctx: &Ctx, scope: &TaskScope) -> Result<()> {
        self.backend.cli.ensure_running(ctx)?;
        for handle in distinct_trimmed(&scope.terminals) {
            self.run_gone(ctx, &["terminal", "close", "--terminal", handle, "--tab", "--json"])?;
        }
        for kind in distinct_trimmed(&scope.repos) {
            let branch = if valid_branch_slug(&scope.slug) {
                feature_branch(&scope.ticket, &scope.slug, kind)?
            } else {
                String::new()
            };
            let root = scope.folders.get(kind).cloned().unwrap_or_default();
            self.remove_task_worktree(ctx, &root, &scope.id, kind, &branch)?;
        }
        Ok(())
    }

    /// Removes the worktree of repo `repo` of the task. It is found in the listing of the repo's git checkout
    /// and removed by its Orca id, because the main worktree can have the same path. When it is not listed, it
    /// is removed by branch, then by name.
    fn remove_task_worktree(&self, ctx: &Ctx, folder: &str, task_id: &str, repo: &str, branch: &str) -> Result<()> {
        let folder = folder.trim();
        let task_id = task_id.trim();
        if !folder.is_empty() && !task_id.is_empty() {
            let root = locate(folder).root;
            let listed = self.backend.cli.command_output(
                ctx,
                &["worktree", "list", "--repo", format!("path:{root}").as_str(), "--json"],
            );
            if let Ok(listed) = listed {
                if let Some(worktree) = task_worktree(&listed, task_id, repo) {
                    return self.remove_worktree(ctx, &worktree.selector);
                }
            }
        }
        if !branch.is_empty() {
            return self.remove_worktree(ctx, &format!("branch:{branch}"));
        }
        if !task_id.is_empty() {
            return self.remove_worktree(ctx, &format!("name:{}", task_worktree_name(task_id, repo)));
        }
        Ok(())
    }

    fn remove_worktree(&self, ctx: &Ctx, selector: &str) -> Result<()> {
        self.run_gone(ctx, &["worktree", "rm", "--worktree", selector, "--json"])
    }

    /// Runs a removal command; "already gone" counts as success.
    fn run_gone<S: AsRef<str>>(&self, ctx: &Ctx, args: &[S]) -> Result<()> {
        let out = self.backend.cli.command_output(ctx, args)?;
        if json_ok(&out) || orca_gone(&out) {
            return Ok(());
        }
        Err(anyhow!("orca {} failed\n{}", args[0].as_ref(), crate::cli::trim(&out)))
    }
}
