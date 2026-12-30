//! Fills each selected agent's inputs from a task description.
//!
//! The AI tool chosen for Generate text writes a value for every input. The task is not saved here.
//! The user confirms the values, and the next save stores them on the task.

use anyhow::Result;
use kiki_console as console;
use kiki_util::Ctx;
use serde::Serialize;
use serde_json::Value;

use crate::api_error::ApiError;
use crate::Server;

/// One agent whose inputs were filled from the task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FilledAgent {
    #[serde(rename = "agentId")]
    pub agent_id: String,
    pub title: String,
    pub inputs: Vec<FilledInput>,
}

/// One input and the value the AI tool wrote for this task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FilledInput {
    pub name: String,
    pub detail: String,
    #[serde(rename = "default")]
    pub default_value: String,
    pub value: String,
}

struct Listed {
    id: String,
    title: String,
    inputs: Vec<FilledInput>,
}

const VALUE_LIMIT: usize = 4000;

impl Server {
    /// Asks Generate text to fill the inputs of `agent_ids` from the task name and description.
    /// An agent with no inputs is left out. An empty description returns no agents and does not call the tool.
    pub(crate) fn fill_task_inputs(
        &self,
        ctx: &Ctx,
        name: &str,
        description: &str,
        agent_ids: &[String],
    ) -> Result<Vec<FilledAgent>> {
        let name = name.trim();
        let description = description.trim();
        if name.is_empty() {
            return Err(input_error("Enter a task name."));
        }
        if description.is_empty() || agent_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut listed = self.listed_inputs(agent_ids)?;
        if listed.is_empty() {
            return Ok(Vec::new());
        }
        let instruction = input_instruction(name, description, &listed);
        if instruction.len() > 200_000 {
            return Err(input_error("Text is too long to generate."));
        }
        let (tool, model) = self.input_choice()?;
        let mut reply = String::new();
        console::generate_blocks(ctx, tool, &model, &instruction, &mut |event| {
            if event.r#type == "done" {
                reply = event.text;
            }
            Ok(())
        })?;
        if reply.trim().is_empty() {
            return Err(input_error("The AI tool returned no inputs."));
        }
        apply_input_reply(&mut listed, &reply);
        Ok(listed
            .into_iter()
            .map(|agent| FilledAgent {
                agent_id: agent.id,
                title: agent.title,
                inputs: agent.inputs,
            })
            .collect())
    }

    /// The named inputs of each agent file, in the order `agent_ids` gives them.
    fn listed_inputs(&self, agent_ids: &[String]) -> Result<Vec<Listed>> {
        let dir = self.agent_dir()?;
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for raw in agent_ids {
            let id = raw.trim();
            if id.is_empty() || !seen.insert(id.to_string()) {
                continue;
            }
            let Some(file) = kiki_agentfile::find(&dir, id)? else {
                continue;
            };
            let inputs = named_inputs(&file.prompt);
            if inputs.is_empty() {
                continue;
            }
            let id = file.id;
            let title = file.name.trim();
            out.push(Listed {
                id: id.clone(),
                title: if title.is_empty() { id } else { title.to_string() },
                inputs,
            });
        }
        Ok(out)
    }
}

fn named_inputs(prompt: &str) -> Vec<FilledInput> {
    crate::templates::section_json(prompt, "input")
        .into_iter()
        .filter_map(|item| filled_input(&item))
        .collect()
}

fn filled_input(item: &Value) -> Option<FilledInput> {
    let name = text_field(item, "name");
    if name.is_empty() {
        return None;
    }
    Some(FilledInput {
        name,
        detail: text_field(item, "detail"),
        default_value: text_field(item, "default"),
        value: String::new(),
    })
}

fn text_field(item: &Value, key: &str) -> String {
    item.get(key).and_then(Value::as_str).unwrap_or("").trim().to_string()
}

/// The instruction sent to Generate text. The reply is read by [`apply_input_reply`].
fn input_instruction(name: &str, description: &str, agents: &[Listed]) -> String {
    let mut out = String::from(
        "Fill every input of each agent from this task. Return only blocks in this form, with one block per agent, in the same order. Put each heading on its own line:\n\n## agent id\n### Input name: value\n\nUse the task name and description when they give the value. When they do not, suggest a value the user can review. Infer it from the task and from what the input is for. When an input is a later message that does not exist yet, write a short note that says what is still missing. Do not invent a Jira ticket key. Do not add agents or inputs. Do not leave a value empty.\n\n",
    );
    out.push_str("Task name:\n");
    out.push_str(name);
    out.push_str("\n\nTask description:\n");
    out.push_str(description);
    out.push_str("\n\nAgents:\n");
    for agent in agents {
        out.push_str("Agent ");
        out.push_str(&agent.id);
        out.push_str(":\n");
        for input in &agent.inputs {
            out.push_str("- ");
            out.push_str(&input.name);
            if !input.detail.is_empty() {
                out.push_str(": ");
                out.push_str(&input.detail);
            }
            if !input.default_value.is_empty() {
                out.push_str(" (default: ");
                out.push_str(&input.default_value);
                out.push(')');
            }
            out.push('\n');
        }
    }
    out
}

/// Writes each `### Name: value` line onto the matching input. A value on the following line is kept too.
/// A heading glued to an earlier sentence still counts, and an agent title matches as well as its id.
fn apply_input_reply(agents: &mut [Listed], reply: &str) {
    let text = strip_fences(reply);
    let mut agent: Option<usize> = None;
    let mut waiting: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(label) = agent_heading(line) {
            waiting = None;
            agent = find_agent(agents, label);
            continue;
        }
        if let Some(rest) = input_heading(line) {
            waiting = None;
            let (name, value) = split_value(rest);
            if name.is_empty() {
                continue;
            }
            let index = agent.or_else(|| (agents.len() == 1).then_some(0));
            if value.is_empty() {
                waiting = Some(name);
            } else if let Some(index) = index {
                set_named(&mut agents[index], &name, &value);
            }
            continue;
        }
        if let Some(name) = waiting.take() {
            if let Some(index) = agent.or_else(|| (agents.len() == 1).then_some(0)) {
                set_named(&mut agents[index], &name, line);
            }
        }
    }
}

/// `## agent id`, including one glued to the sentence before it.
/// A `###` input heading is not an agent heading.
fn agent_heading(line: &str) -> Option<&str> {
    let rest = if let Some(rest) = line.strip_prefix("## ") {
        rest
    } else {
        let at = line.rfind("## ")?;
        if at == 0 || line.as_bytes().get(at - 1) == Some(&b'#') {
            return None;
        }
        &line[at + 3..]
    };
    let rest = rest.trim();
    if rest.is_empty() || rest.starts_with('#') {
        return None;
    }
    Some(rest)
}

/// `### Input name: value`, including one glued to the sentence before it.
fn input_heading(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("### ").or_else(|| {
        let at = line.rfind("### ")?;
        if at == 0 {
            return None;
        }
        Some(&line[at + 4..])
    })?;
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    Some(rest)
}

fn find_agent(agents: &[Listed], label: &str) -> Option<usize> {
    agents
        .iter()
        .position(|agent| same_label(&agent.id, label) || same_label(&agent.title, label))
}

fn same_label(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
}

fn split_value(rest: &str) -> (String, String) {
    match rest.split_once(':') {
        Some((name, value)) => (name.trim().to_string(), clip(value)),
        None => (rest.trim().to_string(), String::new()),
    }
}

fn set_named(agent: &mut Listed, name: &str, value: &str) {
    let Some(input) = agent.inputs.iter_mut().find(|input| same_label(&input.name, name)) else {
        return;
    };
    input.value = clip(value);
}

fn clip(value: &str) -> String {
    let value = value.trim();
    if value.len() <= VALUE_LIMIT {
        return value.to_string();
    }
    let mut end = VALUE_LIMIT;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].trim().to_string()
}

fn strip_fences(text: &str) -> String {
    let trimmed = text.trim();
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed.to_string();
    };
    let rest = rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let rest = rest.trim_start_matches(['\r', '\n']);
    rest.trim_end_matches('`').trim().to_string()
}

fn input_error(message: &str) -> anyhow::Error {
    anyhow::Error::new(console::InputError {
        message: message.to_string(),
    })
}

/// A missing tool or a bad request is 400. A failure while the tool runs is 500.
pub(crate) fn fill_error(err: &anyhow::Error) -> ApiError {
    let status = if err
        .chain()
        .any(|cause| cause.downcast_ref::<console::InputError>().is_some())
    {
        400
    } else {
        500
    };
    ApiError::from_anyhow(status, err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Listed> {
        vec![Listed {
            id: "backend_runner".into(),
            title: "Senior Backend Developer".into(),
            inputs: vec![
                FilledInput {
                    name: "Parent ticket".into(),
                    detail: "A Jira parent ticket.".into(),
                    default_value: String::new(),
                    value: String::new(),
                },
                FilledInput {
                    name: "Review result".into(),
                    detail: "A message from the reviewer.".into(),
                    default_value: String::new(),
                    value: String::new(),
                },
            ],
        }]
    }

    #[test]
    fn the_instruction_names_the_task_and_each_input() {
        let text = input_instruction("Show invoices", "List invoices for a customer.", &sample());
        assert!(text.contains("Task name:\nShow invoices"), "{text}");
        assert!(text.contains("List invoices for a customer."), "{text}");
        assert!(text.contains("Agent backend_runner:"), "{text}");
        assert!(text.contains("- Parent ticket: A Jira parent ticket."), "{text}");
        assert!(text.contains("suggest a value the user can review"), "{text}");
        assert!(text.contains("Do not invent a Jira ticket key"), "{text}");
        assert!(text.contains("Do not leave a value empty"), "{text}");
    }

    #[test]
    fn a_heading_glued_to_a_preamble_still_fills_the_input() {
        let mut agents = sample();
        apply_input_reply(
            &mut agents,
            "I'll read the skill first.## backend_runner\n### Parent ticket: BREAD-12\n### Review result: Looks good.",
        );
        assert_eq!(agents[0].inputs[0].value, "BREAD-12");
        assert_eq!(agents[0].inputs[1].value, "Looks good.");
    }

    #[test]
    fn an_agent_title_matches_the_heading() {
        let mut agents = sample();
        apply_input_reply(&mut agents, "## Senior Backend Developer\n### parent ticket: BREAD-3\n");
        assert_eq!(agents[0].inputs[0].value, "BREAD-3");
    }

    #[test]
    fn a_reply_fills_the_named_input_and_leaves_the_other_empty() {
        let mut agents = sample();
        apply_input_reply(
            &mut agents,
            "```\n## backend_runner\n### Parent ticket: BREAD-12\n### Review result:\n```",
        );
        assert_eq!(agents[0].inputs[0].value, "BREAD-12");
        assert_eq!(agents[0].inputs[1].value, "");
    }

    #[test]
    fn a_value_on_the_next_line_is_kept() {
        let mut agents = sample();
        apply_input_reply(
            &mut agents,
            "## backend_runner\n### Parent ticket:\nBREAD-9\n### Review result:\n",
        );
        assert_eq!(agents[0].inputs[0].value, "BREAD-9");
        assert_eq!(agents[0].inputs[1].value, "");
    }
}
