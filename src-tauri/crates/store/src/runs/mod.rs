//! Orca terminals for a task, one per agent. `Store` methods (facade) over [`repo::RunRepo`] and
//! [`TaskRepo`], with the status changes decided by the [`AgentStatus`] state machine.

mod repo;

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub(crate) use repo::RunRepo;

use crate::store::{now, Store};
use crate::tasks::{AgentStatus, ErrTaskNotFound, RunPhase, Task, TaskError, TaskRepo};

/// One question the agent sent in a questions block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AskQuestion {
    pub prompt: String,
    pub detail: String,
    pub options: Vec<String>,
    /// An answer the agent suggests. Empty when it has none. For a multi question it lists
    /// the suggested options, separated by `;`.
    pub suggestion: String,
    /// The user may choose any number of the options, or none.
    pub multi: bool,
    /// The user may leave the typed answer empty.
    pub optional: bool,
    /// Each option is a field name with its own box. The user fills the ones they want.
    pub fields: bool,
}

/// One turn between the user and an agent.
///
/// `working` is still reasoning and shows `output`. `ask` and `done` have finished reasoning and
/// show the question, the result, or the agent's reply instead of the output.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunSection {
    pub user: String,
    /// `working`, `ask`, or `done`.
    pub state: String,
    pub output: String,
    #[serde(rename = "askPrompt")]
    pub ask_prompt: String,
    #[serde(rename = "askOptions")]
    pub ask_options: Vec<String>,
    #[serde(rename = "askQuestions")]
    pub ask_questions: Vec<AskQuestion>,
    pub result: String,
    /// What the agent said when the turn finished without a question and without a result block.
    pub reply: String,
}

/// TaskRun is one agent's Orca terminal for a task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TaskRun {
    #[serde(skip)]
    pub task_id: String,
    #[serde(rename = "agentId")]
    pub agent_id: String,
    pub terminal: String,
    pub status: String,
    pub log: String,
    #[serde(rename = "askPrompt")]
    pub ask_prompt: String,
    #[serde(rename = "askOptions")]
    pub ask_options: Vec<String>,
    /// Questions from a questions block. Empty `options` means the user types an answer.
    #[serde(rename = "askQuestions")]
    pub ask_questions: Vec<AskQuestion>,
    #[serde(rename = "startedAt")]
    pub started_at: String,
    #[serde(rename = "updatedAt")]
    pub updated_at: String,
    /// The summary the agent wrote when it finished its work. Empty until it has finished.
    pub result: String,
    /// The turns of this run, oldest first. The last one is the turn the agent is on now.
    pub sections: Vec<RunSection>,
}

/// What one Orca poll found for an agent's terminal. Build it with [`RunUpdate::new`] and add the
/// transcript and the question the agent is waiting on with [`log`](RunUpdate::log) and
/// [`ask`](RunUpdate::ask).
#[derive(Debug, Clone, Copy)]
pub struct RunUpdate<'a> {
    pub task_id: &'a str,
    pub agent_id: &'a str,
    /// The Orca terminal status: `running`, `idle` or `exited`.
    pub status: &'a str,
    pub log: &'a str,
    pub phase: RunPhase,
    pub ask_prompt: &'a str,
    pub ask_options: &'a [String],
    pub ask_questions: &'a [AskQuestion],
    pub result: &'a str,
}

impl<'a> RunUpdate<'a> {
    pub fn new(task_id: &'a str, agent_id: &'a str, status: &'a str, phase: RunPhase) -> RunUpdate<'a> {
        RunUpdate {
            task_id,
            agent_id,
            status,
            log: "",
            phase,
            ask_prompt: "",
            ask_options: &[],
            ask_questions: &[],
            result: "",
        }
    }

    /// The terminal transcript.
    pub fn log(mut self, log: &'a str) -> RunUpdate<'a> {
        self.log = log;
        self
    }

    /// The question the agent is waiting on and its answer options. Ignored while the phase is `Doing`.
    pub fn ask(mut self, prompt: &'a str, options: &'a [String]) -> RunUpdate<'a> {
        self.ask_prompt = prompt;
        self.ask_options = options;
        self
    }

    /// The questions block the agent is waiting on. Ignored while the phase is `Doing`.
    pub fn questions(mut self, questions: &'a [AskQuestion]) -> RunUpdate<'a> {
        self.ask_questions = questions;
        self
    }

    /// The summary of the finished work. Ignored while the phase is `Doing`.
    pub fn result(mut self, result: &'a str) -> RunUpdate<'a> {
        self.result = result;
        self
    }
}

impl Store {
    /// SaveTaskRun records the Orca terminal for one agent on a task.
    /// A new start replaces the previous terminal and log.
    pub fn save_task_run(&self, task_id: &str, agent_id: &str, terminal: &str) -> Result<()> {
        let agent_id = agent_id.trim();
        let terminal = terminal.trim();
        if task_id.is_empty() || agent_id.is_empty() || terminal.is_empty() {
            return Err(TaskError::new("Orca did not return a terminal for the agent.").into());
        }
        self.with_db(|db| {
            let tasks = TaskRepo::new(db);
            if !tasks.exists(task_id)? {
                return Err(ErrTaskNotFound.into());
            }
            RunRepo::new(db).start(task_id, agent_id, terminal, &now())?;
            if let Some(status) = tasks.agent_status(task_id, agent_id)? {
                tasks.set_agent_status(task_id, agent_id, status.start())?;
            }
            tasks.mark_started(task_id)?;
            tasks.sync_column(task_id)
        })
    }

    /// OpenRuns returns terminals that have not exited, oldest task first.
    pub fn open_runs(&self) -> Result<Vec<TaskRun>> {
        self.with_db(|db| RunRepo::new(db).open())
    }

    /// RecordTaskRun stores the latest Orca status, transcript, and question for one agent.
    /// The phase is Doing or Review. Completed stays Completed until the user approves.
    pub fn record_task_run(&self, update: &RunUpdate<'_>) -> Result<Task> {
        let agent_id = update.agent_id.trim();
        let status = update.status.trim();
        if update.task_id.is_empty() || agent_id.is_empty() || status.is_empty() {
            return Err(TaskError::new("Orca did not return a terminal for the agent.").into());
        }
        let (ask_prompt, ask_options, ask_questions, result) = if update.phase == RunPhase::Doing {
            ("", &[][..], &[][..], "")
        } else {
            (
                update.ask_prompt,
                update.ask_options,
                update.ask_questions,
                update.result,
            )
        };
        let task_id = update.task_id;
        self.with_db(|db| {
            let runs = RunRepo::new(db);
            let tasks = TaskRepo::new(db);
            runs.update_log(task_id, agent_id, status, update.log, &now())?;
            runs.set_question(task_id, agent_id, ask_prompt, ask_options, ask_questions)?;
            runs.set_result(task_id, agent_id, result)?;
            let current = runs.one(task_id, agent_id)?;
            let mut sections = current.sections;
            fold_section(
                &mut sections,
                update.phase,
                &current.log,
                &current.ask_prompt,
                &current.ask_options,
                &current.ask_questions,
                &current.result,
            );
            runs.set_sections(task_id, agent_id, &sections)?;
            if let Some(current) = tasks.agent_status(task_id, agent_id)? {
                let next = current.on_run_update(update.phase);
                if next != current {
                    tasks.set_agent_status(task_id, agent_id, next)?;
                }
            }
            tasks.sync_column(task_id)?;
            tasks.get(task_id)
        })
    }

    /// Opens the first turn of a run with the user's launch note. A note on a turn that is already
    /// working fills that turn when it has no user text yet.
    pub fn open_run_turn(&self, task_id: &str, agent_id: &str, user: &str) -> Result<()> {
        let agent_id = agent_id.trim();
        if task_id.is_empty() || agent_id.is_empty() {
            return Ok(());
        }
        let user = clip_text(user, 4000);
        self.with_db(|db| {
            let runs = RunRepo::new(db);
            let mut sections = runs.one(task_id, agent_id)?.sections;
            begin_turn(&mut sections, &user);
            runs.set_sections(task_id, agent_id, &sections)
        })
    }

    /// ResumeAgent sends an agent that is waiting for review back to work.
    /// `user` is the reply that opens the next turn. The turn the agent just finished stays in `sections`.
    pub fn resume_agent(&self, task_id: &str, agent_id: &str, user: &str) -> Result<Task> {
        let user = clip_text(user, 4000);
        self.transition(task_id, agent_id, AgentStatus::resume, |db| {
            let runs = RunRepo::new(db);
            let agent_id = agent_id.trim();
            let current = runs.one(task_id, agent_id)?;
            let mut sections = if current.sections.is_empty() {
                section_from_current(&current).into_iter().collect()
            } else {
                current.sections
            };
            begin_turn(&mut sections, &user);
            runs.mark_running(task_id, agent_id, &now())?;
            runs.set_sections(task_id, agent_id, &sections)
        })
    }

    /// ApproveAgent marks a waiting agent completed. The user is the only one who can do this.
    pub fn approve_agent(&self, task_id: &str, agent_id: &str) -> Result<Task> {
        self.transition(task_id, agent_id, AgentStatus::approve, |_| Ok(()))
    }

    /// Applies a user-driven status change to one agent, runs `after` for the side effects on its run,
    /// then moves the card. An agent that is not on the task fails the same way as one in the wrong state.
    fn transition(
        &self,
        task_id: &str,
        agent_id: &str,
        change: fn(AgentStatus) -> Result<AgentStatus, TaskError>,
        after: impl FnOnce(&rusqlite::Connection) -> Result<()>,
    ) -> Result<Task> {
        let agent_id = agent_id.trim();
        self.with_db(|db| {
            let tasks = TaskRepo::new(db);
            let current = tasks.agent_status(task_id, agent_id)?.unwrap_or(AgentStatus::Pending);
            let next = change(current)?;
            tasks.set_agent_status(task_id, agent_id, next)?;
            after(db)?;
            tasks.sync_column(task_id)?;
            tasks.get(task_id)
        })
    }
}

const SECTION_LIMIT: usize = 40;

fn clip_text(text: &str, max: usize) -> String {
    let text = text.trim();
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max {
        return text.to_string();
    }
    chars[..max].iter().collect()
}

/// Starts a working turn. A turn that is already working keeps its place and takes `user` when it had none.
fn begin_turn(sections: &mut Vec<RunSection>, user: &str) {
    if let Some(section) = sections.last_mut().filter(|section| section.state == "working") {
        if section.user.trim().is_empty() && !user.is_empty() {
            section.user = user.to_string();
        }
        return;
    }
    sections.push(RunSection {
        user: user.to_string(),
        state: "working".into(),
        ..Default::default()
    });
    trim_sections(sections);
}

/// The current question or result, for a run saved before turns were stored.
fn section_from_current(run: &TaskRun) -> Option<RunSection> {
    let asking = !run.ask_prompt.trim().is_empty() || !run.ask_questions.is_empty();
    let reply = if asking || !run.result.trim().is_empty() {
        String::new()
    } else {
        spoken_answer(&run.log, "")
    };
    if !asking && run.result.trim().is_empty() && reply.is_empty() {
        return None;
    }
    Some(RunSection {
        state: if asking { "ask" } else { "done" }.into(),
        ask_prompt: run.ask_prompt.clone(),
        ask_options: run.ask_options.clone(),
        ask_questions: run.ask_questions.clone(),
        result: run.result.clone(),
        reply,
        ..Default::default()
    })
}

/// Folds the latest poll into the open turn. A working turn shows the transcript. A finished turn
/// shows the question, the result, or the agent's reply, and drops the transcript.
fn fold_section(
    sections: &mut Vec<RunSection>,
    phase: RunPhase,
    log: &str,
    prompt: &str,
    options: &[String],
    questions: &[AskQuestion],
    result: &str,
) {
    if phase == RunPhase::Doing {
        if let Some(section) = sections.last_mut().filter(|section| section.state == "working") {
            section.output = log.to_string();
            return;
        }
        sections.push(RunSection {
            state: "working".into(),
            output: log.to_string(),
            ..Default::default()
        });
        trim_sections(sections);
        return;
    }
    let asking = !prompt.trim().is_empty() || !questions.is_empty();
    let state = if asking { "ask" } else { "done" };
    let apply = |section: &mut RunSection| {
        section.state = state.to_string();
        section.output.clear();
        section.ask_prompt = prompt.trim().to_string();
        section.ask_options = options.to_vec();
        section.ask_questions = questions.to_vec();
        section.result = result.trim().to_string();
        section.reply = if asking || !result.trim().is_empty() {
            String::new()
        } else {
            spoken_answer(log, &section.user)
        };
    };
    if let Some(section) = sections.last_mut() {
        if section.state == "working" {
            apply(section);
            return;
        }
        // The same turn is polled again. An empty poll does not wipe a question or a result already saved.
        if asking || !result.trim().is_empty() {
            apply(section);
            return;
        }
        let reply = spoken_answer(log, &section.user);
        if !reply.is_empty() {
            section.state = "done".into();
            section.output.clear();
            section.reply = reply;
        }
        return;
    }
    let mut section = RunSection::default();
    apply(&mut section);
    sections.push(section);
}

/// The agent's reply in a transcript: the lines after the last `Thought for` marker, without the
/// user's own text echoed back by the terminal.
fn spoken_answer(log: &str, user: &str) -> String {
    let log = log.trim();
    let body = match log.strip_prefix("Thinking\n") {
        Some(rest) => rest.split_once("\n\n").map(|(_, answer)| answer).unwrap_or(""),
        None => log,
    };
    let echoed: Vec<&str> = user.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let mut lines: Vec<&str> = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if thought_marker(line) {
            lines.clear();
            continue;
        }
        if echoed.contains(&line) {
            continue;
        }
        lines.push(line);
    }
    clip_text(&lines.join("\n"), 4000)
}

/// `Thought for 6.1s`, including a marker the terminal draws in front of it.
fn thought_marker(line: &str) -> bool {
    let rest = line.trim_start_matches(|c: char| !c.is_alphanumeric());
    let lower = rest.to_lowercase();
    let Some(after) = lower.strip_prefix("thought for ") else {
        return false;
    };
    after.chars().next().is_some_and(|c| c.is_ascii_digit())
}

fn trim_sections(sections: &mut Vec<RunSection>) {
    if sections.len() > SECTION_LIMIT {
        let extra = sections.len() - SECTION_LIMIT;
        sections.drain(0..extra);
    }
}
