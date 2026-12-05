# KIKI

KIKI is a desktop app for setting up and running a team of AI agents on your own repositories.

You describe each agent once: its role, the repositories it may touch, the other agents it works with, and the MCP servers and CLI tools it may use. KIKI turns that setup into a launch prompt, starts the agents on an agent orchestrator, and checks what they do through guardrails. You give the agents work from a task board and follow their progress there.

A new install has no agents and no repositories. The **Templates** tab fills those in. **Tasks**, **Team Sharing**, and **Templates** are always on the bar. **Agents**, **Repositories**, and **Topology** appear when **Usage** in Settings is **Advanced**. The team folder is saved on the **Team Sharing** tab.

## What KIKI does

| Area | What you get |
| --- | --- |
| **Templates** | One setup that creates the agents, repositories, indexes, MCP servers, and tools it lists. You choose each repository folder. **Feature Implementation** is the template KIKI ships. **How agents talk** shows, before you apply a template, what each agent takes, produces, and sends to the others. |
| **Agents** | One markdown file per agent, grouped by category. Each agent has its own AI tool (Cursor, Claude, Codex, or Gemini), model, and prompt. You can add an agent, write one with AI, or delete one. **Review agents** checks the whole team and offers field updates. |
| **Agent to agent** | **Agents Coordination** says which agents an agent works with. Each message has when to send, what to send, what the other agent reports back, and how many back-and-forth loops are allowed. |
| **Agent to repository** | Each agent is given the repositories it may open, a note on what it does there, and an optional read-only flag. Guide files are set on the repository, not on the agent. |
| **MCP Servers** | Set up Atlassian in Settings, or while applying a template. Jira and Confluence can share one email and API token, or each can use its own. Turn Jira, Confluence, or both on for an agent, with a note on how that agent should use it. KIKI adds those servers to the agent's AI tool before a run. |
| **Tools** | CLI tools turned on in Settings: GitHub CLI (chosen per agent) and RTK (applies to every agent). A template can turn GitHub CLI on for the agents it names. |
| **Repositories** | Add, rename, or delete a repository. Clone one through Git, or point KIKI at an existing folder. A code repository can be an Nx monorepo, and you pick which projects the agents work on. Deleting a repository leaves its folder on disk. |
| **Team Sharing** | Share agent and repository setups through one shared folder. You decide how that folder is synchronized between team members' computers (Dropbox, iCloud Drive, a network drive, a git repository, or anything else). KIKI compares, and you choose which agents and repositories to copy. |
| **Indexes** | CodeGraph or Obsidian for a repository. A template sets the index and starts setup. Agents query the index first, so they read less code and spend fewer tokens. |
| **RTK** | Turns on [RTK](https://github.com/rtk-ai/rtk) for Cursor, Claude, Codex, and Gemini. RTK rewrites shell commands so their output is shorter, which cuts input tokens. |
| **Tasks** | Create tasks, group them under a group (a Jira epic when Jira is on), pick the agents and the AI tool for that start, and send them to the orchestrator. An agent also starts the agents it coordinates with; those wait for a request. The board tracks each agent from pending to completed. |
| **Agent Orchestration** | Agents are started and coordinated through Orca (the `orca` CLI). Orca is the orchestrator KIKI ships. |
| **Guardrails** | A hook on each AI tool checks every prompt, command, file, MCP call, and agent call against what that agent was given. It blocks anything else. |
| **Topology** | A map of each agent, the guardrail, MCP servers, tools, repositories, and indexes it may use. In an agent's editor it also has a **Description** view that spells the same setup out in words. |
| **AI usage** | The **Usage** button on the **Agents** tab shows the plan quota that each installed AI tool CLI reports, so you can see how much is left before you start a task. |

## Install and run

### Download a release

A code owner runs the **Release** workflow from the Actions tab on the default branch and enters a version (`0.2.0` or `v0.2.0`). The workflow tags that commit and publishes the [release](https://github.com/minhtri1396/kiki/releases). The same page lists the installers and the source archives, **Source code (zip)** and **Source code (tar.gz)**, for a local build.

| Platform | File |
| --- | --- |
| macOS (Apple Silicon) | `KIKI-<version>-macos.dmg`, or `.zip` with `KIKI.app` |
| Windows (x64) | `KIKI-<version>-windows.exe` (or `.msi`) |
| Linux (x64) | `KIKI-<version>-linux.deb` and `KIKI-<version>-linux.AppImage` |

The macOS and Windows files are not code-signed. On macOS, if the system blocks the app, right-click it and choose Open. On Windows, choose More info, then Run anyway. Run `chmod +x` on the AppImage before opening it.

Then install the command line programs you need (see the table below) and open KIKI.

### Build from source

Requirements:

- A C compiler. On macOS that is the Xcode command line tools (the window uses WebKit, and SQLite is compiled from source). On Linux you also need `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, and `patchelf`.
- [Rust](https://rustup.rs/)
- [Node.js](https://nodejs.org/) with `npm` (it only provides the Tauri CLI)

KIKI is a [Tauri](https://tauri.app/) app. From this directory:

```sh
npm install
npm run build     # builds the bundles in src-tauri/target/release/bundle/ (on macOS: macos/KIKI.app and a .dmg)
npm run dev       # runs the app in development mode
```

KIKI keeps its files next to the app (see "Files next to the binary"). Open `KIKI.app` and it uses the folder that holds it. That folder is the path under the KIKI title. In development the files go next to the debug binary, so set the folder yourself: `KIKI_ROOT=$PWD npm run dev`, or pass `--root` to the binary.

Options of the binary (after `--` when you use `npm run dev -- --`): `--addr` changes the loopback address (default `127.0.0.1:8787`), `--root` sets the folder for KIKI's files, and `--no-open` serves the web UI at that address without a window.

Put these on `PATH` for the features you use:

| Command | Needed for |
| --- | --- |
| `orca` | Starting agents. Orca must be installed and running. |
| `cursor-agent`, `claude`, `codex`, `gemini` | The AI tool of each agent. A tool whose CLI is missing is listed but cannot be chosen. |
| `git` | Cloning repositories. |
| `node`, `npx` | Agents run `npx nx` inside a code repository that is an Nx monorepo. |
| `codegraph` | The CodeGraph index. |
| `obsidian` | The Obsidian index. Needs the Obsidian app 1.12 or newer, with **Settings → General → Command line interface** on. See the [Obsidian CLI](https://obsidian.md/help/cli). |
| `gh` | The GitHub CLI tool. |
| `rtk` | RTK. |

## How to use KIKI

A typical first run, in order.

### 1. Settings

Open Settings with the gear next to the title. Press **Save** to keep Workspace, Agent Orchestration, Generate text, MCP credentials, tools, and guardrails. **Close** discards those unsaved changes. Appearance and Usage apply immediately and stay on this computer. The team folder is saved from the **Team Sharing** tab.

![Settings](assets/screenshots/settings.png)

- **Usage** is **Normal** or **Advanced**. Advanced shows **Agents**, **Repositories**, and **Topology**. Normal keeps **Tasks**, **Team Sharing**, and **Templates**.
- **Appearance** is Light, Dark, or System.
- **Workspace** is a short id: a letter, then letters, digits, `_`, or `-`.
- **Agent Orchestration** is Orca.
- **Generate text** is the AI tool and model used by **Rewrite by AI**. That button rewrites a task name, a task description, a prompt field, a repository note, an Agents Coordination note, an MCP note, or a tool note. **Write with AI** and **Review agents** start from this choice and let you pick another tool and model for that run.

**Guardrails** apply to every agent. Leave them on. KIKI installs the hook into Cursor, Claude, Codex, and Gemini when an agent starts. When a repository has Nx projects selected, a file in another project is blocked.

**MCP Servers**: turn on Atlassian, then enter your email and an [Atlassian API token](https://id.atlassian.com/manage-profile/security/api-tokens). Create the token with scopes. Jira needs `read:jira-work`, `write:jira-work`, and `read:jira-user`. Confluence needs `read:confluence-content.all`, `read:confluence-space.summary`, `write:confluence-content`, `search:confluence`, and `read:confluence-user`. Turn on Jira, Confluence, or both. Jira needs a site URL. Search **Board** and pick the board agents use. Confluence needs a site URL. Search **Space**, then **Parent page**. An agent uses these unless that agent picks another board, space, or parent page on its Connections tab. **Use a separate email and API token** gives that product its own credentials. A token you leave blank keeps the saved one. The eye next to the token shows or hides it. A template can fill the same email, token, and site URLs.

![MCP Servers](assets/screenshots/settings-mcp.png)

**Tools**: turn on GitHub CLI and RTK. GitHub CLI is chosen per agent. RTK applies to every agent while it is on. Starting an agent adds the RTK hook to that agent's AI tool when it is missing. Turning RTK off removes the hook from Cursor, Claude, Codex, and Gemini.

![Tools](assets/screenshots/settings-tools.png)

### 2. Templates

Open the **Templates** tab. A template creates the agents, repositories, indexes, MCP servers, and tools it lists. You choose each repository folder. An MCP token is asked for only when this computer does not have one saved yet. A template that is already in use shows **In use**, and **Use template** stays disabled.

**Feature Implementation** is the template KIKI ships. It creates the requirement, backend, website, and mobile agents. It points Backend, Website, and Mobile at CodeGraph and Document at Obsidian. It turns on Atlassian for Jira and Confluence, and turns on GitHub CLI for the developers and reviewers. It does not name services. Opening **Repositories**, or pressing **Check services**, reads the Nx projects in each folder. Each repository gets `AGENTS.md` as a guide file.

![Templates](assets/screenshots/templates.png)

Press **How agents talk** on a template to read it first. The dialog lists each agent with what it takes (Input), what it produces (Output), the repositories, MCP servers, and tools it uses, and the messages it sends to other agents. The links at the top jump to each message, such as one agent handing work to another. An agent id in the text opens that agent.

![How agents talk](assets/screenshots/template-talk.png)

Press **Use template**, then for each repository:

- **Folder path** must already exist when **Git URL** is empty. **Browse** picks a folder.
- A **Git URL** clones into **Folder path**. Leave **Folder path** empty and KIKI creates the folder next to the app (`docs` for Document, otherwise the repository id). The destination must be empty.
- **Folder on git** checks out only that folder, plus files at the repository root. Leave it empty to clone the whole repository. It needs a Git URL.

Then enter the Atlassian email, API token (when none is saved), Jira site URL, and Confluence site URL. **Set up** writes the agents that are not already on disk, points each repository at its folder, records the index, and starts index setup. An index that is already in the folder is left as it is. An index that fails to start is reported and does not undo the rest. An agent file that is already there is left as it is, including one you edited.

After this, switch **Usage** to **Advanced** when you want to edit agents, repositories, or the topology.

### 3. Team Sharing

Open the **Team Sharing** tab.

1. Set **Team folder path** to a folder shared by your team, or press **Choose folder**. You choose how that folder is synchronized between computers.
2. Enter **Your name**. If the folder already has members, pick **Use an existing folder** or **Enter a new name**.
3. Press **Save**. KIKI copies `.kiki/agents` to `<team>/<name>/agents` and the repository setup to `<team>/<name>/repos`. A name that already exists asks whether to enter a different name or use that folder. If the folder already has agents, KIKI asks whether to copy them into this app or copy this app's agents to the folder.

The heading is **Team Sharing - using {name} folder**. The tab shows a **Not matched** badge when this app and the team folder differ. The badge is hidden when they match. Each compare block has its own **Matches** or **Not matched** badge.

![Team Sharing](assets/screenshots/team-sharing.png)

Pick a member and see which agents and repositories differ. Open one to see the diff. An arrow opens a list: tick what to include. Anything you leave unticked stays as it is. **→** copies from this app to your folder. **←** copies from a folder into this app. Your own folder can be copied both ways. Another member's folder is copied into this app only. Each copy asks before it overwrites. If a copied agent uses a repository this app does not have, KIKI asks you to create it or map it to an existing one.

### 4. Tasks

On the **Tasks** tab, switch between **Board** and **Group**. **New group** is on both.

**Board** shows TODO, In Progress, and Done. The **Group ID** box filters the board. A card shows the group name and, when the group has a Jira epic, that epic key. An orange dot means **Waiting for your answer** or **New result**. Done shows the last 7 days. Change **From** and **To** to see another range. **Last 7 days** puts the range back.

![Tasks board](assets/screenshots/tasks.png)

**Group** lists groups, each with its id and, when Jira created one, the epic key.

**New group** asks for a name and a description.

- Jira off: the group is saved with no epic. The dialog says so.
- Jira on, and a board is chosen in Settings: **Create group** creates a Jira epic on that board, named like the group.
- Jira on, and no board is chosen: **Create group** stays disabled until you pick a board in Settings.

**Delete** removes the group from the list. Tasks that already use it stay on the board. When the group has an epic, **Also delete Jira ticket** followed by the key deletes that ticket as well. The group stays if Jira refuses.

**New task**:

1. Choose a group. The list searches by name or Jira ticket. **None** is allowed on a draft. **Start on Orca** asks you to choose a group first. When the group has an epic, the note under the list names that epic and its board.
2. Enter a name and a description. **Rewrite by AI** rewrites either field with the tool and model from **Generate text**.
3. Turn on the agents. An agent also turns on the agents in its Agents Coordination. Those show a **Sub agent** badge and the line **Sub agent of** the agents that called them. They cannot be turned off on their own, they start first, and they wait for a request. The AI tool and model on a turned-on agent are what this start uses. The document icon shows that agent's prompt.

![Start a task](assets/screenshots/task-start.png)

4. **Save** keeps the task as a draft in TODO. A draft can stay on **None**.
5. **Start on Orca** opens a dialog with the same name. Each turned-on agent has the prompt it will receive. You can edit it, and **Rewrite by AI** can rewrite it. A hint under the agent says whether its Jira epic is included. The epic is left out when Jira is off for that agent, or when that agent's board is not the epic's board. A sub agent says it starts first and waits for a request. **Back** returns to the task. **Start on Orca** in that dialog is what starts the run. KIKI opens an Orca worktree for each repository an agent uses and launches the agent there. Each worktree is named `{task-id}-{repo}`, for example `01ARZ3NDEKTSV4RRFFQ69G5FAV-backend`, and its branch is `feat/{ticket}-{name}-{repo}`. The prompt lists these worktree folders, not the main checkouts. Repositories can have their own git repository, or can be folders inside one git repository. In that second case they share one Orca project, and each still gets its own worktree and branch. Sub agents start before the agent that called them.
6. The task moves to **In Progress**. Open the card. The name and description are locked, and **Save** and **Start on Orca** are hidden. One tab per agent shows that agent's status: Pending, Doing, Waiting for review, or Completed. While the agent is working, the tab shows its output. An orange dot on a tab means that agent needs you.

   ![Task in progress](assets/screenshots/task-progress.png)

7. When an agent asks a question or finishes, it is **Waiting for review**.
   - **Questions from the agent** (or **Question from the agent**) takes your answer. A question can be a text box, a single choice, several choices, or a set of fields. **Submit answers** or **Submit answer** sends them.
   - **Result** shows what the agent reported. **Approve** marks that agent Completed. Approve appears once the agent reported a result, or its run ended.
   - **Continue** is there when the agent is not waiting on a question. Write what it should do next and press **Send**.
   The Document Writer and the three developers (Backend, Website, Mobile) commit each change and push it to the branch of their worktree. When you send a comment, the agent fixes it, commits the fix as a new commit, and pushes it.
8. When every agent is Completed, the task moves to **Done**.

**Delete** removes the task and its agent runs. The dialog says child tasks stay on the board.

### 5. Agents

Set **Usage** to **Advanced**, then open **Agents**. Each card has an AI tool and a model. Click a card to edit it. The trash icon deletes it. The document icon shows the prompt KIKI sends. **New agent** adds one. **Review agents** and **Usage** are next to it.

**Usage** opens one block per AI tool whose CLI is installed on this computer. **Refresh** on a block reads that tool again. The figures are what the CLI reports:

- **Cursor** and **Claude** show the plan, the period, a used and left percentage for each quota window, and when it resets. Claude must be signed in.
- **Codex** and **Gemini** have no CLI command that prints plan quota, so their block says so.
- When a CLI does not print a quota, the block shows why. Each block links to that provider's own usage page.

![Usage](assets/screenshots/usage.png)

A **Diff Jira** badge means that agent's board differs from Settings. **Diff Confluence** means its space or parent page differs.

![Agents](assets/screenshots/agents.png)

When you press **New agent**, the editor opens with **Manual** and **Write with AI**. Opening an existing agent shows the five tabs directly.

**Write with AI** takes a description of what the agent does, which repositories it should use, which agents it should work with, and which MCP servers and tools it needs. **Request AI** fills Prompt, Repositories, Agents Coordination, and Connections from what is already set up here. Name, category, and description stay as you wrote them. The tabs open when it finishes so you can check the fields before you save. The AI tool and model start from **Generate text**.

**Manual** uses the five tabs.

**Prompt** is Role, Input, Output, Startup behavior, and Principles. KIKI joins those fields into the prompt sent when the agent starts. An input can have a default value. When the user gives no input at all, the agent asks the user to confirm. **Preview** reads a field as markdown. **Rewrite by AI** rewrites a field with the tool and model from **Generate text**. You see both versions and press **Use** to accept.

![Prompt](assets/screenshots/agent-prompt.png)

**Repositories** turns on the folders this agent may open, then sets what the agent does there. **Readonly** keeps that repository read-only for this agent. Guide files are set on the repository, in the Repositories tab.

![Agent repositories](assets/screenshots/agent-repositories.png)

**Agents Coordination** turns on the agents this one works with, then adds messages. A message has **Send when** and **What to send**. Both are required. A third field says what the other agent reports back. When it is empty, no report is requested. Once it has text, you can allow a back-and-forth exchange of up to 20 loops.

![Agents Coordination](assets/screenshots/agent-coordination.png)

**Connections** turns on the MCP servers and CLI tools for this agent. Each MCP server has a note on how to use it. Jira has a **Board** search. Confluence has **Space** and **Parent page**. The note reads **From Settings** until you pick another one, then **This agent uses its own** board, space, or parent page. **Use from settings** (or **Use Settings** on the search) clears that choice. The agent card then shows **Diff Jira** or **Diff Confluence**.

![Connections](assets/screenshots/agent-connections.png)

**Topology** draws what this agent may reach, using the dialog as you are filling it in now. The same map is on the Topology tab. Switch to **Description** to read the same agent as text: what it takes, what it produces, how it uses repositories, MCP servers, and tools, and the messages it sends. **Diagram** goes back to the map.

![Agent topology diagram](assets/screenshots/agent-topology.png)

![Agent topology description](assets/screenshots/agent-topology-description.png)

The **On** switch keeps the file but leaves the agent out of task starts.

**Review agents** sends every agent's prompt, repositories, and the messages between agents to the AI tool you choose. It checks whether the setup is consistent and whether the agents hand work to each other clearly. You then choose which suggested fields to update. **Update selected** writes those fields. Closing the dialog asks you to discard the result or keep it as a draft. The next time you open **Review agents**, a kept draft is shown again.

### 6. Repositories and indexes

Set **Usage** to **Advanced**, then open **Repositories**. Each repository has a name, a folder, and an optional index. **Add repository** creates one. Rename changes the name and keeps the id. Delete removes it from KIKI and leaves the folder on disk. When agents use that repository, the delete dialog lists them.

![Repositories](assets/screenshots/repositories.png)

- **Browse** points a repository at another folder.
- **Clone repository from git** shows when the folder is empty. Fill **Folder on git** to check out only that folder (plus files at the repository root). Commit, push, and pull then use that checkout.
- Opening **Repositories** reads the Nx projects in each folder from each `project.json` `name`. **Check services** reads that folder again. The projects you select are what agents for that repository may use. A folder with no projects has no service list. Agents confirm a project with `npx nx show projects`.
- **Guide files** are markdown file names for that repository, such as `AGENTS.md`. **Add guide file** adds a row. **Remove** deletes that row. When services are selected, those services use the repository guide files. Tick **uses its own guide files** on a service to give that service its own list. The launch prompt tells the agent which files to read.
- **Save** writes the folder paths, the selected projects, and the guide files. Add, rename, and delete apply on their own.

Turn **Index tool** on and choose CodeGraph or Obsidian. KIKI runs the setup in that folder (`codegraph init <folder>` for CodeGraph; Obsidian registers the vault and checks it with `obsidian`) and shows **Setting up…**.

- A repository has one index. Choosing the other one replaces it.
- A folder that already has `.codegraph` or `.obsidian` is picked up automatically.
- The badge reads **Ready** or **Not ready**. **Not ready** shows a setup button. The tool's page and the command it runs are under the menu.
- The refresh icon checks that the index is still there. The bin icon opens **Remove CodeGraph** or **Remove Obsidian**. Tick **Also delete** the index folder to remove it from disk.
- The launch prompt gives query instructions only for repositories that have an index. Agents are told to query the index before they search or read files.

The four ids the Feature Implementation template creates:

| Id | Used by the included roles |
| --- | --- |
| backend | Backend developer and reviewer. The planner reads it. |
| website | Website developer and reviewer. The planner reads it. **Check services** reads the Nx projects in the folder. |
| mobile | Mobile developer and reviewer. The planner reads it. |
| document | Document writer, UI designer, and planner. The writer is the one who creates files here. The code repositories are read-only for the writer. |

### 7. Topology

Set **Usage** to **Advanced**, then open **Topology**. The columns are Agents, Guardrail, MCP Servers, Tools, Repositories, and Indexes. Select an agent. Lines go from that agent through **KIKI guardrail** to the MCP servers, tools, repositories, coordinating agents, and indexes it may use. The legend names each line: Guardrail, MCP Servers, Tool, Repository, Agents Coordination, and Index. The document icon on a node shows that agent's prompt, or what the guardrail checks.

![Topology](assets/screenshots/topology.png)

## Reference

### The Feature Implementation agents

Applying the template writes `.kiki/agents/<category>/<file>.md` when that file is not already there. A file that is already there is left as it is. The roles read their repositories, services, collaborators, MCP servers, and Jira board from the launch prompt.

| Group | Agents | What they do |
| --- | --- | --- |
| Requirement | Document Writer | Writes one `requirement.html` in a feature folder of the document repository. The file has a Business Requirement tab and a Product Requirement tab. Backend, website, and mobile are read-only, so the writer can see impact. When the user approves the file, the writer asks the UI Designer to draw it. |
| Requirement | UI Designer | Reads the Product Requirement tab of `requirement.html` and writes `design.html` in that folder (or one HTML file per surface). |
| Requirement | Planner | Reads `requirement.html` and `design.html`, plus the code repositories the requirement touches. Under the Jira epic of the task's group, it creates one Jira Task per team, asks KIKI to mirror each Task, then creates Subtasks after the user reviews the Tasks. |
| Backend | Senior Backend Developer, Backend Reviewer | The developer implements a backend ticket and opens a pull request. The reviewer reviews that work. |
| Website | Senior Website Developer, Website Reviewer | The same pair, inside the website repository. |
| Mobile | Senior Mobile Developer, Mobile Reviewer | The same pair, inside the mobile repository. |

A folder that still has the older `business_requirement.md` and `product_requirement.md` is read by these agents when `requirement.html` is missing. New work is written as `requirement.html`.

### Launch prompt

The prompt sent to Orca is the single source of truth for an agent's setup. The agent documents do not hold paths, Jira values, or MCP file names of their own. The prompt contains:

- The agent's id, the folder root, the Orca worktree, the setup file path, and the workspace id.
- For each repository: its folder, the guide files set on that repository, the Nx services when the repository is divided into them, and each service's own guide files or a note that it uses the repository guide files. Then the work note and the index query instructions. A sparse checkout names the one folder that is checked out, and **Readonly** tells the agent not to change, commit, or push.
- For each collaborator: its agent id and its messages (when to send, what to send, whether to ask for a report and what it must contain, and the loop limit when an exchange can go back and forth). The agent sends a message when its condition is met, not only when its work is done.
- The MCP servers set on the agent. Jira names the board, and Confluence names the space and parent page.
- The tools set on the agent.
- The Jira epic, when the task belongs to a group that has one and the epic is on the agent's board.
- The user message, when the task has one.
- How to ask the user a question the app can show, and how to report that the work is finished so the app can offer **Approve**.

An agent that was turned on only because another agent lists it under Agents Coordination gets a **wait for a request** instruction. It does no work, reads no repository, and calls no Jira tool until a request from that agent reaches it. That agent does not get the input-confirmation check, because its inputs come from the request.

### Files next to the binary

KIKI writes its files in `.kiki` beside the executable, not in the current working directory. Repository folders stay where you point them. A clone with an empty folder path is created beside the executable.

| File | Contents |
| --- | --- |
| `.kiki/kiki.yaml` | Workspace, orchestrator, repository list, team folder, and the template id once one is applied. |
| `.kiki/repos/` | One file per repository, with its folder, services, guide files, and index. |
| `.kiki/agents/` | Agent files, `<category>/<file>.md`. |
| `.kiki/mcp.yaml` | MCP credentials for this computer. Agents do not read it. |
| `.kiki/tools.yaml` | Tools and guardrails choices for this computer. Agents do not read it. |
| `.kiki/kiki.db` | Tasks, groups, and recent runs. |

Keep `.kiki/mcp.yaml` out of version control and out of the team folder. It holds your API token.

### AI tools

The AI Tool of an agent is `cursor`, `claude`, `codex`, or `gemini`. Guardrails and the RTK hook are installed for all four. Claude model names are the current aliases from the Claude Code model config.

## Development

```sh
cd src-tauri
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

The layout follows Tauri v2:

| Path | Contents |
| --- | --- |
| `src/` | The web UI (`index.html`, `app.css`, `app.js`, `agent-review.js`, `transport.js`). |
| `src-tauri/` | The Rust side: `tauri.conf.json`, `capabilities/`, `icons/`, and the `kiki` package (`src/` holds the window, menu, IPC command, loopback HTTP adapter, and command line). |
| `src-tauri/crates/` | The libraries: `server` (the API and its services), `console` (launch prompts), `store` (SQLite), `jobs` (index setup), `guard` (guardrail policy and hook installers), `mcp`, `tools`, and others. |

The web UI talks to the Rust core through one Tauri command, `api_request`. The same core also answers a loopback HTTP server, which the guardrail hooks use and which serves the UI in `--no-open` mode. See `AGENTS.md` for how to work in this repository.
