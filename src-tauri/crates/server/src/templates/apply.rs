//! Applying a template: create the missing agents, set each repository folder and index, store the
//! MCP credentials the user supplied, and turn on the template's tools.
//! Overwrite writes the template again onto the agents and repositories already on this computer.

use std::fs;

use anyhow::Result;
use kiki_agentfile as agentfile;
use kiki_console as console;
use kiki_mcp::Atlassian;
use kiki_toolchain as toolchain;
use kiki_tools as tools;
use kiki_util::path::{self, is_abs};
use serde::Deserialize;
use serde_json::json;

use super::{find, presets, repo_title, Template, TemplateRepo};
use crate::api_error::{ApiError, ApiResult, OrStatus};
use crate::http::{read_json, write_json, Request, Response};
use crate::Server;

#[derive(Deserialize, Default)]
#[serde(default)]
struct ApplyBody {
    repos: Vec<RepoInput>,
    username: String,
    #[serde(rename = "apiToken")]
    api_token: String,
    #[serde(rename = "jiraUrl")]
    jira_url: String,
    #[serde(rename = "confluenceUrl")]
    confluence_url: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RepoInput {
    kind: String,
    folder: String,
    #[serde(rename = "gitUrl")]
    git_url: String,
    sparse: String,
}

/// One repository the template will write, after the form has been checked.
struct PlannedRepo {
    kind: String,
    folder: String,
    index: &'static str,
    /// Set when this repository is cloned from Git into `folder`.
    git_url: String,
    sparse: String,
}

impl Server {
    /// Creates the template's agents and writes its repositories, MCP servers, and tools.
    /// A folder with no Git URL must already exist. A Git URL is cloned into that folder, or into
    /// the kind's folder next to the app when the folder is left empty.
    /// A blank token or site keeps the one already saved.
    pub(crate) fn apply_template(&self, id: &str, req: &Request) -> ApiResult<Response> {
        let template = find(id.trim()).ok_or_else(|| crate::api_error::ApiError::not_found("unknown template"))?;
        let body: ApplyBody = read_json(req)?;
        let planned = plan_template_repos(self, template, &body)?;
        let atlassian = self.merged_template_mcp(template, &body)?;
        for repo in planned.iter().filter(|repo| !repo.git_url.is_empty()) {
            self.clone_into_folder(&req.ctx, &repo.folder, &repo.git_url, &repo.sparse)?;
        }
        self.install_template_agents(template)?;
        for planned_repo in &planned {
            let template_repo = template
                .repos
                .iter()
                .find(|item| item.kind == planned_repo.kind)
                .ok_or_else(|| crate::api_error::ApiError::not_found("unknown template repository"))?;
            self.place_template_repo(template_repo, &planned_repo.folder)?;
            let repo = planned_repo;
            if repo.git_url.is_empty() {
                continue;
            }
            let snap = self.load().or_status(500)?;
            self.store
                .save_repo_sparse(&snap, &repo.kind, &repo.sparse)
                .or_status(500)?;
        }
        self.store.save_atlassian(&atlassian).or_status(400)?;
        self.enable_template_tools(template)?;
        self.store.save_template(template.id).or_status(500)?;
        let warnings = self.start_template_indexes(
            &planned
                .iter()
                .map(|repo| (repo.kind.clone(), repo.folder.clone(), repo.index))
                .collect::<Vec<_>>(),
        );
        let mut state = self.snapshot().or_status(500)?;
        if !warnings.is_empty() {
            state["warnings"] = json!(warnings);
        }
        Ok(write_json(200, &state))
    }

    /// Replaces local agent files and each repository's index and guide files with this template.
    /// The template must be the one in use. Folders, services, and saved tokens stay.
    /// Nothing is written until every repository folder from the template is present.
    pub(crate) fn overwrite_template(&self, id: &str) -> ApiResult<Response> {
        let template = find(id.trim()).ok_or_else(|| ApiError::not_found("unknown template"))?;
        let current = self.store.template_id().or_status(500)?;
        if current != template.id {
            return Err(ApiError::bad_request("This template is not in use."));
        }
        self.template_repos_ready(template)?;
        self.overwrite_template_agents(template)?;
        for repo in template.repos {
            self.refresh_template_repo(repo)?;
        }
        Ok(write_json(200, &self.snapshot().or_status(500)?))
    }

    /// Writes catalog agents that are missing, then gives GitHub CLI to the agents the template names.
    fn install_template_agents(&self, template: &Template) -> ApiResult<()> {
        let dir = self.agent_dir().or_status(500)?;
        agentfile::ensure(&dir, "cursor").or_status(500)?;
        presets::install_agents(template.id, &dir).or_status(500)?;
        if !template.github_cli {
            return Ok(());
        }
        let detail = github_detail();
        for id in template.github_agents {
            ensure_agent_tool(&dir, id, "github_cli", &detail).or_status(500)?;
        }
        Ok(())
    }

    /// Replaces the template's agent files, including files the user has edited.
    fn overwrite_template_agents(&self, template: &Template) -> ApiResult<()> {
        let dir = self.agent_dir().or_status(500)?;
        agentfile::ensure(&dir, "cursor").or_status(500)?;
        presets::overwrite_agents(template.id, &dir).or_status(500)?;
        Ok(())
    }

    /// Every repository in the template already has a folder on disk.
    fn template_repos_ready(&self, template: &Template) -> ApiResult<()> {
        let snap = self.load().or_status(500)?;
        for repo in template.repos {
            let folder = snap.repo(repo.kind).folder;
            let title = repo_title(repo.kind);
            let folder = folder.trim();
            if folder.is_empty() {
                return Err(ApiError::bad_request(format!("{title} has no folder.")));
            }
            match fs::metadata(folder) {
                Ok(info) if info.is_dir() => {}
                _ => return Err(ApiError::bad_request(format!("{title} folder {folder} does not exist"))),
            }
        }
        Ok(())
    }

    /// Points the repository at `folder`, records its index, and writes the template layout.
    fn place_template_repo(&self, repo: &TemplateRepo, folder: &str) -> ApiResult<()> {
        let kind = repo.kind;
        let mut snap = self.load().or_status(500)?;
        if !snap.repos.iter().any(|item| item.kind == kind) {
            snap.repos.push(console::Repo {
                kind: kind.to_string(),
                ..Default::default()
            });
            snap = self.persist_repos(snap).or_status(400)?;
        }
        self.store.save_repo_folder(&snap, kind, folder).or_status(400)?;
        self.refresh_template_repo(repo)
    }

    /// Sets the template's index and guide files. The folder, services, and per-service guides stay.
    fn refresh_template_repo(&self, repo: &TemplateRepo) -> ApiResult<()> {
        let kind = repo.kind;
        let snap = self.load().or_status(500)?;
        self.store.save_repo_index(&snap, kind, repo.index).or_status(400)?;
        let snap = self.load().or_status(500)?;
        let saved = snap.repo(kind).clone();
        let guides: Vec<String> = repo.guides.iter().map(|name| (*name).to_string()).collect();
        self.store
            .save_repo_layout(
                &snap,
                kind,
                saved.divided,
                &saved.services,
                &guides,
                &saved.service_guides,
            )
            .or_status(400)?;
        Ok(())
    }

    /// Turns the template's MCP servers on, keeping a saved token or site when the form leaves it blank.
    fn merged_template_mcp(&self, template: &Template, body: &ApplyBody) -> ApiResult<Atlassian> {
        let saved = self.store.atlassian().or_status(500)?;
        let mut next = saved;
        next.enabled = template.jira || template.confluence;
        if !body.username.trim().is_empty() {
            next.username = body.username.trim().to_string();
        }
        if !body.api_token.trim().is_empty() {
            next.api_token = body.api_token.trim().to_string();
        }
        if template.jira {
            next.jira.enabled = true;
            if !body.jira_url.trim().is_empty() {
                next.jira.url = body.jira_url.trim().to_string();
            }
        }
        if template.confluence {
            next.confluence.enabled = true;
            if !body.confluence_url.trim().is_empty() {
                next.confluence.url = body.confluence_url.trim().to_string();
            }
        }
        next.validate().or_status(400)?;
        Ok(next)
    }

    /// Turns on the tools the template names. A tool it does not name stays as it is.
    fn enable_template_tools(&self, template: &Template) -> ApiResult<()> {
        let mut settings = self.load_tools().or_status(500)?;
        if template.github_cli {
            settings.github_cli = true;
        }
        self.save_tools(&settings)
    }

    /// Starts each index that is not already in the folder. A failure is reported and does not undo the setup.
    fn start_template_indexes(&self, folders: &[(String, String, &str)]) -> Vec<String> {
        let mut warnings = Vec::new();
        for (kind, folder, index) in folders {
            if index_present(folder, index) {
                continue;
            }
            let started = match *index {
                "obsidian" => self.jobs.start_obsidian(kind, folder),
                "codegraph" => self.jobs.start_codegraph(&self.root, kind, folder),
                _ => continue,
            };
            if let Err(err) = started {
                warnings.push(format!("{}: {err}", repo_title(kind)));
            }
        }
        warnings
    }
}

/// The folder for every repository in the template. Checked before anything is written.
/// A Git URL clones into the given folder, or into the kind's folder next to the app when that
/// folder is empty (`docs` for document).
fn plan_template_repos(server: &Server, template: &Template, body: &ApplyBody) -> ApiResult<Vec<PlannedRepo>> {
    let mut out = Vec::with_capacity(template.repos.len());
    for repo in template.repos {
        let title = repo_title(repo.kind);
        let input = body.repos.iter().find(|item| item.kind.trim() == repo.kind);
        let Some(input) = input else {
            return Err(crate::api_error::ApiError::bad_request(format!(
                "Choose a folder or a Git URL for {title}."
            )));
        };
        if !input.git_url.trim().is_empty() {
            out.push(planned_clone(server, repo.kind, repo.index, &title, input)?);
            continue;
        }
        out.push(planned_local(repo.kind, repo.index, &title, input)?);
    }
    Ok(out)
}

/// A folder the user already has. It must be an absolute directory.
fn planned_local(kind: &str, index: &'static str, title: &str, input: &RepoInput) -> ApiResult<PlannedRepo> {
    let folder = path::clean(input.folder.trim());
    if folder.is_empty() {
        return Err(crate::api_error::ApiError::bad_request(format!(
            "Choose a folder or a Git URL for {title}."
        )));
    }
    if !is_abs(&folder) {
        return Err(crate::api_error::ApiError::bad_request(format!(
            "{title} folder must be an absolute path"
        )));
    }
    match fs::metadata(&folder) {
        Ok(info) if info.is_dir() => {}
        _ => {
            return Err(crate::api_error::ApiError::bad_request(format!(
                "{title} folder {folder} does not exist"
            )))
        }
    }
    Ok(PlannedRepo {
        kind: kind.to_string(),
        folder,
        index,
        git_url: String::new(),
        sparse: String::new(),
    })
}

/// A clone into the folder the user chose. An empty folder uses the kind's folder next to the app.
/// That folder is created when the clone runs, and it must hold no repository content.
fn planned_clone(
    server: &Server,
    kind: &str,
    index: &'static str,
    title: &str,
    input: &RepoInput,
) -> ApiResult<PlannedRepo> {
    let git_url = input.git_url.trim().to_string();
    if !crate::clone::valid_git_url(&git_url) {
        return Err(crate::api_error::ApiError::bad_request(format!(
            "{title} Git URL is not valid"
        )));
    }
    let sparse = console::sparse_path(&input.sparse)
        .map_err(|err| crate::api_error::ApiError::bad_request(format!("{title}: {err}")))?;
    let beside = toolchain::folder(&server.root, kind);
    let chosen = input.folder.trim();
    let folder = if chosen.is_empty() {
        beside.clone()
    } else {
        let folder = path::clean(chosen);
        if !is_abs(&folder) {
            return Err(crate::api_error::ApiError::bad_request(format!(
                "{title} folder must be an absolute path"
            )));
        }
        folder
    };
    if !crate::clone::folder_empty(&folder).or_status(500)? {
        let place = if folder == beside {
            format!("{folder}, next to the app,")
        } else {
            folder.clone()
        };
        return Err(crate::api_error::ApiError::bad_request(format!(
            "{title} clones into {place} and that folder is not empty"
        )));
    }
    Ok(PlannedRepo {
        kind: kind.to_string(),
        folder,
        index,
        git_url,
        sparse,
    })
}

fn index_present(folder: &str, index: &str) -> bool {
    let name = match index {
        "obsidian" => ".obsidian",
        "codegraph" => ".codegraph",
        _ => return false,
    };
    fs::metadata(path::join(&[folder, name])).is_ok_and(|info| info.is_dir())
}

fn github_detail() -> String {
    tools::catalog()
        .into_iter()
        .find(|item| item.id == "github_cli")
        .map(|item| item.detail)
        .unwrap_or_default()
}

/// Adds `tool_id` to the agent when that file exists and does not already list it.
fn ensure_agent_tool(dir: &str, id: &str, tool_id: &str, description: &str) -> Result<()> {
    let Some(mut file) = agentfile::find(dir, id)? else {
        return Ok(());
    };
    if file.tools.iter().any(|item| item.id == tool_id) {
        return Ok(());
    }
    file.tools.push(agentfile::Use {
        id: tool_id.to_string(),
        description: description.to_string(),
        ..Default::default()
    });
    agentfile::save(dir, id, &file)
}
