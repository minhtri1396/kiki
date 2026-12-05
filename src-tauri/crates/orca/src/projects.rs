//! Orca projects: finding, adding and renaming the project that holds one repository folder.

use crate::backend::Backend;
use crate::names::project_name;
use crate::paths::same_path;
use crate::wire::{nd, parse_result};
use anyhow::{anyhow, Result};
use kiki_util::Ctx;
use serde::Deserialize;
use serde_json::json;

/// The Orca project that holds repository `kind`: `kiki-{workspace}-{kind}`. Each repository has its own
/// project, even when several folders sit in one git checkout. Groups and tasks add their worktrees to it.
pub fn repo_project_name(workspace: &str, kind: &str) -> Result<String> {
    project_name(workspace, kind)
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

    /// Makes sure a project named `name` exists for `root`. A project that already has this name is reused:
    /// groups and tasks add their own worktrees to it, so the folder it was first opened with can differ.
    /// Otherwise the project that already holds the folder is renamed, or the folder is added.
    pub(crate) fn ensure(&self, ctx: &Ctx, root: &str, name: &str) -> Result<()> {
        let projects = self.list(ctx)?;
        let setups = self.setups(ctx)?;
        if projects.iter().any(|project| project.display_name == name) {
            return Ok(());
        }
        let owned = setups.iter().find(|setup| same_path(&setup.path, root));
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
    fn each_repo_keeps_its_own_project() {
        assert_eq!(super::repo_project_name("ws", "document").unwrap(), "kiki-ws-document");
        assert_eq!(super::repo_project_name("ws", "backend").unwrap(), "kiki-ws-backend");
        assert_eq!(super::repo_project_name("ws", "website").unwrap(), "kiki-ws-website");
        assert_eq!(super::repo_project_name("ws", "mobile").unwrap(), "kiki-ws-mobile");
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
    fn a_named_project_on_another_folder_is_reused() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("args");
        let client = script_client(
            dir.path(),
            &log,
            r#"[{"id":"p1","displayName":"kiki-ws-backend"}]"#,
            r#"[{"id":"s1","projectId":"p1","displayName":"kiki-ws-backend","path":"/tmp/elsewhere"}]"#,
        );
        ensure(&client, "/tmp/backend", "kiki-ws-backend").unwrap();
        let log = std::fs::read_to_string(&log).unwrap();
        assert!(
            !log.contains("repo add") && !log.contains("setup-update"),
            "a project that already exists was added again:\n{log}"
        );
    }
}
