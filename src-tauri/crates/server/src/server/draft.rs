//! Fill one agent's tabs from a prompt the user wrote.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use kiki_agentfile as agentfile;
use kiki_console as console;
use kiki_util::{Ctx, CtxErr};

use super::catalog::mcps_from_atlassian;
use super::Server;
use crate::api_error::{ApiResult, OrStatus};
use crate::http::{json_bytes, read_json, write_json, Request, Response};

/// How long a draft may run. The model fills several tabs from one prompt.
const DRAFT_TIMEOUT: Duration = Duration::from_secs(3 * 60);

#[derive(Deserialize, Default)]
#[serde(default)]
struct DraftBody {
    tool: String,
    model: String,
    name: String,
    category: String,
    description: String,
    id: String,
    brief: String,
}

/// `POST /api/agents/draft`. Streams the model's JSON for the agent tabs.
pub(crate) fn draft(server: &Server, req: &Request) -> ApiResult<Response> {
    let body: DraftBody = read_json(req)?;
    let tool = console::parse_tool(&body.tool).or_status(400)?;
    let setup = draft_setup(server, &body).or_status(500)?;
    let instruction = console::draft_instruction(&body.brief, &setup).or_status(400)?;
    let model = console::resolve_model(&server.model_catalog(), tool, body.model.trim()).or_status(400)?;
    let ctx = req.ctx.with_timeout(DRAFT_TIMEOUT);
    let slot = Arc::clone(&server.draft_cancel);
    let id = arm_draft(&slot, &ctx);
    let leave = Arc::clone(&slot);
    let reply = Response::stream(200, "application/x-ndjson", move |w: &mut dyn Write| {
        let _leave = DraftLeave { slot: leave, id };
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

/// `POST /api/agents/draft/cancel`. Stops the AI tool that is filling an agent's tabs.
pub(crate) fn cancel_draft(server: &Server, _req: &Request) -> ApiResult<Response> {
    server.cancel_agent_draft();
    Ok(write_json(200, &json!({ "ok": true })))
}

impl Server {
    /// Stops the running Write with AI request, if there is one. The AI process is killed.
    pub fn cancel_agent_draft(&self) -> bool {
        cancel_running_draft(&self.draft_cancel)
    }
}

/// Remembers `ctx` so a later cancel reaches the process this draft started.
fn arm_draft(slot: &Mutex<Option<(u64, Ctx)>>, ctx: &Ctx) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut guard = slot.lock().unwrap_or_else(|err| err.into_inner());
    if let Some((_, old)) = guard.take() {
        old.cancel();
    }
    *guard = Some((id, ctx.clone()));
    id
}

fn disarm_draft(slot: &Mutex<Option<(u64, Ctx)>>, id: u64) {
    let mut guard = slot.lock().unwrap_or_else(|err| err.into_inner());
    if guard.as_ref().is_some_and(|(current, _)| *current == id) {
        *guard = None;
    }
}

fn cancel_running_draft(slot: &Mutex<Option<(u64, Ctx)>>) -> bool {
    let guard = slot.lock().unwrap_or_else(|err| err.into_inner());
    let Some((_, ctx)) = guard.as_ref() else {
        return false;
    };
    ctx.cancel();
    true
}

/// Drops the run from the cancel slot when the draft stream ends.
struct DraftLeave {
    slot: Arc<Mutex<Option<(u64, Ctx)>>>,
    id: u64,
}

impl Drop for DraftLeave {
    fn drop(&mut self) {
        disarm_draft(&self.slot, self.id);
    }
}

/// The name, category, and description the user entered, plus every id the model may turn on.
fn draft_setup(server: &Server, body: &DraftBody) -> anyhow::Result<String> {
    let snap = server.load()?;
    let dir = server.agent_dir()?;
    let files = agentfile::list(&dir)?;
    let tools = server.enabled_tools()?;
    let atlassian = server.atlassian_setup()?;
    let mcps = mcps_from_atlassian(&atlassian);
    let self_id = body.id.trim();
    let mut out = String::new();
    push_fact(&mut out, "Name", &body.name);
    push_fact(&mut out, "Category", &body.category);
    push_fact(&mut out, "Description", &body.description);
    out.push_str("\nRepositories:\n");
    push_rows(
        &mut out,
        snap.repos
            .iter()
            .filter(|repo| !repo.kind.trim().is_empty())
            .map(|repo| (repo.kind.trim().to_string(), repo.title())),
    );
    out.push_str("\nOther agents:\n");
    let peers: Vec<(String, String)> = files
        .iter()
        .filter(|file| {
            let id = file.id.trim();
            !id.is_empty() && id != self_id
        })
        .map(|file| {
            let name = if file.name.trim().is_empty() {
                file.id.trim()
            } else {
                file.name.trim()
            };
            let about = clip(&file.description, 180);
            let label = if about.is_empty() {
                name.to_string()
            } else {
                format!("{name}. {about}")
            };
            (file.id.trim().to_string(), label)
        })
        .collect();
    push_rows(&mut out, peers.into_iter());
    out.push_str("\nMCP servers:\n");
    push_rows(&mut out, mcps.iter().map(|item| (item.id.clone(), item.name.clone())));
    out.push_str("\nTools:\n");
    push_rows(&mut out, tools.iter().map(|item| (item.id.clone(), item.name.clone())));
    Ok(out)
}

fn push_fact(out: &mut String, label: &str, value: &str) {
    out.push_str(label);
    out.push_str(": ");
    let value = clip(value, 500);
    if value.is_empty() {
        out.push_str("(not set)");
    } else {
        out.push_str(&value);
    }
    out.push('\n');
}

fn push_rows(out: &mut String, rows: impl Iterator<Item = (String, String)>) {
    let mut any = false;
    for (id, name) in rows {
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        any = true;
        out.push_str("- ");
        out.push_str(id);
        out.push_str(": ");
        out.push_str(name.trim());
        out.push('\n');
    }
    if !any {
        out.push_str("(none)\n");
    }
}

/// One line, cut to `max` bytes on a character boundary.
fn clip(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.len() <= max {
        return flat;
    }
    let mut end = max;
    while !flat.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &flat[..end])
}

fn write_line(w: &mut dyn Write, value: &impl serde::Serialize) -> std::io::Result<()> {
    let mut line = json_bytes(value);
    line.push(b'\n');
    w.write_all(&line)?;
    w.flush()
}
