//! Launching an agent. `LaunchSpec` is the parameter object, built with `LaunchBuilder` (pattern: Builder);
//! `Launcher` runs the steps for a plain launch or a feature (task worktree) launch.

use crate::backend::Backend;
use crate::groups::Groups;
use crate::projects::Projects;
use crate::terminal::{terminal_handle_bytes, Terminals};
use crate::worktrees::{locate, same_git_repo, Worktree, Worktrees};
use crate::Client;
use anyhow::{anyhow, Result};
use kiki_util::Ctx;

/// The task worktree opened for one repository: the folder the agent edits, and the Orca id to delete later.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskWorktree {
    pub folder: String,
    pub orca_id: String,
}

/// The task worktree a feature launch runs in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FeatureSpec {
    /// The name of the Orca sidebar folder that holds the project.
    pub folder: String,
    /// The task id.
    pub task_id: String,
    /// The repo kind; the worktree is named `{task_id}-{repo}`.
    pub repo: String,
    /// The git branch of the worktree.
    pub branch: String,
}

/// Everything one agent launch needs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchSpec {
    /// The agent CLI to start (`cursor`, `claude`, ...).
    pub runtime: String,
    /// The repository folder.
    pub root: String,
    /// The first prompt; may be empty.
    pub prompt: String,
    /// The Orca project that holds the repository.
    pub project: String,
    /// The terminal tab title.
    pub tab: String,
    /// The model to ask for; empty keeps the agent's default.
    pub model: String,
    /// Set to run in a task worktree created from `root`.
    pub feature: Option<FeatureSpec>,
}

impl LaunchSpec {
    /// Starts a builder with the four required parts.
    pub fn builder(
        runtime: impl Into<String>,
        root: impl Into<String>,
        project: impl Into<String>,
        tab: impl Into<String>,
    ) -> LaunchBuilder {
        LaunchBuilder {
            spec: LaunchSpec {
                runtime: runtime.into(),
                root: root.into(),
                project: project.into(),
                tab: tab.into(),
                ..Default::default()
            },
        }
    }
}

/// Builds a [`LaunchSpec`].
#[derive(Clone, Debug)]
pub struct LaunchBuilder {
    spec: LaunchSpec,
}

impl LaunchBuilder {
    /// The first prompt.
    pub fn prompt(mut self, prompt: impl Into<String>) -> Self {
        self.spec.prompt = prompt.into();
        self
    }

    /// The model to ask for.
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.spec.model = model.into();
        self
    }

    /// Runs the agent in a task worktree: the project joins the folder `feature.folder`, and the worktree is
    /// created from `root`.
    pub fn feature(mut self, feature: FeatureSpec) -> Self {
        self.spec.feature = Some(feature);
        self
    }

    /// The finished spec.
    pub fn build(self) -> LaunchSpec {
        self.spec
    }
}

/// LaunchArgs is `orca agent launch` for a terminal agent in the worktree at `root`.
pub fn launch_args(runtime: &str, root: &str, prompt: &str, model: &str) -> Vec<String> {
    launch_args_in(runtime, &format!("path:{root}"), prompt, model)
}

/// `orca agent launch` for a terminal agent in the worktree `selector` picks. A task launch uses the Orca id
/// of the task worktree, because the main worktree can have the same path.
pub fn launch_args_in(runtime: &str, selector: &str, prompt: &str, model: &str) -> Vec<String> {
    let mut args: Vec<String> = vec!["agent".into(), "launch".into(), "--agent".into(), runtime.into()];
    if !model.trim().is_empty() {
        args.push("--model".into());
        args.push(model.into());
    }
    args.extend([
        "--worktree".to_string(),
        selector.to_string(),
        "--surface".into(),
        "terminal".into(),
        "--focus".into(),
        "--prompt".into(),
        prompt.into(),
        "--json".into(),
    ]);
    args
}

/// Runs a launch step by step through the client's collaborators.
pub(crate) struct Launcher<'a> {
    client: &'a Client,
    backend: Backend,
}

impl<'a> Launcher<'a> {
    pub(crate) fn new(client: &'a Client) -> Launcher<'a> {
        Launcher {
            client,
            backend: Backend::new(client),
        }
    }

    /// Opens the repo folder in the named Orca project, starts the agent, and titles the tab. A feature launch
    /// first puts the project in the group folder and creates the task worktree from that repo.
    pub(crate) fn launch(&self, ctx: &Ctx, spec: &LaunchSpec) -> Result<String> {
        self.backend.cli.ensure_running(ctx)?;
        let worktree = match &spec.feature {
            None => {
                Projects::new(self.backend.clone()).ensure(ctx, &spec.root, &spec.project)?;
                Worktree {
                    path: spec.root.clone(),
                    id: String::new(),
                    selector: format!("path:{}", spec.root),
                }
            }
            Some(feature) => self.checkout(ctx, &spec.root, &spec.project, feature)?.0,
        };
        self.client.note_worktree(&worktree.path)?;
        self.start_agent(ctx, spec, &worktree)
    }

    /// Opens one repository and returns its folder inside the task worktree, with the Orca id of that worktree.
    pub(crate) fn ensure_task_worktree(
        &self,
        ctx: &Ctx,
        root: &str,
        project: &str,
        feature: &FeatureSpec,
    ) -> Result<TaskWorktree> {
        self.backend.cli.ensure_running(ctx)?;
        let (checkout, folder) = self.checkout(ctx, root, project, feature)?;
        if checkout.id.trim().is_empty() {
            return Err(anyhow!("Orca did not return a worktree id"));
        }
        Ok(TaskWorktree {
            folder,
            orca_id: checkout.id,
        })
    }

    /// One task worktree: the repository folder is opened as its own project, placed in the sidebar folder, its
    /// main worktree is named `main`, and the worktree of the repo is created from it on the feature's branch.
    /// `folder` can be the checkout or a folder inside it, so repos that share one checkout each get their own
    /// project, worktree, and branch. The result is the worktree and the repo's folder inside it.
    fn checkout(&self, ctx: &Ctx, folder: &str, project: &str, feature: &FeatureSpec) -> Result<(Worktree, String)> {
        let place = locate(folder);
        let root = place.root.as_str();
        Projects::new(self.backend.clone()).ensure(ctx, folder, project)?;
        Groups::new(self.backend.clone()).ensure(ctx, &feature.folder, project)?;
        let worktrees = Worktrees::new(self.backend.clone());
        worktrees.name_main(ctx, folder)?;
        let checkout = worktrees.ensure(ctx, folder, project, &feature.task_id, &feature.repo, &feature.branch)?;
        same_git_repo(root, &checkout.path)?;
        let inside = place.inside(&checkout.path);
        Ok((checkout, inside))
    }

    /// Launches the agent in `worktree`, titles its terminal, and makes sure the prompt is submitted.
    fn start_agent(&self, ctx: &Ctx, spec: &LaunchSpec, worktree: &Worktree) -> Result<String> {
        let cli = &self.backend.cli;
        let out = cli.run(
            ctx,
            &launch_args_in(&spec.runtime, &worktree.selector, &spec.prompt, &spec.model),
        )?;
        let handle = terminal_handle_bytes(&out);
        if handle.is_empty() {
            return Err(anyhow!("Orca did not return a terminal for the agent"));
        }
        cli.run(
            ctx,
            &[
                "terminal",
                "rename",
                "--terminal",
                handle.as_str(),
                "--title",
                &spec.tab,
                "--json",
            ],
        )?;
        if !spec.prompt.trim().is_empty() {
            Terminals::new(cli.clone()).submit_pasted_prompt(ctx, &handle)?;
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_sets_optional_parts() {
        let plain = LaunchSpec::builder("cursor", "/r", "p", "tab").build();
        assert_eq!(plain.feature, None);
        assert_eq!((plain.prompt.as_str(), plain.model.as_str()), ("", ""));
        let full = LaunchSpec::builder("cursor", "/r", "p", "tab")
            .prompt("do it")
            .model("m")
            .feature(FeatureSpec {
                folder: "kiki-ws".into(),
                task_id: "12".into(),
                repo: "backend".into(),
                branch: "feat/x".into(),
            })
            .build();
        assert_eq!(full.prompt, "do it");
        assert_eq!(full.model, "m");
        assert_eq!(
            full.feature,
            Some(FeatureSpec {
                folder: "kiki-ws".into(),
                task_id: "12".into(),
                repo: "backend".into(),
                branch: "feat/x".into()
            })
        );
    }

    #[test]
    fn launch_args_include_model_only_when_set() {
        let args = launch_args("cursor", "/r", "hi", " ");
        assert!(!args.contains(&"--model".to_string()));
        assert_eq!(args[..4], ["agent", "launch", "--agent", "cursor"]);
        let args = launch_args("cursor", "/r", "hi", "m1");
        assert_eq!(args[4..6], ["--model", "m1"]);
        assert!(args.windows(2).any(|w| w == ["--worktree", "path:/r"]));
        assert_eq!(args.last().unwrap(), "--json");
    }

    fn script_client(dir: &std::path::Path, log: &std::path::Path, launch_reply: &str) -> Client {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("orca");
        let body = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> "{log}"
case "$1 $2" in
  "status --json") echo '{{"ok":true,"result":{{"app":{{"running":true}}}}}}' ;;
  "project list") echo '{{"ok":true,"result":{{"projects":[]}}}}' ;;
  "project setups") echo '{{"ok":true,"result":{{"setups":[]}}}}' ;;
  "repo add") echo '{{"ok":true,"result":{{"repo":{{"id":"r1","displayName":"ws-backend"}}}}}}' ;;
  "agent launch") echo '{launch_reply}' ;;
  "terminal rename") echo '{{"ok":true}}' ;;
  *) echo unexpected >&2; exit 1 ;;
esac
"#,
            log = log.display()
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        Client {
            bin: script.to_string_lossy().into_owned(),
            ..Default::default()
        }
    }

    const WITH_HANDLE: &str = r#"{"ok":true,"result":{"outcome":{"handle":"term_a"}}}"#;

    #[test]
    fn plain_launch_runs_the_steps_in_order_and_reports_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let mut client = script_client(dir.path(), &log, WITH_HANDLE);
        let folders = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = folders.clone();
        client.on_worktree = Some(std::sync::Arc::new(move |path: &str| {
            seen.lock().unwrap().push(path.to_string());
            Ok(())
        }));
        let spec = LaunchSpec::builder("cursor", "/tmp/repo", "ws-backend", "agent-1").build();
        let out = client.launch(&Ctx::background(), &spec).unwrap();
        assert!(out.contains("term_a"), "out = {out}");
        assert_eq!(*folders.lock().unwrap(), vec!["/tmp/repo".to_string()]);
        let log = std::fs::read_to_string(&log).unwrap();
        let calls: Vec<&str> = log.lines().collect();
        let verbs: Vec<String> = calls
            .iter()
            .map(|l| l.split(' ').take(2).collect::<Vec<_>>().join(" "))
            .collect();
        assert_eq!(
            verbs,
            [
                "status --json",
                "project list",
                "project setups",
                "repo add",
                "agent launch",
                "terminal rename"
            ],
            "calls = {calls:?}"
        );
        assert!(
            calls[5].contains("--terminal term_a --title agent-1"),
            "rename = {}",
            calls[5]
        );
    }

    #[test]
    fn task_launch_runs_in_the_task_worktree_not_the_main_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let created = dir.path().join("created");
        let root = dir.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        let root_path = root.to_string_lossy().into_owned();
        // The main entry and the task entry share one path, as a folder project lists them.
        let main = format!(
            r#"{{"id":"r1::{root_path}","path":"{root_path}","displayName":"kiki-backend","isMainWorktree":true}}"#
        );
        let task = format!(
            r#"{{"id":"r1::{root_path}::workspace:w1","path":"{root_path}","displayName":"01ARZ3NDEKTSV4RRFFQ69G5FAV","isMainWorktree":false}}"#
        );
        let script = dir.path().join("orca");
        let body = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> "{log}"
case "$1 $2" in
  "status --json") echo '{{"ok":true,"result":{{"app":{{"running":true}}}}}}' ;;
  "project list") echo '{{"ok":true,"result":{{"projects":[]}}}}' ;;
  "project setups") echo '{{"ok":true,"result":{{"setups":[]}}}}' ;;
  "repo add") echo '{{"ok":true,"result":{{"repo":{{"id":"r1","displayName":"kiki-backend"}}}}}}' ;;
  "project group") echo '{{"ok":true}}' ;;
  "worktree list")
    if [ -f "{created}" ]; then echo '{{"ok":true,"result":{{"worktrees":[{main},{task}]}}}}';
    else echo '{{"ok":true,"result":{{"worktrees":[{main}]}}}}'; fi ;;
  "worktree create") touch "{created}"; echo '{{"ok":true,"result":{{}}}}' ;;
  "worktree set") echo '{{"ok":true}}' ;;
  "agent launch") echo '{WITH_HANDLE}' ;;
  "terminal rename") echo '{{"ok":true}}' ;;
  *) echo unexpected >&2; exit 1 ;;
esac
"#,
            log = log.display(),
            created = created.display(),
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let client = Client {
            bin: script.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let task_id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
        let spec = LaunchSpec::builder("cursor", &root_path, "kiki-backend", "agent-1")
            .feature(FeatureSpec {
                folder: "kiki-ws".into(),
                task_id: task_id.into(),
                repo: "backend".into(),
                branch: "feat/x".into(),
            })
            .build();
        client.launch(&Ctx::background(), &spec).unwrap();
        let log = std::fs::read_to_string(&log).unwrap();
        let calls: Vec<&str> = log.lines().collect();
        let has = |want: &str| calls.iter().any(|call| call.contains(want));
        assert!(
            has("project group --name kiki-ws --project kiki-backend"),
            "calls = {calls:?}"
        );
        assert!(
            has(&format!(
                "worktree set --worktree id:r1::{root_path} --display-name main"
            )),
            "main was not named: {calls:?}"
        );
        assert!(
            has(&format!(
                "worktree set --worktree id:r1::{root_path}::workspace:w1 --display-name {task_id}-backend"
            )),
            "task worktree was not named: {calls:?}"
        );
        let launch = calls.iter().find(|call| call.starts_with("agent launch")).unwrap();
        assert!(
            launch.contains(&format!("--worktree id:r1::{root_path}::workspace:w1 ")),
            "the agent did not start in the task worktree: {launch}"
        );
        assert!(!launch.contains("--worktree path:"), "launch = {launch}");
    }

    #[test]
    fn a_repository_that_only_needs_a_worktree_never_starts_an_agent() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let created = dir.path().join("created");
        let root = dir.path().join("repo");
        std::fs::create_dir(&root).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        let root_path = root.to_string_lossy().into_owned();
        let main = format!(
            r#"{{"id":"r1::{root_path}","path":"{root_path}","displayName":"kiki-backend","isMainWorktree":true}}"#
        );
        let task = format!(
            r#"{{"id":"r1::{root_path}::workspace:w1","path":"{root_path}","displayName":"t1","isMainWorktree":false}}"#
        );
        let script = dir.path().join("orca");
        let body = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> "{log}"
case "$1 $2" in
  "status --json") echo '{{"ok":true,"result":{{"app":{{"running":true}}}}}}' ;;
  "project list") echo '{{"ok":true,"result":{{"projects":[]}}}}' ;;
  "project setups") echo '{{"ok":true,"result":{{"setups":[]}}}}' ;;
  "repo add") echo '{{"ok":true,"result":{{"repo":{{"id":"r1","displayName":"kiki-backend"}}}}}}' ;;
  "project group") echo '{{"ok":true}}' ;;
  "worktree list")
    if [ -f "{created}" ]; then echo '{{"ok":true,"result":{{"worktrees":[{main},{task}]}}}}';
    else echo '{{"ok":true,"result":{{"worktrees":[{main}]}}}}'; fi ;;
  "worktree create") touch "{created}"; echo '{{"ok":true,"result":{{}}}}' ;;
  "worktree set") echo '{{"ok":true}}' ;;
  *) echo unexpected >&2; exit 1 ;;
esac
"#,
            log = log.display(),
            created = created.display(),
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let client = Client {
            bin: script.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let feature = FeatureSpec {
            folder: "kiki-ws".into(),
            task_id: "t1".into(),
            repo: "backend".into(),
            branch: "feat/x".into(),
        };
        let opened = client
            .ensure_task_worktree(&Ctx::background(), &root_path, "kiki-backend", &feature)
            .unwrap();
        assert_eq!(opened.folder, root_path);
        assert_eq!(opened.orca_id, format!("r1::{root_path}::workspace:w1"));
        let log = std::fs::read_to_string(&log).unwrap();
        assert!(log.contains("worktree create"), "no worktree was made:\n{log}");
        assert!(
            !log.contains("agent launch") && !log.contains("--agent") && !log.contains("--prompt"),
            "an agent was started for a worktree only:\n{log}"
        );
    }

    #[test]
    fn a_repo_inside_a_larger_checkout_gets_its_own_worktree_and_folder() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let created = dir.path().join("created");
        let root = dir.path().join("mono");
        std::fs::create_dir_all(root.join("website")).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success());
        let root_path = root.to_string_lossy().into_owned();
        let main =
            format!(r#"{{"id":"r1::{root_path}","path":"{root_path}","displayName":"main","isMainWorktree":true}}"#);
        let task = format!(
            r#"{{"id":"r1::{root_path}::workspace:w1","path":"{root_path}","displayName":"t1-website","isMainWorktree":false}}"#
        );
        let script = dir.path().join("orca");
        let body = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> "{log}"
case "$1 $2" in
  "status --json") echo '{{"ok":true,"result":{{"app":{{"running":true}}}}}}' ;;
  "project list") echo '{{"ok":true,"result":{{"projects":[]}}}}' ;;
  "project setups") echo '{{"ok":true,"result":{{"setups":[]}}}}' ;;
  "repo add") echo '{{"ok":true,"result":{{"repo":{{"id":"r1","displayName":"kiki-backend"}}}}}}' ;;
  "project group") echo '{{"ok":true}}' ;;
  "worktree list")
    if [ -f "{created}" ]; then echo '{{"ok":true,"result":{{"worktrees":[{main},{task}]}}}}';
    else echo '{{"ok":true,"result":{{"worktrees":[{main}]}}}}'; fi ;;
  "worktree create") touch "{created}"; echo '{{"ok":true,"result":{{}}}}' ;;
  "worktree set") echo '{{"ok":true}}' ;;
  *) echo unexpected >&2; exit 1 ;;
esac
"#,
            log = log.display(),
            created = created.display(),
        );
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let client = Client {
            bin: script.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let feature = FeatureSpec {
            folder: "kiki-ws".into(),
            task_id: "t1".into(),
            repo: "website".into(),
            branch: "feat/x-website".into(),
        };
        let opened = client
            .ensure_task_worktree(
                &Ctx::background(),
                root.join("website").to_str().unwrap(),
                "kiki-backend",
                &feature,
            )
            .unwrap();
        assert_eq!(opened.folder, format!("{root_path}/website"));
        assert_eq!(opened.orca_id, format!("r1::{root_path}::workspace:w1"));
        let log = std::fs::read_to_string(&log).unwrap();
        assert!(
            log.contains("worktree create --project kiki-backend --name t1-website --branch feat/x-website"),
            "the worktree was not named for the repo:\n{log}"
        );
        assert!(
            log.contains(&format!("repo add --path {root_path}/website")),
            "the project is the repository folder:\n{log}"
        );
    }

    #[test]
    fn a_worktree_that_cannot_be_recorded_stops_the_launch_before_the_agent_starts() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let mut client = script_client(dir.path(), &log, WITH_HANDLE);
        client.on_worktree = Some(std::sync::Arc::new(|_: &str| Err(anyhow!("guardrail store is locked"))));
        let spec = LaunchSpec::builder("cursor", "/tmp/repo", "ws-backend", "agent-1").build();
        let err = client.launch(&Ctx::background(), &spec).unwrap_err().to_string();
        assert_eq!(err, "guardrail store is locked");
        let log = std::fs::read_to_string(&log).unwrap();
        assert!(!log.contains("agent launch"), "the agent started anyway:\n{log}");
    }

    #[test]
    fn launch_fails_without_a_terminal_handle() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let client = script_client(dir.path(), &log, r#"{"ok":true,"result":{}}"#);
        let spec = LaunchSpec::builder("cursor", "/tmp/repo", "ws-backend", "t").build();
        let err = client.launch(&Ctx::background(), &spec).unwrap_err().to_string();
        assert_eq!(err, "Orca did not return a terminal for the agent");
    }
}
