//! Review every agent's setup and the messages between agents with one AI tool.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Map, Value};

use kiki_agentfile as agentfile;
use kiki_console as console;
use kiki_util::{Ctx, CtxErr};

use super::agent_json::agent_json;
use super::catalog::mcps_from_atlassian;
use super::Server;
use crate::api_error::{ApiError, ApiResult, OrStatus};
use crate::http::{json_bytes, read_json, write_json, Request, Response};

/// How long a review may run. Several agent prompts are sent together, and the model
/// often spends a long time thinking before it prints the answer.
const REVIEW_TIMEOUT: Duration = Duration::from_secs(60 * 60);

#[derive(Deserialize, Default)]
#[serde(default)]
struct ReviewBody {
    tool: String,
    model: String,
}

/// `POST /api/agents/review`. Streams a snapshot of the agents, then the model's review.
pub(crate) fn review(server: &Server, req: &Request) -> ApiResult<Response> {
    let body: ReviewBody = read_json(req)?;
    let tool = console::parse_tool(&body.tool).or_status(400)?;
    let dir = server.agent_dir().or_status(500)?;
    let files = agentfile::list(&dir).or_status(500)?;
    if files.is_empty() {
        return Err(ApiError::bad_request("No agents to review."));
    }
    let model = console::resolve_model(&server.model_catalog(), tool, body.model.trim()).or_status(400)?;
    let bundle = review_bundle(server, &files).or_status(500)?;
    let agents = bundle["agents"].clone();
    let text = serde_json::to_string_pretty(&bundle).or_status(500)?;
    let instruction = console::review_instruction(&text).or_status(400)?;
    let ctx = req.ctx.with_timeout(REVIEW_TIMEOUT);
    let slot = Arc::clone(&server.review_cancel);
    let id = arm_review(&slot, &ctx);
    let leave = Arc::clone(&slot);
    let reply = Response::stream(200, "application/x-ndjson", move |w: &mut dyn Write| {
        let _leave = ReviewLeave { slot: leave, id };
        if write_line(w, &json!({ "type": "snapshot", "agents": agents })).is_err() {
            ctx.cancel();
            return;
        }
        let result = {
            let sink: &mut dyn Write = w;
            console::generate_instruction(&ctx, tool, &model, &instruction, &mut |event| {
                if let Err(err) = write_line(sink, &event) {
                    ctx.cancel();
                    return Err(err.into());
                }
                Ok(())
            })
        };
        if let Err(err) = result {
            if ctx.err() != Some(CtxErr::Canceled) {
                let _ = write_line(w, &json!({ "type": "error", "error": format!("{err:#}") }));
            }
        }
        ctx.cancel();
    });
    Ok(reply.with_header("Cache-Control", "no-store"))
}

/// `POST /api/agents/review/cancel`. Stops the AI tool that is reviewing agents.
pub(crate) fn cancel_review(server: &Server, _req: &Request) -> ApiResult<Response> {
    server.cancel_agent_review();
    Ok(write_json(200, &json!({ "ok": true })))
}

impl Server {
    /// Stops the running agent review, if there is one. The AI process is killed.
    pub fn cancel_agent_review(&self) -> bool {
        cancel_running_review(&self.review_cancel)
    }
}

/// Remembers `ctx` so a later cancel reaches the process this review started.
fn arm_review(slot: &Mutex<Option<(u64, Ctx)>>, ctx: &Ctx) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut guard = slot.lock().unwrap_or_else(|err| err.into_inner());
    if let Some((_, old)) = guard.take() {
        old.cancel();
    }
    *guard = Some((id, ctx.clone()));
    id
}

fn disarm_review(slot: &Mutex<Option<(u64, Ctx)>>, id: u64) {
    let mut guard = slot.lock().unwrap_or_else(|err| err.into_inner());
    if guard.as_ref().is_some_and(|(current, _)| *current == id) {
        *guard = None;
    }
}

fn cancel_running_review(slot: &Mutex<Option<(u64, Ctx)>>) -> bool {
    let guard = slot.lock().unwrap_or_else(|err| err.into_inner());
    let Some((_, ctx)) = guard.as_ref() else {
        return false;
    };
    ctx.cancel();
    true
}

/// Drops the run from the cancel slot when the review stream ends.
struct ReviewLeave {
    slot: Arc<Mutex<Option<(u64, Ctx)>>>,
    id: u64,
}

impl Drop for ReviewLeave {
    fn drop(&mut self) {
        disarm_review(&self.slot, self.id);
    }
}

/// The document the model reviews: the agents, plus the repositories, MCP servers, and tools it may name.
fn review_bundle(server: &Server, files: &[agentfile::File]) -> anyhow::Result<Value> {
    let snap = server.load()?;
    let tools = server.enabled_tools()?;
    let atlassian = server.atlassian_setup()?;
    let mcps = mcps_from_atlassian(&atlassian);
    let agents: Vec<Value> = files.iter().map(agent_json).collect();
    let repositories: Vec<Value> = snap
        .repos
        .iter()
        .filter(|repo| !repo.kind.trim().is_empty())
        .map(repository_json)
        .collect();
    Ok(json!({
        "launch": {
            "orchestrator": snap.orchestrator,
            "root": snap.root,
            "setupFile": snap.setup_file,
            "workspaceId": snap.workspace_id,
        },
        "repositories": repositories,
        "mcps": mcps.iter().map(|item| json!({ "id": item.id, "name": item.name })).collect::<Vec<_>>(),
        "tools": tools.iter().map(|item| json!({ "id": item.id, "name": item.name })).collect::<Vec<_>>(),
        "agents": agents,
    }))
}

/// The repository facts KIKI copies into the launch prompt: folder, guides, index, checkout, and services.
fn repository_json(repo: &kiki_console::Repo) -> Value {
    let mut row = Map::new();
    row.insert("kind".into(), json!(repo.kind));
    row.insert("name".into(), json!(repo.title()));
    put_text(&mut row, "folder", &repo.folder);
    put_list(&mut row, "guides", &repo.guides);
    put_text(&mut row, "index", &repo.index);
    put_text(&mut row, "sparse", &repo.sparse);
    if repo.uses_services() {
        row.insert("divided".into(), json!(true));
        put_list(&mut row, "services", &repo.services);
        let guides: Vec<Value> = repo
            .service_guides
            .iter()
            .filter(|item| !item.service.trim().is_empty())
            .map(|item| json!({ "service": item.service, "shared": item.shared, "guides": item.guides }))
            .collect();
        if !guides.is_empty() {
            row.insert("serviceGuides".into(), Value::Array(guides));
        }
    }
    Value::Object(row)
}

fn put_text(row: &mut Map<String, Value>, key: &str, value: &str) {
    let value = value.trim();
    if !value.is_empty() {
        row.insert(key.to_string(), Value::String(value.to_string()));
    }
}

fn put_list(row: &mut Map<String, Value>, key: &str, values: &[String]) {
    let list: Vec<Value> = values
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(|value| Value::String(value.to_string()))
        .collect();
    if !list.is_empty() {
        row.insert(key.to_string(), Value::Array(list));
    }
}

fn write_line(w: &mut dyn Write, value: &impl serde::Serialize) -> std::io::Result<()> {
    let mut line = json_bytes(value);
    line.push(b'\n');
    w.write_all(&line)?;
    w.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_stops_only_the_run_that_is_still_current() {
        let slot = Mutex::new(None);
        let first = Ctx::background().with_timeout(Duration::from_secs(60));
        let first_id = arm_review(&slot, &first);
        assert!(cancel_running_review(&slot));
        assert_eq!(first.err(), Some(CtxErr::Canceled));

        let second = Ctx::background().with_timeout(Duration::from_secs(60));
        let second_id = arm_review(&slot, &second);
        disarm_review(&slot, first_id);
        assert!(
            second.err().is_none(),
            "an older review must not clear the one that replaced it"
        );
        disarm_review(&slot, second_id);
        assert!(slot.lock().unwrap().is_none());
        assert!(!cancel_running_review(&slot));
    }
}
