//! The instruction that asks an AI tool to review every agent's setup and the messages between them.

use anyhow::Result;

use crate::error::input_error;

/// The review instruction plus the agent bundle must fit in one CLI prompt.
const MAX_REVIEW_BYTES: usize = 300_000;

const REVIEW_RULES: &str = "\
You are reviewing the agents in KIKI. Each agent is started with a launch prompt. The agent document inside that prompt is built from the fields the user wrote: role, principles, startup behavior, inputs, outputs, the description, the repository notes, the worksWith messages, and the MCP notes. While the agent runs, it sends the messages in worksWith to the other agents named there.

Check three things.
Setup. The name, description, category, prompt, repositories, MCP servers, and tools agree with each other. The prompt's role, principles, startup behavior, inputs, and outputs are clear and do not contradict the description or the repository notes.
Communication. Every worksWith id is an agent in this list. Each message has a condition (when) the sender can observe and content (send) the other agent can carry out. reply is what that agent reports back; leave it empty when no report is needed. maxLoops is the most round trips, and it applies only when reply is set. When one agent's prompt says it waits for another agent, that other agent must be the one that sends the work.
Launch prompt. When an agent starts, KIKI adds sections from this setup around the agent document. Those sections are not fields. Read the text the user wrote in every field. When that text repeats a generated section, or disagrees with it, propose an update that removes the repeated text or resolves the disagreement. Do not copy a generated section into a field. Leave a field unchanged when it only says what the agent does.

KIKI writes these sections from the setup below. The repositories list has each repository's folder, guide files, index (obsidian or codegraph), sparse checkout, and Nx services. launch has the orchestrator, folder root, setup file, and workspace id.

- Identity. The agent id and name. That KIKI started the agent and it must follow the agent document. The folder root, the setup file path, and the workspace id. Each repository worktree. Work only in the listed repositories, and run git and project commands in that repository's worktree. Service names are the Nx projects in that repository.
- Repositories. For each repository the agent uses: its kind, folder, guide files (read them and follow them), the readonly rule when readonly is true (read only; do not create, edit, delete, rename, commit, or push), the sparse checkout folder when one is set, and the selected Nx services with their guide files. The user's repository description is added after that as what the agent does there. That description must not restate the folder, the guide files, the readonly rule, the sparse checkout, or the service list.
- Indexes. When a repository index is obsidian or codegraph, KIKI tells the agent to read the guide files and query that index, and not to set the index up. Do not repeat the index or its commands in a field.
- Agents Coordination. KIKI writes the agent's own id, then each worksWith message as its condition, the content to send, whether the other agent reports back, and the loop limit when reply is set. Role, principles, startup, and repository notes must not restate those messages or name a different recipient, condition, content, or report.
- MCP servers. KIKI lists each server and the board, space, and parent page saved on it. The description should say how the agent uses the server, not repeat the board, space, or parent page.
- Tools. KIKI lists each tool the agent may run. A field should not repeat that the tool is available.
- Startup. When another agent in this list names this agent in worksWith, a task that turns both on tells this agent to wait and do no work until that request arrives. Say so in startup only when the user's text currently says the opposite. Otherwise, a user message is the task, and an empty launch follows the startup behavior and waits. Startup must not contradict that.
- Input check. When the user gives none of the inputs, KIKI tells the agent to ask the user to confirm which inputs to give. Do not repeat that instruction in the role or the startup.
- Questions. KIKI explains how to ask the user with a questions block. Do not repeat that format in a field.
- Placeholders. In the agent document, KIKI replaces \"the `Folder root:` line in the launch prompt\" with the folder root, \"its absolute path is the `Setup file:` line in the launch prompt\" with the setup file path, and `<ws>` with the workspace id. Do not write those paths into the fields.

Change only what is wrong, missing, repeated, or contradictory. Keep the user's meaning, names, ids, and paths. Do not add work the user did not describe. Do not invent an agent, repository, MCP server, or tool. Use only ids listed below. Do not change an agent's id.

Return only a JSON object, with no markdown fence. Escape quotes and newlines inside every string. Keep a changed field short, and do not paste a whole prompt or a guide file into a string. Include an agent only when something should change. Omit a key to keep the current value. When you include inputs, outputs, repos, worksWith, mcps, or tools, that array is the full list that should remain. On an item that already exists, omit a field to keep it; an empty string clears it.

{
  \"summary\": \"one or two sentences\",
  \"agents\": [
    {
      \"id\": \"agent id\",
      \"name\": \"string\",
      \"description\": \"string\",
      \"category\": \"string\",
      \"enabled\": true,
      \"tool\": \"cursor\",
      \"model\": \"model id\",
      \"prompt\": {
        \"role\": \"string\",
        \"principles\": \"string\",
        \"startup\": \"string\",
        \"inputs\": [{\"name\": \"\", \"description\": \"\", \"defaultValue\": \"\"}],
        \"outputs\": [{\"name\": \"\", \"description\": \"\"}]
      },
      \"repos\": [{\"kind\": \"\", \"description\": \"\", \"readonly\": false}],
      \"worksWith\": [{\"id\": \"\", \"handoffs\": [{\"when\": \"\", \"send\": \"\", \"reply\": \"\", \"maxLoops\": 0}]}],
      \"mcps\": [{\"id\": \"\", \"description\": \"\"}],
      \"tools\": [{\"id\": \"\"}]
    }
  ]
}

When nothing should change, return {\"summary\": \"\", \"agents\": []}.";

/// The instruction sent to the CLI. `bundle` is the JSON document of the setup and the agents.
pub fn review_instruction(bundle: &str) -> Result<String> {
    let bundle = bundle.trim();
    if bundle.is_empty() {
        return Err(input_error("No agents to review."));
    }
    let mut prompt = String::from(REVIEW_RULES);
    prompt.push_str("\n\nSetup:\n");
    prompt.push_str(bundle);
    if prompt.len() > MAX_REVIEW_BYTES {
        return Err(input_error("The agents are too long to review."));
    }
    Ok(prompt)
}
