//! The conversation a template's agents have with each other.
//!
//! It is read from the agent files the template ships: `## Input`, `## Output`, the
//! messages under Agents Coordination, and the repositories, MCP servers, and tools
//! each agent lists. A template that only names catalog agents, with no files yet,
//! uses those catalog notes the same way. Adding a template is defining its agents;
//! this view is built from that definition.

use anyhow::{anyhow, Result};
use kiki_agentdef as agentdef;
use kiki_agentfile as agentfile;
use kiki_tools as tools;
use serde_json::{json, Value};

use super::presets;

struct Item {
    name: String,
    detail: String,
    default: String,
}

/// The agents of `template_id`, each with its inputs, outputs, repositories, MCP servers,
/// tools, and the messages it sends.
pub(crate) fn agents_json(template_id: &str) -> Result<Vec<Value>> {
    let sources = presets::sources(template_id);
    if sources.is_empty() {
        return Ok(catalog_agents());
    }
    let mut agents = Vec::with_capacity(sources.len());
    for (rel, text) in sources {
        let file = agentfile::decode(text).map_err(|err| anyhow!("read template agent {rel}: {err}"))?;
        let category = rel.split_once('/').map(|(name, _)| name).unwrap_or("");
        agents.push(file_json(&file, category));
    }
    Ok(agents)
}

fn file_json(file: &agentfile::File, category: &str) -> Value {
    let title = if file.name.is_empty() {
        file.id.clone()
    } else {
        file.name.clone()
    };
    let sends: Vec<Value> = file
        .works_with
        .iter()
        .flat_map(|peer| {
            peer.handoffs.iter().map(|handoff| {
                json!({
                    "to": peer.id,
                    "when": handoff.when,
                    "send": handoff.send,
                    "reply": handoff.reply,
                    "maxLoops": handoff.max_loops,
                })
            })
        })
        .collect();
    json!({
        "id": file.id,
        "title": title,
        "group": category,
        "summary": file.description,
        "inputs": items_json(&section_items(&file.prompt, "input")),
        "outputs": items_json(&section_items(&file.prompt, "output")),
        "repos": repo_json(&file.repos),
        "mcps": use_json(&file.mcps),
        "tools": use_json(&file.tools),
        "sends": sends,
    })
}

fn repo_json(repos: &[agentfile::Repository]) -> Vec<Value> {
    repos
        .iter()
        .filter(|repo| !repo.kind.trim().is_empty())
        .map(|repo| repo_value(&repo.kind, &repo.description, repo.readonly))
        .collect()
}

fn repo_value(kind: &str, detail: &str, readonly: bool) -> Value {
    json!({
        "id": kind,
        "name": super::repo_title(kind),
        "detail": detail,
        "readonly": readonly,
    })
}

fn use_json(items: &[agentfile::Use]) -> Vec<Value> {
    items
        .iter()
        .filter(|item| !item.id.trim().is_empty())
        .map(|item| named_use(&item.id, "", &item.description))
        .collect()
}

fn named_use(id: &str, name: &str, detail: &str) -> Value {
    let given = name.trim();
    json!({
        "id": id,
        "name": if given.is_empty() { use_name(id) } else { given.to_string() },
        "detail": detail,
    })
}

fn use_name(id: &str) -> String {
    match id {
        "atlassian_jira" => "Atlassian - Jira".to_string(),
        "atlassian_confluence" => "Atlassian - Confluence".to_string(),
        "atlassian" => "Atlassian".to_string(),
        _ => tools::catalog()
            .into_iter()
            .find(|item| item.id == id)
            .map(|item| item.name)
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| id.to_string()),
    }
}

fn catalog_agents() -> Vec<Value> {
    agentdef::CATALOG
        .iter()
        .map(|agent| {
            let sends: Vec<Value> = agent
                .peers
                .iter()
                .filter(|peer| !peer.collaboration.trim().is_empty())
                .map(|peer| {
                    json!({
                        "to": peer.id,
                        "when": "",
                        "send": peer.collaboration,
                        "reply": "",
                        "maxLoops": 0,
                    })
                })
                .collect();
            json!({
                "id": agent.id,
                "title": agent.title,
                "group": agent.group,
                "summary": agent.summary,
                "inputs": [],
                "outputs": [],
                "repos": catalog_repos(&agent.repos),
                "mcps": catalog_uses(&agent.mcps),
                "tools": catalog_uses(&agent.tools),
                "sends": sends,
            })
        })
        .collect()
}

fn catalog_repos(repos: &[agentdef::Repo]) -> Vec<Value> {
    repos
        .iter()
        .filter(|repo| !repo.kind.trim().is_empty())
        .map(|repo| repo_value(&repo.kind, &repo.description, repo.readonly))
        .collect()
}

fn catalog_uses(items: &[agentdef::Use]) -> Vec<Value> {
    items
        .iter()
        .filter(|item| !item.id.trim().is_empty())
        .map(|item| named_use(&item.id, &item.name, &item.description))
        .collect()
}

/// The named items of one `## Input` or `## Output` section, as the web UI shows them.
pub(crate) fn section_json(body: &str, heading: &str) -> Vec<Value> {
    items_json(&section_items(body, heading))
}

fn items_json(items: &[Item]) -> Vec<Value> {
    items
        .iter()
        .map(|item| {
            json!({
                "name": item.name,
                "detail": item.detail,
                "default": item.default,
            })
        })
        .collect()
}

/// The named items of one `## Input` or `## Output` section.
fn section_items(body: &str, heading: &str) -> Vec<Item> {
    let mut inside = false;
    let mut fenced = false;
    let mut items: Vec<Item> = Vec::new();
    let mut current: Option<Item> = None;
    for raw in body.lines() {
        let line = raw.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
        }
        if !fenced && line.starts_with("## ") {
            if inside {
                break;
            }
            inside = line[3..].trim().eq_ignore_ascii_case(heading);
            continue;
        }
        if !inside || line.is_empty() {
            continue;
        }
        if let Some((name, detail)) = bold_item(line) {
            items.extend(current.take());
            current = Some(Item {
                name,
                detail,
                default: String::new(),
            });
            continue;
        }
        let Some(item) = current.as_mut() else {
            continue;
        };
        if let Some(value) = line.strip_prefix("Default:") {
            let value = value.trim();
            if value != "(none)" {
                item.default = value.to_string();
            }
        } else if item.detail.is_empty() {
            item.detail = line.to_string();
        } else {
            item.detail.push(' ');
            item.detail.push_str(line);
        }
    }
    items.extend(current);
    items.retain(|item| !item.name.is_empty());
    items
}

/// `- **Name**`, `- **Name**. detail`, or `- **Name**: detail`.
fn bold_item(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("- **")?;
    let end = rest.find("**")?;
    let name = rest[..end].trim();
    if name.is_empty() {
        return None;
    }
    let after = rest[end + 2..].trim();
    let detail = after.trim_start_matches(['.', ':']).trim().to_string();
    Some((name.to_string(), detail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_and_output_sections_keep_names_details_and_defaults() {
        let body = "\
## Role\n\nx\n\n\
## Input\n\n\
- **Ticket**\n  The Jira key. More text.\n\n\
- **Status**\n  Starting status.\n  Default: draft\n\n\
## Output\n\n\
- **Report**. The written report\n\
- **Files**\n  The paths.\n\n\
## Principles\n\n- **Ignore**\n";
        let inputs = section_items(body, "input");
        assert_eq!(inputs.len(), 2);
        assert_eq!(inputs[0].name, "Ticket");
        assert_eq!(inputs[0].detail, "The Jira key. More text.");
        assert_eq!(inputs[1].name, "Status");
        assert_eq!(inputs[1].detail, "Starting status.");
        assert_eq!(inputs[1].default, "draft");
        let outputs = section_items(body, "output");
        assert_eq!(outputs[0].name, "Report");
        assert_eq!(outputs[0].detail, "The written report");
        assert_eq!(outputs[1].name, "Files");
        assert_eq!(outputs[1].detail, "The paths.");
    }
}
