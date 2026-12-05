//! Polling Orca: what each open terminal shows becomes the run status, transcript and question in the store.

use std::collections::HashMap;
use std::time::Duration;

use anyhow::Result;
use chrono::Utc;
use kiki_orca as orca;
use kiki_store as store;
use kiki_util::Ctx;
use serde_json::Value;

use super::status::{orca_run_status, RunStatus};
use crate::Server;

/// How long one Orca read may take.
const READ_TIMEOUT: Duration = Duration::from_secs(8);

/// What one poll found in an agent's terminal.
struct Observation {
    status: RunStatus,
    text: String,
    ask: orca::Ask,
}

impl Observation {
    fn of(view: &orca::TerminalView, idle: bool, run: &store::TaskRun) -> Observation {
        let (text, ask) = orca::transcript(&view.log);
        let mut status = orca_run_status(&view.status, idle, &run.started_at, Utc::now());
        if idle && !text.trim().is_empty() && view.status == "running" {
            status = RunStatus::Idle;
        }
        Observation { status, text, ask }
    }

    fn has_question(&self) -> bool {
        !self.ask.prompt.trim().is_empty() || !self.ask.questions.is_empty()
    }

    /// An agent that left a result or a question has nothing more to do until the user answers.
    fn waits_for_user(&self) -> bool {
        self.has_question() || !self.ask.result.trim().is_empty()
    }
}

/// What a waiting agent shows the user: the question or the result it left.
struct Pending {
    phase: store::RunPhase,
    prompt: String,
    options: Vec<String>,
    questions: Vec<store::AskQuestion>,
    result: String,
}

fn stored_questions(ask: &orca::Ask) -> Vec<store::AskQuestion> {
    ask.questions
        .iter()
        .map(|question| store::AskQuestion {
            prompt: question.prompt.clone(),
            detail: question.detail.clone(),
            options: question.options.clone(),
            suggestion: question.suggestion.clone(),
            multi: question.multi,
            optional: question.optional,
            fields: question.fields,
        })
        .collect()
}

impl Server {
    /// Reads every open terminal and returns the tasks that changed, each once, in the order of their first run.
    pub(crate) fn sync_task_runs(&self, ctx: &Ctx) -> Result<Vec<store::Task>> {
        let mut order: Vec<String> = Vec::new();
        let mut latest: HashMap<String, store::Task> = HashMap::new();
        for run in &self.store.open_runs()? {
            if ctx.err().is_some() {
                break;
            }
            let Some(task) = self.refresh_run(ctx, run) else {
                continue;
            };
            if !latest.contains_key(&task.id) {
                order.push(task.id.clone());
            }
            latest.insert(task.id.clone(), task);
        }
        Ok(order.into_iter().filter_map(|id| latest.remove(&id)).collect())
    }

    /// Records one terminal. A terminal that cannot be read, or a task that cannot be stored, is skipped.
    fn refresh_run(&self, ctx: &Ctx, run: &store::TaskRun) -> Option<store::Task> {
        let view = self
            .orca
            .read_terminal(&ctx.with_timeout(READ_TIMEOUT), &run.terminal)
            .ok()?;
        let idle = view.status == "running"
            && self
                .orca
                .terminal_idle(&ctx.with_timeout(READ_TIMEOUT), &run.terminal)
                .unwrap_or(false);
        let mut seen = Observation::of(&view, idle, run);
        if !seen.waits_for_user() && screen_is_waiting(&view.log) {
            if let Some(message) = self.folded_reply(&run.task_id, &run.agent_id) {
                let (_, recovered) = orca::transcript(&message);
                if !recovered.questions.is_empty() || !recovered.result.trim().is_empty() {
                    seen.ask = recovered;
                }
            }
        }
        let asked = stored_questions(&seen.ask);
        let pending = match seen.status.phase(seen.waits_for_user()) {
            Some(phase) => Pending {
                phase,
                prompt: seen.ask.prompt.clone(),
                options: seen.ask.options.clone(),
                questions: asked,
                result: seen.ask.result.clone(),
            },
            None => self.current_phase(run)?,
        };
        let update = store::RunUpdate::new(&run.task_id, &run.agent_id, seen.status.as_str(), pending.phase)
            .log(&seen.text)
            .ask(&pending.prompt, &pending.options)
            .questions(&pending.questions)
            .result(&pending.result);
        self.store.record_task_run(&update).ok()
    }

    /// Records a questions block or a result the agent sent in its reply, when the terminal screen
    /// has folded that block into the input box.
    pub(crate) fn note_agent_reply(&self, agent: &str, task: &str, event: &str, input: &[u8]) {
        let event = event.trim().to_ascii_lowercase();
        if event != "afteragentresponse" && event != "stop" {
            return;
        }
        let task = task.trim();
        let agent = agent.trim();
        if task.is_empty() || agent.is_empty() {
            return;
        }
        let Some(message) = reply_text(input) else {
            return;
        };
        let (_, ask) = orca::transcript(&message);
        if ask.questions.is_empty() && ask.prompt.trim().is_empty() && ask.result.trim().is_empty() {
            return;
        }
        let questions = stored_questions(&ask);
        let _ = self.store.record_task_run(
            &store::RunUpdate::new(task, agent, "idle", store::RunPhase::Review)
                .ask(&ask.prompt, &ask.options)
                .questions(&questions)
                .result(&ask.result),
        );
    }

    /// The assistant reply Orca kept for this agent, when the rendered screen folded the questions block.
    fn folded_reply(&self, task_id: &str, agent_id: &str) -> Option<String> {
        let path = assistant_status_path()?;
        let worktrees = self.store.task_worktrees(task_id).unwrap_or_default();
        assistant_reply(&path, agent_id, &worktrees)
    }

    /// The phase and question that leave the agent as it is, for a terminal whose status Orca could not tell.
    /// The store always takes a phase: an agent waiting for review (or completed) keeps its question, any
    /// other agent is working.
    fn current_phase(&self, run: &store::TaskRun) -> Option<Pending> {
        let task = self.store.task(&run.task_id).ok()?;
        let waiting = task
            .agents
            .iter()
            .find(|agent| agent.agent_id == run.agent_id)
            .is_some_and(|agent| matches!(agent.status, store::AgentStatus::Review | store::AgentStatus::Completed));
        if !waiting {
            return Some(Pending {
                phase: store::RunPhase::Doing,
                prompt: String::new(),
                options: Vec::new(),
                questions: Vec::new(),
                result: String::new(),
            });
        }
        let current = task.runs.iter().find(|stored| stored.agent_id == run.agent_id)?;
        Some(Pending {
            phase: store::RunPhase::Review,
            prompt: current.ask_prompt.clone(),
            options: current.ask_options.clone(),
            questions: current.ask_questions.clone(),
            result: current.result.clone(),
        })
    }
}

/// The rendered screen is offering the suggested answer, so the agent is waiting even when the
/// questions block itself was folded out of the frame.
fn screen_is_waiting(log: &str) -> bool {
    log.to_lowercase().contains("accept suggestion")
}

/// The assistant text of a hook payload. Empty when the payload has none.
fn reply_text(input: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(input).ok()?;
    let text = ["lastAssistantMessage", "last_assistant_message"]
        .iter()
        .find_map(|key| value.get(*key).and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Orca's record of the last assistant reply for each running agent.
fn assistant_status_path() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME")?;
    let home = std::path::PathBuf::from(home);
    let candidates = [
        home.join("Library/Application Support/orca/agent-hooks/last-status.json"),
        home.join(".local/share/orca/agent-hooks/last-status.json"),
    ];
    candidates.into_iter().find(|path| path.is_file())
}

/// The newest assistant reply in `path` for `agent_id`. Saved worktree ids limit the match to those
/// worktrees. With no saved id, the newest reply for the agent is used.
pub(super) fn assistant_reply(path: &std::path::Path, agent_id: &str, worktrees: &[String]) -> Option<String> {
    let agent_id = agent_id.trim();
    if agent_id.is_empty() {
        return None;
    }
    let raw = std::fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&raw).ok()?;
    let entries = value.get("entries")?.as_object()?;
    let needle = format!("You are {agent_id} (");
    let saved: Vec<&str> = worktrees
        .iter()
        .map(|id| id.trim())
        .filter(|id| !id.is_empty())
        .collect();
    let mut found: Vec<(i64, bool, String)> = Vec::new();
    for entry in entries.values() {
        let prompt = entry.pointer("/payload/prompt").and_then(Value::as_str).unwrap_or("");
        if !prompt.contains(&needle) {
            continue;
        }
        let message = entry
            .pointer("/payload/lastAssistantMessage")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if message.is_empty() {
            continue;
        }
        let worktree = entry.get("worktreeId").and_then(Value::as_str).unwrap_or("");
        let owned = saved.iter().any(|id| worktree.contains(id));
        let stamp = entry.get("receivedAt").and_then(Value::as_i64).unwrap_or(0);
        found.push((stamp, owned, message.to_string()));
    }
    let owned: Vec<_> = found.iter().filter(|(_, owned, _)| *owned).collect();
    let pool: Vec<&(i64, bool, String)> = if !owned.is_empty() {
        owned
    } else if saved.is_empty() {
        found.iter().collect()
    } else {
        Vec::new()
    };
    pool.into_iter()
        .max_by_key(|(stamp, _, _)| *stamp)
        .map(|(_, _, message)| message.clone())
}
