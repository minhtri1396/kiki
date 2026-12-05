//! Starting an agent in the Agent Orchestration tool Settings chose. Only Orca is supported.
//!
//! Pattern: State. [`Orchestrator`] is the closed set of tools; each launch and preview `match`es it exhaustively.

use anyhow::{anyhow, Result};

use kiki_console as console;
use kiki_jobs as jobs;
use kiki_orca as orca;
use kiki_orca::{FeatureSpec, LaunchSpec};
use kiki_util::Ctx;

use super::prepare::LaunchPrep;
use super::worktree::repo_readonly;
use super::Server;

/// An Agent Orchestration tool that can start agents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Orchestrator {
    Orca,
}

impl Orchestrator {
    /// The tool saved in the setup, or Orca when none is saved.
    fn of(prep: &LaunchPrep) -> Result<Orchestrator> {
        match console::normalize_orchestrator(&prep.snap.orchestrator).as_str() {
            "orca" => Ok(Orchestrator::Orca),
            _ => Err(anyhow!("Agent Orchestration tool is not supported")),
        }
    }
}

impl Server {
    /// The command that would start this agent, and the Orca project it would run in.
    pub(crate) fn preview_orchestrator(&self, prep: &LaunchPrep) -> Result<(String, String)> {
        match Orchestrator::of(prep)? {
            Orchestrator::Orca => preview_orca(prep),
        }
    }

    /// Prepares guardrails, hooks, tools and MCP servers for the agent, then starts it.
    pub(crate) fn launch_orchestrator(&self, ctx: &Ctx, prep: &LaunchPrep) -> Result<String> {
        self.guard_binder().bind(
            &prep.task_id,
            &prep.agent.id,
            &prep.worktree,
            repo_readonly(&prep.agent.repos, &prep.kind),
            &prep.snap.repo(&prep.kind).services,
        )?;
        self.ensure_agent_hooks(prep.tool)?;
        self.ensure_agent_tools(prep)?;
        self.ensure_agent_mcps(prep)?;
        match Orchestrator::of(prep)? {
            Orchestrator::Orca => self.launch_orca(ctx, prep),
        }
    }

    fn launch_orca(&self, ctx: &Ctx, prep: &LaunchPrep) -> Result<String> {
        let mut client = self.orca.clone();
        client.env.push(format!("KIKI_AGENT={}", prep.agent.id));
        // The hooks send the task along, so an agent is only allowed in the worktrees of its own task.
        if !prep.task_id.trim().is_empty() {
            client.env.push(format!("KIKI_TASK={}", prep.task_id.trim()));
        }
        // The callback outlives this call's borrow of `self`, so it holds only the shared guard state.
        let binder = self.guard_binder();
        let agent_id = prep.agent.id.clone();
        let task_id = prep.task_id.clone();
        let readonly = repo_readonly(&prep.agent.repos, &prep.kind);
        let services = prep.snap.repo(&prep.kind).services.clone();
        let mut prompt = prep.prompt.clone();
        // Every repository of the agent gets its own task worktree before the agent starts, even when two of them
        // sit in one git checkout. The prompt then names the worktree folders, so the agent edits, commits and
        // pushes on the task branch of each repository and never in the main checkout.
        if !prep.task_id.is_empty() {
            let mut snap = prep.snap.clone();
            for repo in task_repos(prep)? {
                let feature = feature_spec(prep, &repo.kind, repo.branch.clone())?;
                let folder = client.ensure_task_worktree(ctx, &repo.folder, &repo.project, &feature)?;
                if repo.kind != prep.kind {
                    binder.bind(&prep.task_id, &prep.agent.id, &folder, repo.readonly, &repo.services)?;
                } else {
                    snap.worktree = folder.clone();
                }
                if let Some(saved) = snap.repos.iter_mut().find(|saved| saved.kind == repo.kind) {
                    saved.folder = folder;
                }
            }
            prompt = prep.prompt_for(&snap);
        }
        client.on_worktree = Some(std::sync::Arc::new(move |path: &str| {
            binder.bind(&task_id, &agent_id, path, readonly, &services)
        }));
        client.launch(ctx, &launch_spec(prep, &prompt)?)
    }
}

/// The Orca launch for `prep` with `prompt`: a plain launch, or a task worktree when the launch belongs to a task.
fn launch_spec(prep: &LaunchPrep, prompt: &str) -> Result<LaunchSpec> {
    let builder = |project: String| {
        LaunchSpec::builder(prep.tool.id(), &prep.worktree, project, &prep.agent.id)
            .prompt(prompt)
            .model(&prep.model)
    };
    let project = project_of(prep, &prep.kind)?;
    if prep.task_id.is_empty() {
        return Ok(builder(project).build());
    }
    let branch = orca::feature_branch(&prep.ticket, &prep.slug, &prep.kind)?;
    Ok(builder(project)
        .feature(feature_spec(prep, &prep.kind, branch)?)
        .build())
}

/// The Orca project of repository `kind`. Repositories whose folders sit in one git checkout share one project.
fn project_of(prep: &LaunchPrep, kind: &str) -> Result<String> {
    let folders: Vec<(String, String)> = prep
        .snap
        .repos
        .iter()
        .map(|repo| (repo.kind.clone(), repo.folder.clone()))
        .collect();
    orca::repo_project_name(&prep.snap.workspace_id, kind, &folders)
}

/// The task worktree of repository `repo` of `prep` on `branch`: in the sidebar folder of the workspace, named
/// `{task id}-{repo}`. The task must have a valid group.
fn feature_spec(prep: &LaunchPrep, repo: &str, branch: String) -> Result<FeatureSpec> {
    if prep.group_id.trim().is_empty() {
        return Err(anyhow!("Choose a group before starting this task."));
    }
    if !orca::valid_task_id(&prep.group_id) {
        return Err(anyhow!("group id is not valid"));
    }
    Ok(FeatureSpec {
        folder: orca::workspace_folder_name(&prep.snap.workspace_id)?,
        task_id: prep.task_id.trim().to_string(),
        repo: repo.trim().to_string(),
        branch,
    })
}

fn preview_orca(prep: &LaunchPrep) -> Result<(String, String)> {
    let project = project_of(prep, &prep.kind)?;
    if prep.task_id.is_empty() {
        return Ok((orca_command(prep, &project, None), project));
    }
    let feature = feature_spec(prep, &prep.kind, String::new())?;
    let worktree = orca::task_worktree_name(&feature.task_id, &feature.repo);
    let mut command = format!(
        "folder {}\nproject {project}\nworktree {}\nworktree {worktree}\n{}",
        feature.folder,
        orca::MAIN_WORKTREE_NAME,
        orca_command(prep, &project, Some(&worktree))
    );
    for kind in other_repo_kinds(prep) {
        command.push_str(&format!(
            "\nworktree {}",
            orca::task_worktree_name(&feature.task_id, &kind)
        ));
    }
    Ok((command, project))
}

/// Repository kinds on this agent, other than the one the agent process starts in, that have a folder.
fn other_repo_kinds(prep: &LaunchPrep) -> Vec<String> {
    prep.agent
        .repos
        .iter()
        .filter_map(|repo| {
            let kind = repo.kind.trim();
            if kind.is_empty() || kind == prep.kind {
                return None;
            }
            let saved = prep.snap.repo(kind);
            let folder = saved.folder.trim();
            if folder.is_empty() {
                None
            } else {
                Some(kind.to_string())
            }
        })
        .collect()
}

/// One repository that gets its own task worktree. The agent still starts in `prep.kind`.
struct TaskRepo {
    kind: String,
    folder: String,
    project: String,
    branch: String,
    readonly: bool,
    services: Vec<String>,
}

/// Every repository on the agent that has a folder. Each one is a separate git checkout.
fn task_repos(prep: &LaunchPrep) -> Result<Vec<TaskRepo>> {
    let mut out = Vec::new();
    for repo in &prep.agent.repos {
        let kind = repo.kind.trim();
        if kind.is_empty() {
            continue;
        }
        let saved = prep.snap.repo(kind);
        let folder = saved.folder.trim();
        if folder.is_empty() {
            continue;
        }
        out.push(TaskRepo {
            kind: kind.to_string(),
            folder: folder.to_string(),
            project: project_of(prep, kind)?,
            branch: orca::feature_branch(&prep.ticket, &prep.slug, kind)?,
            readonly: repo.readonly,
            services: saved.services.clone(),
        });
    }
    Ok(out)
}

/// The `orca agent launch` command as shown in the preview; the prompt is replaced by `<prompt>`. A task
/// launch runs in the worktree named `task_worktree`, which is picked by its Orca id.
fn orca_command(prep: &LaunchPrep, project: &str, task_worktree: Option<&str>) -> String {
    let mut args = match task_worktree {
        None => orca::launch_args(prep.tool.id(), &prep.worktree, &prep.prompt, &prep.model),
        Some(name) => orca::launch_args_in(
            prep.tool.id(),
            &format!("id:<worktree {name}>"),
            &prep.prompt,
            &prep.model,
        ),
    };
    for i in 0..args.len().saturating_sub(1) {
        if args[i] == "--prompt" {
            args[i + 1] = "<prompt>".to_string();
        }
    }
    format!(
        "project {project}\ntab {}\norca {}",
        prep.agent.id,
        jobs::format_args(&args)
    )
}
