//! Built-in setup templates. A template names the agents, repositories, indexes, MCP servers, and tools
//! KIKI already ships. Applying one fills those in from the template and asks the user only for what
//! the template cannot know: each repository folder, and an MCP token that is not saved yet.

mod apply;
mod controller;
pub(crate) mod presets;

pub(crate) use controller::TemplateController;

use kiki_agentdef as agentdef;
use kiki_console as console;
use kiki_mcp::Atlassian;
use serde_json::{json, Value};

use crate::Server;

struct TemplateServiceGuide {
    service: &'static str,
    shared: bool,
}

/// One repository the template sets up. The folder is not part of the template.
struct TemplateRepo {
    kind: &'static str,
    /// `codegraph` or `obsidian`.
    index: &'static str,
    divided: bool,
    services: &'static [&'static str],
    guides: &'static [&'static str],
    service_guides: &'static [TemplateServiceGuide],
}

/// One template shipped with the app.
struct Template {
    id: &'static str,
    name: &'static str,
    summary: &'static str,
    repos: &'static [TemplateRepo],
    /// Agents that receive GitHub CLI when the template turns that tool on.
    github_agents: &'static [&'static str],
    jira: bool,
    confluence: bool,
    github_cli: bool,
}

const REPO_GUIDES: &[&str] = &["AGENTS.md"];

/// The setup KIKI already ships for building a feature: the catalog agents, the four repositories,
/// CodeGraph on the code repositories, Obsidian on the document repository, Atlassian, and GitHub CLI.
const FEATURE: Template = Template {
    id: "feature-implementation",
    name: "Feature Implementation",
    summary: "The feature team KIKI ships. It creates the requirement, backend, website, and mobile agents, points Backend, Website, and Mobile at CodeGraph and Document at Obsidian, turns on Atlassian for Jira and Confluence, and turns on GitHub CLI for the developers and reviewers.",
    repos: &[
        TemplateRepo {
            kind: "backend",
            index: "codegraph",
            divided: true,
            services: &[],
            guides: REPO_GUIDES,
            service_guides: &[],
        },
        TemplateRepo {
            kind: "website",
            index: "codegraph",
            divided: true,
            services: &["admin", "user"],
            guides: REPO_GUIDES,
            service_guides: &[
                TemplateServiceGuide {
                    service: "admin",
                    shared: true,
                },
                TemplateServiceGuide {
                    service: "user",
                    shared: true,
                },
            ],
        },
        TemplateRepo {
            kind: "mobile",
            index: "codegraph",
            divided: true,
            services: &[],
            guides: REPO_GUIDES,
            service_guides: &[],
        },
        TemplateRepo {
            kind: "document",
            index: "obsidian",
            divided: false,
            services: &[],
            guides: REPO_GUIDES,
            service_guides: &[],
        },
    ],
    github_agents: &[
        "backend_runner",
        "backend_reviewer",
        "website_runner",
        "website_reviewer",
        "mobile_runner",
        "mobile_reviewer",
    ],
    jira: true,
    confluence: true,
    github_cli: true,
};

const TEMPLATES: &[Template] = &[FEATURE];

fn find(id: &str) -> Option<&'static Template> {
    TEMPLATES.iter().find(|template| template.id == id)
}

fn repo_title(kind: &str) -> String {
    console::Repo {
        kind: kind.to_string(),
        ..Default::default()
    }
    .title()
}

impl Server {
    /// The templates, with each repository's saved folder and which Atlassian fields are still empty.
    pub(crate) fn template_list(&self) -> anyhow::Result<Vec<Value>> {
        let snap = self.load()?;
        let atlassian = self.store.atlassian()?;
        let current = self.store.template_id()?;
        Ok(TEMPLATES
            .iter()
            .map(|template| template_json(template, &snap, &atlassian, template.id == current))
            .collect())
    }
}

fn template_json(template: &Template, snap: &console::Snapshot, atlassian: &Atlassian, active: bool) -> Value {
    let repos: Vec<Value> = template
        .repos
        .iter()
        .map(|repo| {
            json!({
                "kind": repo.kind,
                "title": repo_title(repo.kind),
                "index": repo.index,
                "folder": snap.repo(repo.kind).folder,
            })
        })
        .collect();
    let agents: Vec<Value> = agentdef::CATALOG
        .iter()
        .map(|agent| {
            json!({
                "id": agent.id,
                "title": agent.title,
                "group": agent.group,
            })
        })
        .collect();
    let mut tools = Vec::new();
    if template.github_cli {
        tools.push(json!({ "id": "github_cli", "name": "GitHub CLI" }));
    }
    json!({
        "id": template.id,
        "name": template.name,
        "summary": template.summary,
        "active": active,
        "agents": agents,
        "repos": repos,
        "tools": tools,
        "mcp": {
            "id": "atlassian",
            "name": "Atlassian",
            "jira": template.jira,
            "confluence": template.confluence,
            "username": atlassian.username,
            "tokenSet": !atlassian.api_token.trim().is_empty(),
            "jiraUrl": atlassian.jira.url,
            "confluenceUrl": atlassian.confluence.url,
        },
    })
}
