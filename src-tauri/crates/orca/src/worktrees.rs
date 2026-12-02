//! Orca worktrees: finding or creating the worktree of a task, and checking it belongs to the repository.
//!
//! A project has one main worktree, named `main` here, and one worktree per task, named
//! `Group: {group_id} - Task: {task_id}`.
//! Orca can list several entries with the same path (a folder project is not a git repository), so an entry
//! is picked by its Orca id, never by its path.

use crate::backend::Backend;
use crate::names::{names_task_worktree, task_worktree_name, MAIN_WORKTREE_NAME};
use crate::paths::{abs_path, same_path};
use crate::wire::{nd, parse, Envelope};
use anyhow::{anyhow, Result};
use kiki_util::{path, Ctx};
use serde::Deserialize;
use std::process::Command;

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
struct WorktreeRow {
    #[serde(deserialize_with = "nd")]
    id: String,
    #[serde(deserialize_with = "nd")]
    path: String,
    #[serde(deserialize_with = "nd")]
    branch: String,
    #[serde(rename = "displayName", deserialize_with = "nd")]
    display_name: String,
    #[serde(rename = "isMainWorktree", deserialize_with = "nd")]
    is_main: bool,
}

impl WorktreeRow {
    /// The selector that picks this entry alone. Without an id the path is all there is.
    fn selector(&self) -> String {
        if self.id.trim().is_empty() {
            format!("path:{}", self.path)
        } else {
            format!("id:{}", self.id)
        }
    }

    fn worktree(&self) -> Worktree {
        Worktree {
            path: self.path.clone(),
            selector: self.selector(),
        }
    }
}

/// One worktree: its folder, and the selector Orca takes to address exactly this worktree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Worktree {
    pub(crate) path: String,
    pub(crate) selector: String,
}

/// The `result` of `worktree list` and `worktree create`: a list, a single worktree, or the bare path.
#[derive(Deserialize, Default)]
#[serde(default)]
struct WorktreeResult {
    #[serde(deserialize_with = "nd")]
    path: String,
    #[serde(deserialize_with = "nd")]
    branch: String,
    #[serde(deserialize_with = "nd")]
    worktree: WorktreeRow,
    #[serde(deserialize_with = "nd")]
    worktrees: Vec<WorktreeRow>,
}

fn worktree_rows(out: &[u8]) -> Vec<WorktreeRow> {
    let Ok(env) = parse::<Envelope<WorktreeResult>>(out) else {
        return Vec::new();
    };
    let result = env.result;
    let mut rows = result.worktrees;
    if !result.worktree.path.is_empty() {
        rows.push(result.worktree);
    }
    if !result.path.is_empty() {
        rows.push(WorktreeRow {
            path: result.path,
            branch: result.branch,
            ..Default::default()
        });
    }
    rows
}

/// The worktree of task `task_id`. The main worktree never is.
pub(crate) fn task_worktree(out: &[u8], task_id: &str) -> Option<Worktree> {
    task_row(out, task_id).map(|row| row.worktree())
}

fn task_row(out: &[u8], task_id: &str) -> Option<WorktreeRow> {
    worktree_rows(out)
        .into_iter()
        .find(|row| !row.is_main && !row.path.is_empty() && names_task_worktree(&row.display_name, task_id))
}

fn branch_matches(got: &str, want: &str) -> bool {
    let got = got.strip_prefix("refs/heads/").unwrap_or(got);
    let want = want.strip_prefix("refs/heads/").unwrap_or(want);
    !got.is_empty() && got == want
}

pub(crate) struct Worktrees {
    backend: Backend,
}

impl Worktrees {
    pub(crate) fn new(backend: Backend) -> Worktrees {
        Worktrees { backend }
    }

    fn list(&self, ctx: &Ctx, root: &str) -> Result<Vec<u8>> {
        self.backend.cli.run(
            ctx,
            &["worktree", "list", "--repo", format!("path:{root}").as_str(), "--json"],
        )
    }

    fn set_name(&self, ctx: &Ctx, selector: &str, name: &str) -> Result<()> {
        self.backend.cli.run(
            ctx,
            &[
                "worktree",
                "set",
                "--worktree",
                selector,
                "--display-name",
                name,
                "--json",
            ],
        )?;
        Ok(())
    }

    /// Names the main worktree of the repo at `root` `main`, so it is not mistaken for a task's.
    pub(crate) fn name_main(&self, ctx: &Ctx, root: &str) -> Result<()> {
        let listed = self.list(ctx, root)?;
        for row in worktree_rows(&listed) {
            if row.is_main && row.display_name.trim() != MAIN_WORKTREE_NAME {
                self.set_name(ctx, &row.selector(), MAIN_WORKTREE_NAME)?;
            }
        }
        Ok(())
    }

    /// The worktree of task `task_id` for the repo at `root`, created on `branch` when missing and named
    /// `Group: {group_id} - Task: {task_id}`. The worktree is created under the task id, which is safe in a
    /// folder name, and then given its sidebar name.
    pub(crate) fn ensure(
        &self,
        ctx: &Ctx,
        root: &str,
        project: &str,
        group_id: &str,
        task_id: &str,
        branch: &str,
    ) -> Result<Worktree> {
        let cli = &self.backend.cli;
        let task_id = task_id.trim();
        if task_id.is_empty() {
            return Err(anyhow!("worktree name is required"));
        }
        let label = task_worktree_name(group_id, task_id);
        if let Some(row) = task_row(&self.list(ctx, root)?, task_id) {
            if row.display_name.trim() != label {
                self.set_name(ctx, &row.selector(), &label)?;
            }
            return Ok(row.worktree());
        }
        let created = cli.run(
            ctx,
            &[
                "worktree",
                "create",
                "--project",
                project,
                "--name",
                task_id,
                "--branch",
                branch,
                "--no-parent",
                "--json",
            ],
        )?;
        // The listing has the Orca id that tells this worktree from the main one; the create reply may not.
        let row = task_row(&self.list(ctx, root)?, task_id).or_else(|| {
            let rows = worktree_rows(&created);
            rows.iter()
                .find(|row| !row.is_main && !row.path.is_empty() && branch_matches(&row.branch, branch))
                .or_else(|| rows.iter().find(|row| !row.is_main && !row.path.is_empty()))
                .cloned()
        });
        let row = row.ok_or_else(|| anyhow!("Orca created worktree {label} but did not return its folder"))?;
        self.set_name(ctx, &row.selector(), &label)?;
        Ok(row.worktree())
    }
}

/// Reports that checkout is a worktree of the git repository at root.
pub(crate) fn same_git_repo(root: &str, checkout: &str) -> Result<()> {
    let repo = git_common_dir(root).map_err(|_| anyhow!("repository folder is not a git checkout"))?;
    let work = git_common_dir(checkout).map_err(|_| anyhow!("worktree folder is not a git checkout"))?;
    if !same_path(&repo, &work) {
        return Err(anyhow!("worktree is not a checkout of this repository"));
    }
    Ok(())
}

fn git_common_dir(dir: &str) -> Result<String> {
    let out = Command::new("git")
        .args(["-C", dir, "rev-parse", "--git-common-dir"])
        .output()?;
    if !out.status.success() {
        return Err(anyhow!("git rev-parse failed: {}", crate::cli::exit_text(&out.status)));
    }
    let mut common = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if common.is_empty() {
        return Err(anyhow!("git common dir is empty"));
    }
    if !path::is_abs(&common) {
        common = path::join(&[dir, &common]);
    }
    Ok(path::clean(&abs_path(&common)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command as Cmd;

    #[test]
    fn same_git_repo_cases() {
        let root = tempfile::tempdir().unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let out = Cmd::new("git")
                .args(args)
                .current_dir(dir)
                .env("GIT_AUTHOR_NAME", "kiki")
                .env("GIT_AUTHOR_EMAIL", "kiki@example.com")
                .env("GIT_COMMITTER_NAME", "kiki")
                .env("GIT_COMMITTER_EMAIL", "kiki@example.com")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?}: {}\n{}{}",
                out.status,
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        };
        let root_path = root.path();
        git(root_path, &["init"]);
        git(root_path, &["commit", "--allow-empty", "-m", "init"]);
        let checkout_parent = tempfile::tempdir().unwrap();
        let checkout = checkout_parent.path().join("task");
        git(
            root_path,
            &["worktree", "add", "-b", "feat/sample", checkout.to_str().unwrap()],
        );
        same_git_repo(root_path.to_str().unwrap(), checkout.to_str().unwrap()).unwrap();
        let other = tempfile::tempdir().unwrap();
        git(other.path(), &["init"]);
        assert!(
            same_git_repo(root_path.to_str().unwrap(), other.path().to_str().unwrap()).is_err(),
            "a different repository was accepted"
        );
        let missing = same_git_repo("/definitely/not/a/repo", "/also/not")
            .unwrap_err()
            .to_string();
        assert_eq!(missing, "repository folder is not a git checkout");
    }

    #[test]
    fn worktree_replies() {
        let list = br#"{"ok":true,"result":{"worktrees":[{"id":"r::/w/a","path":"/w/a","branch":"refs/heads/feat/a","displayName":" Group: 4 - Task: 12 "},{"path":"","displayName":"Group: 4 - Task: 13"}]}}"#;
        assert_eq!(task_worktree(list, "12").unwrap().path, "/w/a");
        assert_eq!(task_worktree(list, "12").unwrap().selector, "id:r::/w/a");
        assert!(
            task_worktree(list, "13").is_none(),
            "a row without a folder was accepted"
        );
        assert!(task_worktree(list, " ").is_none());
        let one = br#"{"ok":true,"result":{"path":"/w/b","branch":"feat/b"}}"#;
        assert_eq!(worktree_rows(one)[0].path, "/w/b");
        assert!(branch_matches("refs/heads/feat/b", "feat/b"));
        assert!(worktree_rows(b"junk").is_empty());
    }

    #[test]
    fn task_worktree_is_never_the_main_one() {
        // A folder project lists the main entry and the task entry with the same path.
        let list = br#"{"ok":true,"result":{"worktrees":[
            {"id":"r::/d","path":"/d","displayName":"main","isMainWorktree":true},
            {"id":"r::/d::workspace:w1","path":"/d","displayName":"Group: 4 - Task: 12","isMainWorktree":false}]}}"#;
        let found = task_worktree(list, "12").unwrap();
        assert_eq!(found.selector, "id:r::/d::workspace:w1");
        assert_eq!(found.path, "/d");
        // A launch that stopped before the rename left the bare id; it is still found.
        let bare = br#"{"ok":true,"result":{"worktrees":[
            {"id":"r::/d","path":"/d","displayName":"12","isMainWorktree":true},
            {"id":"r::/d::workspace:w1","path":"/d","displayName":"12","isMainWorktree":false}]}}"#;
        assert_eq!(task_worktree(bare, "12").unwrap().selector, "id:r::/d::workspace:w1");
        let no_id = br#"{"ok":true,"result":{"worktrees":[{"path":"/w","displayName":"Group: 4 - Task: 12"}]}}"#;
        assert_eq!(task_worktree(no_id, "12").unwrap().selector, "path:/w");
    }
}
