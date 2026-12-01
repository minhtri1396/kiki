//! The instruction that asks an AI tool to fill one agent's tabs from a prompt the user wrote.

use anyhow::Result;

use crate::error::input_error;

/// The draft instruction plus the setup the user can choose from must fit in one CLI prompt.
const MAX_DRAFT_BYTES: usize = 200_000;

const DRAFT_RULES: &str = "\
You are filling the tabs of one agent in KIKI from a prompt the user wrote. The user already entered the AI tool, model, name, category, and description. Do not return those.

Fill only these tabs.
Prompt. role is who the agent is and what it produces. principles are the rules it follows on every task. startup is what it does before the user has given a task. inputs are things the user can give: required means the agent asks when a task leaves that input out, and otherwise defaultValue is used. outputs are what the agent reports when the work is done.
Repositories. Each kind must be one listed below. description is what the agent does in that repository. Do not restate its folder, guide files, or index. readonly true means the agent may read that repository and must not change it.
Agents Coordination. Each id must be another agent listed below. Every message needs when, a condition this agent can observe, and send, the content it sends. reply is what the other agent reports back. Leave reply empty when no report is needed. maxLoops is the most round trips, from 1 to 20, and only when reply is set. Otherwise maxLoops is 0.
Connections. mcps are MCP servers listed below. description says how the agent uses that server. tools are tools listed below. A tool entry is only its id.

Write every field in English. Base the fields on the user's prompt. Do exactly what the user described. Do not add work the user did not describe. Do not invent a repository, agent, MCP server, or tool. Use only ids listed below. When the prompt does not ask for a tab, or nothing listed fits, return an empty list for that tab. Still return the prompt fields.

Return only a JSON object, with no markdown fence.

{
  \"prompt\": {
    \"role\": \"\",
    \"principles\": \"\",
    \"startup\": \"\",
    \"inputs\": [{\"name\": \"\", \"description\": \"\", \"defaultValue\": \"\", \"required\": false}],
    \"outputs\": [{\"name\": \"\", \"description\": \"\"}]
  },
  \"repos\": [{\"kind\": \"\", \"description\": \"\", \"readonly\": false}],
  \"worksWith\": [{\"id\": \"\", \"handoffs\": [{\"when\": \"\", \"send\": \"\", \"reply\": \"\", \"maxLoops\": 0}]}],
  \"mcps\": [{\"id\": \"\", \"description\": \"\"}],
  \"tools\": [{\"id\": \"\"}]
}";

/// The instruction sent to the CLI. `brief` is the user's prompt. `setup` is the name, category,
/// description, and the repositories, agents, MCP servers, and tools the model may name.
pub fn draft_instruction(brief: &str, setup: &str) -> Result<String> {
    let brief = brief.trim();
    if brief.is_empty() {
        return Err(input_error("Enter a prompt first."));
    }
    let mut prompt = String::from(DRAFT_RULES);
    prompt.push_str("\n\nThis agent:\n");
    let setup = setup.trim();
    if !setup.is_empty() {
        prompt.push_str(setup);
        prompt.push('\n');
    }
    prompt.push_str("\nPrompt:\n");
    prompt.push_str(brief);
    if prompt.len() > MAX_DRAFT_BYTES {
        return Err(input_error("The prompt is too long to write."));
    }
    Ok(prompt)
}
