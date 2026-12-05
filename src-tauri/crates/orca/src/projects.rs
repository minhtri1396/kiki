//! Orca projects: finding, adding and renaming the project that holds one repository folder.

use crate::backend::Backend;
use crate::names::project_name;
use crate::paths::same_path;
use crate::wire::{nd, parse_result};
use crate::worktrees::locate;
use anyhow::{anyhow, Result};
use kiki_util::Ctx;
use serde::Deserialize;
use serde_json::json;

/// The Orca project that holds repository `kind`. Orca keeps one project for each git checkout, so repos whose
/// folders sit in one checkout share a project. It is named after the first of them in kind order, which does
/// not change when a repo is added or one of them is the only one used. `folders` is every repo as
/// (kind, folder); a repo without a folder is not in a checkout.
pub fn repo_project_name(workspace: &str, kind: &str, folders: &[(String, String)]) -> Result<String> {
    let kind = kind.trim();
    let mine = folders
        .iter()
        .find(|(other, folder)| other.trim() == kind && !folder.trim().is_empty());
    let Some((_, folder)) = mine else {
        return project_name(workspace, kind);
    };
    let root = locate(folder).root;
    let first = folders
        .iter()
        .filter(|(other, folder)| !other.trim().is_empty() && !folder.trim().is_empty())
        .filter(|(_, folder)| same_path(&locate(folder).root, &root))
        .map(|(other, _)| other.trim())
        .min()
        .unwrap_or(kind);
    project_name(workspace, first)
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub(crate) struct OrcaProject {
    #[serde(deserialize_with = "nd")]
    pub(crate) id: String,
    #[serde(rename = "displayName", deserialize_with = "nd")]
    pub(crate) display_name: String,
    #[serde(rename = "sourceRepoIds", deserialize_with = "nd")]
    pub(crate) source_repo_ids: Vec<String>,
}

#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub(crate) struct HostSetup {
    #[serde(deserialize_with = "nd")]
    pub(crate) id: String,
    #[serde(rename = "projectId", deserialize_with = "nd")]
    pub(crate) project_id: String,
    #[serde(rename = "displayName", deserialize_with = "nd")]
    pub(crate) display_name: String,
    #[serde(deserialize_with = "nd")]
    pub(crate) path: String,
}

pub(crate) struct Projects {
    backend: Backend,
}

impl Projects {
    pub(crate) fn new(backend: Backend) -> Projects {
        Projects { backend }
    }

    pub(crate) fn list(&self, ctx: &Ctx) -> Result<Vec<OrcaProject>> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Listed {
            #[serde(deserialize_with = "nd")]
            projects: Vec<OrcaProject>,
        }
        let out = self.backend.cli.run(ctx, &["project", "list", "--json"])?;
        Ok(parse_result::<Listed>(&out, "read Orca projects")?.projects)
    }

    pub(crate) fn setups(&self, ctx: &Ctx) -> Result<Vec<HostSetup>> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Listed {
            #[serde(deserialize_with = "nd")]
            setups: Vec<HostSetup>,
        }
        let out = self.backend.cli.run(ctx, &["project", "setups", "--json"])?;
        Ok(parse_result::<Listed>(&out, "read Orca project setups")?.setups)
    }

    /// Makes sure a project named `name` holds the folder `root`: reuses it, renames the project that already
    /// holds the folder, or adds the folder.
    pub(crate) fn ensure(&self, ctx: &Ctx, root: &str, name: &str) -> Result<()> {
        let projects = self.list(ctx)?;
        let setups = self.setups(ctx)?;
        let named_id = projects
            .iter()
            .find(|p| p.display_name == name)
            .map(|p| p.id.as_str())
            .filter(|id| !id.is_empty());
        let owned = setups.iter().find(|setup| same_path(&setup.path, root));
        if let Some(named_id) = named_id {
            return match owned {
                Some(owned) if owned.project_id == named_id => Ok(()),
                _ => Err(anyhow!("Orca project {name} already exists for a different folder")),
            };
        }
        if let Some(owned) = owned {
            if owned.display_name == name {
                return Ok(());
            }
            return self.rename_setup(ctx, &owned.id, name);
        }
        if self.backend.cli.has_binary() {
            return self.add_via_cli(ctx, root, name);
        }
        self.add_folder_project(ctx, root, name)
    }

    fn add_via_cli(&self, ctx: &Ctx, root: &str, name: &str) -> Result<()> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Repo {
            #[serde(deserialize_with = "nd")]
            id: String,
            #[serde(rename = "displayName", deserialize_with = "nd")]
            display_name: String,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Added {
            #[serde(deserialize_with = "nd")]
            repo: Repo,
        }
        let out = self.backend.cli.run(ctx, &["repo", "add", "--path", root, "--json"])?;
        let repo = parse_result::<Added>(&out, "")
            .map(|added| added.repo)
            .unwrap_or_default();
        if repo.id.is_empty() {
            return Err(anyhow!("Orca registered {root} but did not return a project id"));
        }
        if repo.display_name == name {
            return Ok(());
        }
        self.rename_setup(ctx, &repo.id, name)
    }

    fn rename_setup(&self, ctx: &Ctx, id: &str, name: &str) -> Result<()> {
        self.backend.cli.run(
            ctx,
            &[
                "project",
                "setup-update",
                "--setup",
                id,
                "--display-name",
                name,
                "--json",
            ],
        )?;
        Ok(())
    }

    /// Registers a plain folder as an Orca project with the requested name.
    /// The CLI repo command only imports Git repositories and names them from the Git remote,
    /// so a folder project is created through the local Orca runtime.
    fn add_folder_project(&self, ctx: &Ctx, root: &str, name: &str) -> Result<()> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Repo {
            #[serde(rename = "displayName", deserialize_with = "nd")]
            display_name: String,
        }
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Added {
            #[serde(deserialize_with = "nd")]
            repo: Repo,
        }
        let params = json!({
            "path": root,
            "kind": "folder",
            "displayName": name,
        });
        let raw = self
            .backend
            .runtime(ctx, "repo.add", Some(&params))
            .map_err(|e| anyhow!("create Orca project {name}: {e:#}"))?;
        let added: Added = crate::wire::parse(raw.to_string().as_bytes())
            .map_err(|_| anyhow!("create Orca project {name}: Orca returned an unreadable response"))?;
        if added.repo.display_name != name {
            return Err(anyhow!(
                "create Orca project {name}: Orca named it {}",
                added.repo.display_name
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::Client;
    use kiki_util::Ctx;
    use std::os::unix::fs::PermissionsExt;

    /// An Orca with the given projects and setups. Every command is logged to `log`.
    fn script_client(dir: &std::path::Path, log: &std::path::Path, projects: &str, setups: &str) -> Client {
        let script = dir.join("orca");
        let body = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> "{log}"
case "$1 $2" in
  "status --json") echo '{{"ok":true,"result":{{"app":{{"running":true}}}}}}' ;;
  "project list") echo '{{"ok":true,"result":{{"projects":{projects}}}}}' ;;
  "project setups") echo '{{"ok":true,"result":{{"setups":{setups}}}}}' ;;
  "repo add") echo '{{"ok":true,"result":{{"repo":{{"id":"new","displayName":"new"}}}}}}' ;;
  "project setup-update") echo '{{"ok":true}}' ;;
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

    #[test]
    fn repos_in_one_checkout_share_a_project() {
        let git = |dir: &std::path::Path, args: &[&str]| {
            assert!(std::process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .status()
                .unwrap()
                .success());
        };
        let mono = tempfile::tempdir().unwrap();
        git(mono.path(), &["init", "-q"]);
        for sub in ["website", "backend"] {
            std::fs::create_dir(mono.path().join(sub)).unwrap();
        }
        let alone = tempfile::tempdir().unwrap();
        git(alone.path(), &["init", "-q"]);
        let folders: Vec<(String, String)> = [
            ("website", mono.path().join("website")),
            ("backend", mono.path().join("backend")),
            ("mobile", alone.path().to_path_buf()),
            ("document", std::path::PathBuf::new()),
        ]
        .into_iter()
        .map(|(kind, folder)| (kind.to_string(), folder.to_string_lossy().into_owned()))
        .collect();
        let name = |kind: &str| super::repo_project_name("ws", kind, &folders).unwrap();
        assert_eq!(name("website"), "kiki-ws-backend");
        assert_eq!(name("backend"), "kiki-ws-backend");
        assert_eq!(name("mobile"), "kiki-ws-mobile");
        assert_eq!(
            name("document"),
            "kiki-ws-document",
            "a repo without a folder keeps its own name"
        );
    }

    fn ensure(client: &Client, root: &str, name: &str) -> anyhow::Result<()> {
        super::Projects::new(crate::backend::Backend::new(client)).ensure(&Ctx::background(), root, name)
    }

    #[test]
    fn an_existing_project_is_reused() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let client = script_client(
            dir.path(),
            &log,
            r#"[{"id":"p1","displayName":"kiki-ws-backend"}]"#,
            r#"[{"id":"s1","projectId":"p1","displayName":"kiki-ws-backend","path":"/tmp/backend"}]"#,
        );
        ensure(&client, "/tmp/backend", "kiki-ws-backend").unwrap();
        let log = std::fs::read_to_string(&log).unwrap();
        assert!(
            !log.contains("repo add") && !log.contains("setup-update"),
            "a project that already exists was changed or added again:\n{log}"
        );
    }

    #[test]
    fn a_project_on_the_folder_is_renamed_not_added_again() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let client = script_client(
            dir.path(),
            &log,
            r#"[{"id":"p1","displayName":"old"}]"#,
            r#"[{"id":"s1","projectId":"p1","displayName":"old","path":"/tmp/backend"}]"#,
        );
        ensure(&client, "/tmp/backend", "kiki-ws-backend").unwrap();
        let log = std::fs::read_to_string(&log).unwrap();
        assert!(
            log.contains("project setup-update --setup s1 --display-name kiki-ws-backend") && !log.contains("repo add"),
            "log:\n{log}"
        );
    }

    #[test]
    fn a_named_project_on_another_folder_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let client = script_client(
            dir.path(),
            &log,
            r#"[{"id":"p1","displayName":"kiki-ws-backend"}]"#,
            r#"[{"id":"s1","projectId":"p1","displayName":"kiki-ws-backend","path":"/tmp/elsewhere"}]"#,
        );
        let err = ensure(&client, "/tmp/backend", "kiki-ws-backend")
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "Orca project kiki-ws-backend already exists for a different folder"
        );
        assert!(!std::fs::read_to_string(&log).unwrap().contains("repo add"));
    }
}
