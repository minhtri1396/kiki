//! Removing the Orca state of a finished task: its terminals and worktrees. The sidebar folder and the
//! projects are shared by every task, so they stay.

#[cfg(test)]
mod tests;

use crate::backend::Backend;
use crate::names::task_worktree_name;
use crate::names::{feature_branch, valid_branch_slug};
use crate::wire::{json_ok, orca_gone};
use crate::worktrees::{owned_task_worktrees, search_roots, task_worktrees_for, Worktree};
use anyhow::{anyhow, Result};
use kiki_util::Ctx;
use std::collections::{BTreeMap, HashSet};

/// TaskScope is the Orca state created for one Kiki task.
/// ID is the task id. Worktrees are the Orca ids saved when those worktrees were created.
/// Folders maps a repo kind to that repo's folder, used only when a task started before its worktree id was saved.
#[derive(Clone, Debug, Default)]
pub struct TaskScope {
    pub id: String,
    pub slug: String,
    pub ticket: String,
    pub repos: Vec<String>,
    pub folders: BTreeMap<String, String>,
    pub terminals: Vec<String>,
    pub worktrees: Vec<String>,
}

/// The id that tells one worktree from another. Without an id the selector is all there is.
fn worktree_key(worktree: &Worktree) -> String {
    let id = worktree.id.trim();
    if id.is_empty() {
        worktree.selector.clone()
    } else {
        id.to_string()
    }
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
    /// The sidebar folder and the projects always stay. Every worktree named for the task is removed, including
    /// duplicates and ones that were opened on another repository's project. A saved id is removed first.
    pub(crate) fn remove_task(&self, ctx: &Ctx, scope: &TaskScope) -> Result<()> {
        self.backend.cli.ensure_running(ctx)?;
        for handle in distinct_trimmed(&scope.terminals) {
            self.run_gone(ctx, &["terminal", "close", "--terminal", handle, "--tab", "--json"])?;
        }
        let mut removed: HashSet<String> = HashSet::new();
        for id in distinct_trimmed(&scope.worktrees) {
            self.drop_worktree(ctx, &format!("id:{id}"), id, &mut removed)?;
        }
        self.sweep_named_worktrees(ctx, &scope.id, &mut removed)?;
        let has_saved = scope.worktrees.iter().any(|id| !id.trim().is_empty());
        if has_saved {
            return Ok(());
        }
        for kind in distinct_trimmed(&scope.repos) {
            let branch = if valid_branch_slug(&scope.slug) {
                feature_branch(&scope.ticket, &scope.slug, kind)?
            } else {
                String::new()
            };
            let root = scope.folders.get(kind).cloned().unwrap_or_default();
            self.remove_task_worktree(ctx, &root, &scope.id, kind, &branch, &mut removed)?;
        }
        Ok(())
    }

    /// Removes every listed worktree whose name belongs to `task_id`. A list that Orca cannot answer is skipped.
    fn sweep_named_worktrees(&self, ctx: &Ctx, task_id: &str, removed: &mut HashSet<String>) -> Result<()> {
        if task_id.trim().is_empty() {
            return Ok(());
        }
        let listed = self.backend.cli.command_output(ctx, &["worktree", "list", "--json"]);
        let Ok(listed) = listed else {
            return Ok(());
        };
        if !json_ok(&listed) {
            return Ok(());
        }
        for worktree in owned_task_worktrees(&listed, task_id) {
            let key = worktree_key(&worktree);
            self.drop_worktree(ctx, &worktree.selector, &key, removed)?;
        }
        Ok(())
    }

    /// Removes the worktrees of repo `repo` of the task. Orca keeps a workspace on the repository folder, which
    /// can sit inside a larger git checkout, so both places are listed. Every match is removed: one task can own
    /// several worktrees of the same repository. The main worktree can share the path, so each task workspace is
    /// removed by its Orca id after its terminals are closed. When none is listed, the worktree is removed by
    /// branch, then by name.
    fn remove_task_worktree(
        &self,
        ctx: &Ctx,
        folder: &str,
        task_id: &str,
        repo: &str,
        branch: &str,
        removed: &mut HashSet<String>,
    ) -> Result<()> {
        let folder = folder.trim();
        let task_id = task_id.trim();
        let mut found = false;
        if !folder.is_empty() && !task_id.is_empty() {
            for root in search_roots(folder) {
                let listed = self.backend.cli.command_output(
                    ctx,
                    &["worktree", "list", "--repo", format!("path:{root}").as_str(), "--json"],
                );
                let Ok(listed) = listed else {
                    continue;
                };
                for worktree in task_worktrees_for(&listed, task_id, repo) {
                    found = true;
                    let key = worktree_key(&worktree);
                    self.drop_worktree(ctx, &worktree.selector, &key, removed)?;
                }
            }
        }
        if found {
            return Ok(());
        }
        if !branch.is_empty() {
            return self.remove_worktree(ctx, &format!("branch:{branch}"));
        }
        if !task_id.is_empty() {
            return self.remove_worktree(ctx, &format!("name:{}", task_worktree_name(task_id, repo)));
        }
        Ok(())
    }

    /// Closes and removes one worktree. A selector already removed for this task is left alone.
    fn drop_worktree(&self, ctx: &Ctx, selector: &str, key: &str, removed: &mut HashSet<String>) -> Result<()> {
        let key = key.trim();
        if key.is_empty() || !removed.insert(key.to_string()) {
            return Ok(());
        }
        self.close_workspace(ctx, selector)?;
        self.remove_worktree(ctx, selector)
    }

    /// Closes every terminal of the task workspace, including agent tabs whose stored handle is stale.
    fn close_workspace(&self, ctx: &Ctx, selector: &str) -> Result<()> {
        self.run_gone(ctx, &["terminal", "close", "--worktree", selector, "--all", "--json"])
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
