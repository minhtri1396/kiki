//! Orca worktrees: finding or creating the worktree of a task, and checking it belongs to the repository.
//!
//! A project has one main worktree, named `main` here, and one worktree for each repo of a task, named
//! `{task_id}-{repo}`. Repos whose folders sit in one git checkout share one Orca project, so the repo in the
//! name is what tells their worktrees apart.
//! Orca can list several entries with the same path (a folder project is not a git repository), so an entry
//! is picked by its Orca id, never by its path.

use crate::backend::Backend;
use crate::names::{names_task, names_task_worktree, task_worktree_name, MAIN_WORKTREE_NAME};
use crate::paths::{abs_path, same_path};
use crate::wire::{json_ok, nd, orca_gone, parse, Envelope};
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
            id: self.id.clone(),
            selector: self.selector(),
        }
    }
}

/// One worktree: its folder, the Orca id that addresses it alone, and the selector built from that id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Worktree {
    pub(crate) path: String,
    pub(crate) id: String,
    pub(crate) selector: String,
}

/// The repository folder, then its git checkout when that checkout is a different directory.
/// Orca keeps a task workspace on the repository folder, which can sit inside a larger checkout.
pub(crate) fn search_roots(folder: &str) -> Vec<String> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Vec::new();
    }
    let mut roots = vec![folder.to_string()];
    let checkout = locate(folder).root;
    if !checkout.trim().is_empty() && !crate::paths::same_path(folder, &checkout) {
        roots.push(checkout);
    }
    roots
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

/// Every worktree whose name belongs to task `task_id`. The main worktree is never one of them.
/// One task can own several, including duplicates opened for the same repository.
pub(crate) fn owned_task_worktrees(out: &[u8], task_id: &str) -> Vec<Worktree> {
    worktree_rows(out)
        .into_iter()
        .filter(|row| !row.is_main && !row.path.is_empty() && names_task(&row.display_name, task_id))
        .map(|row| row.worktree())
        .collect()
}

/// Every worktree of repo `repo` of task `task_id`.
pub(crate) fn task_worktrees_for(out: &[u8], task_id: &str, repo: &str) -> Vec<Worktree> {
    worktree_rows(out)
        .into_iter()
        .filter(|row| !row.is_main && !row.path.is_empty() && names_task_worktree(&row.display_name, task_id, repo))
        .map(|row| row.worktree())
        .collect()
}

fn task_row(out: &[u8], task_id: &str, repo: &str) -> Option<WorktreeRow> {
    worktree_rows(out)
        .into_iter()
        .find(|row| !row.is_main && !row.path.is_empty() && names_task_worktree(&row.display_name, task_id, repo))
}

/// Where a repository folder sits in its git checkout: the folder of the checkout, and the path from there to the
/// repository folder (empty when the repository is the whole checkout, `backend` when it is a folder inside).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoPlace {
    pub root: String,
    pub prefix: String,
}

impl RepoPlace {
    /// The repository folder inside a worktree of the checkout.
    pub fn inside(&self, worktree: &str) -> String {
        if self.prefix.is_empty() {
            path::clean(worktree)
        } else {
            path::join(&[worktree, &self.prefix])
        }
    }
}

/// The git checkout that holds `folder`. A folder inside a larger checkout has that checkout as root, so repos
/// that share one checkout get the same root. A folder that git does not know is its own root.
pub fn locate(folder: &str) -> RepoPlace {
    let folder = folder.trim();
    let git = |arg: &str| {
        let out = Command::new("git")
            .args(["-C", folder, "rev-parse", arg])
            .output()
            .ok()
            .filter(|out| out.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    let prefix = git("--show-prefix").unwrap_or_default();
    let prefix = prefix.trim_end_matches('/').to_string();
    if prefix.is_empty() {
        return RepoPlace {
            root: folder.to_string(),
            prefix,
        };
    }
    match git("--show-toplevel") {
        Some(top) if !top.is_empty() => RepoPlace { root: top, prefix },
        _ => RepoPlace {
            root: folder.to_string(),
            prefix: String::new(),
        },
    }
}

pub(crate) struct Worktrees {
    backend: Backend,
}

impl Worktrees {
    pub(crate) fn new(backend: Backend) -> Worktrees {
        Worktrees { backend }
    }

    /// The worktrees of the repo at `root`. A path Orca does not have as a repo has none: the project is the
    /// repository folder, which can sit inside a larger git checkout.
    fn list(&self, ctx: &Ctx, root: &str) -> Result<Vec<u8>> {
        let out = self.backend.cli.command_output(
            ctx,
            &["worktree", "list", "--repo", format!("path:{root}").as_str(), "--json"],
        )?;
        if json_ok(&out) {
            return Ok(out);
        }
        if orca_gone(&out) {
            return Ok(br#"{"ok":true,"result":{"worktrees":[]}}"#.to_vec());
        }
        Err(anyhow!("orca worktree failed\n{}", crate::cli::trim(&out)))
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

    /// Names the main worktree of the repository folder `main`, so it is not mistaken for a task's. The git
    /// checkout that holds the folder is checked too, and a path that is not an Orca repo is skipped.
    pub(crate) fn name_main(&self, ctx: &Ctx, folder: &str) -> Result<()> {
        for root in search_roots(folder) {
            let listed = self.list(ctx, &root)?;
            for row in worktree_rows(&listed) {
                if row.is_main && row.display_name.trim() != MAIN_WORKTREE_NAME {
                    self.set_name(ctx, &row.selector(), MAIN_WORKTREE_NAME)?;
                }
            }
        }
        Ok(())
    }

    /// The worktree of repo `repo` of task `task_id` for the repository folder `folder`, created on `branch` when
    /// missing and named `{task_id}-{repo}`. A worktree with an older name is found and renamed. The result carries
    /// the Orca id, which is what a later delete uses.
    pub(crate) fn ensure(
        &self,
        ctx: &Ctx,
        folder: &str,
        project: &str,
        task_id: &str,
        repo: &str,
        branch: &str,
    ) -> Result<Worktree> {
        let cli = &self.backend.cli;
        let task_id = task_id.trim();
        if task_id.is_empty() || repo.trim().is_empty() {
            return Err(anyhow!("worktree name is required"));
        }
        let label = task_worktree_name(task_id, repo);
        let roots = search_roots(folder);
        if let Some(row) = self.find_task(ctx, &roots, task_id, repo)? {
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
                &label,
                "--branch",
                branch,
                "--no-parent",
                "--json",
            ],
        )?;
        // The listing has the Orca id that tells this worktree from the main one; the create reply may not.
        let row = self.find_task(ctx, &roots, task_id, repo)?.or_else(|| {
            worktree_rows(&created)
                .into_iter()
                .find(|row| !row.is_main && !row.id.trim().is_empty() && !row.path.is_empty())
        });
        let row = row.ok_or_else(|| anyhow!("Orca created worktree {label} but did not return its id"))?;
        self.set_name(ctx, &row.selector(), &label)?;
        Ok(row.worktree())
    }

    /// The task workspace with an Orca id, searched on each root. A row without an id is skipped: a path would
    /// also match the main worktree.
    fn find_task(&self, ctx: &Ctx, roots: &[String], task_id: &str, repo: &str) -> Result<Option<WorktreeRow>> {
        for root in roots {
            let listed = self.list(ctx, root)?;
            if let Some(row) = task_row(&listed, task_id, repo) {
                if !row.id.trim().is_empty() {
                    return Ok(Some(row));
                }
            }
        }
        Ok(None)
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

    fn task_worktree(out: &[u8], task_id: &str, repo: &str) -> Option<Worktree> {
        task_worktrees_for(out, task_id, repo).into_iter().next()
    }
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
        let list = br#"{"ok":true,"result":{"worktrees":[{"id":"r::/w/a","path":"/w/a","branch":"refs/heads/feat/a","displayName":" 12-backend "},{"path":"","displayName":"13-backend"}]}}"#;
        assert_eq!(task_worktree(list, "12", "backend").unwrap().path, "/w/a");
        assert_eq!(task_worktree(list, "12", "backend").unwrap().selector, "id:r::/w/a");
        assert!(
            task_worktree(list, "12", "website").is_none(),
            "the worktree of another repo was accepted"
        );
        assert!(
            task_worktree(list, "13", "backend").is_none(),
            "a row without a folder was accepted"
        );
        assert!(task_worktree(list, " ", "backend").is_none());
        let one = br#"{"ok":true,"result":{"path":"/w/b","branch":"feat/b"}}"#;
        assert_eq!(worktree_rows(one)[0].path, "/w/b");
        assert!(worktree_rows(b"junk").is_empty());
    }

    #[test]
    fn repos_of_one_checkout_have_their_own_worktrees() {
        // Both repos sit in one git checkout, so Orca lists both worktrees under one project.
        let list = br#"{"ok":true,"result":{"worktrees":[
            {"id":"r::/m","path":"/m","displayName":"main","isMainWorktree":true},
            {"id":"r::/w/b","path":"/w/b","displayName":"12-backend"},
            {"id":"r::/w/s","path":"/w/s","displayName":"12-website"}]}}"#;
        assert_eq!(task_worktree(list, "12", "backend").unwrap().path, "/w/b");
        assert_eq!(task_worktree(list, "12", "website").unwrap().path, "/w/s");
        assert!(task_worktree(list, "12", "mobile").is_none());
    }

    #[test]
    fn task_worktree_is_never_the_main_one() {
        // A folder project lists the main entry and the task entry with the same path.
        let list = br#"{"ok":true,"result":{"worktrees":[
            {"id":"r::/d","path":"/d","displayName":"main","isMainWorktree":true},
            {"id":"r::/d::workspace:w1","path":"/d","displayName":"12-backend","isMainWorktree":false}]}}"#;
        let found = task_worktrees_for(list, "12", "backend");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].selector, "id:r::/d::workspace:w1");
        assert_eq!(found[0].path, "/d");
        // A worktree from before the `{task}-{repo}` name is still found, so it can be renamed.
        let older = br#"{"ok":true,"result":{"worktrees":[
            {"id":"r::/d","path":"/d","displayName":"12","isMainWorktree":true},
            {"id":"r::/d::workspace:w1","path":"/d","displayName":"Group: 4 - Task: 12","isMainWorktree":false}]}}"#;
        assert_eq!(
            task_worktrees_for(older, "12", "backend")[0].selector,
            "id:r::/d::workspace:w1"
        );
        let no_id = br#"{"ok":true,"result":{"worktrees":[{"path":"/w","displayName":"12-backend"}]}}"#;
        assert_eq!(task_worktrees_for(no_id, "12", "backend")[0].selector, "path:/w");
    }

    #[test]
    fn locate_finds_the_checkout_of_a_folder() {
        let git = |dir: &Path, args: &[&str]| {
            assert!(Cmd::new("git").args(args).current_dir(dir).status().unwrap().success());
        };
        let mono = tempfile::tempdir().unwrap();
        git(mono.path(), &["init", "-q"]);
        let sub = mono.path().join("apps").join("backend");
        std::fs::create_dir_all(&sub).unwrap();
        let whole = locate(mono.path().to_str().unwrap());
        assert_eq!(whole.prefix, "");
        assert_eq!(whole.root, mono.path().to_str().unwrap());
        assert_eq!(whole.inside("/w/x"), "/w/x");
        let inner = locate(sub.to_str().unwrap());
        assert_eq!(inner.prefix, "apps/backend");
        assert!(
            same_path(&inner.root, mono.path().to_str().unwrap()),
            "root = {}",
            inner.root
        );
        assert_eq!(inner.inside("/w/x"), "/w/x/apps/backend");
        let plain = tempfile::tempdir().unwrap();
        let alone = locate(plain.path().to_str().unwrap());
        assert_eq!(alone.prefix, "");
        assert_eq!(alone.root, plain.path().to_str().unwrap());
    }
}
