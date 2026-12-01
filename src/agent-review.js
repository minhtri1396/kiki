// Review agents: send every agent's prompt to an AI tool, then let the user
// accept or keep each suggested field.

let reviewRun = null;
let reviewEntries = [];
let reviewKey = 1;
let reviewDraft = null;
let reviewDismiss = "";

const REVIEW_STORAGE_KEY = "kiki-agent-review";

const reviewSections = ["Setup", "Prompt", "Repositories", "Agents Coordination", "MCP Servers", "Tools"];
const reviewPlaceKeys = ["boardId", "boardName", "spaceId", "spaceKey", "spaceName", "parentId", "parentTitle"];

function openAgentReview() {
  const dialog = document.querySelector("#agent-review-dialog");
  if (dialog.open) return;
  reviewDismiss = "";
  dialog.returnValue = "";
  if (reviewRun) {
    dialog.showModal();
    return;
  }
  const saved = readSavedReview();
  if (saved && restoreSavedReview(saved)) {
    dialog.showModal();
    return;
  }
  resetAgentReview();
  const tool = document.querySelector("#agent-review-tool");
  const model = document.querySelector("#agent-review-model");
  const choice = usableTool((state.data && state.data.generateTool) || "");
  fillToolSelect(tool, choice);
  const preferred = (state.data && state.data.generateModel) || "";
  const known = modelsFor(choice).some((item) => item.id === preferred);
  fillModels(model, choice, known ? preferred : defaultModel(choice));
  dialog.showModal();
}

function resetAgentReview() {
  reviewEntries = [];
  document.querySelector("#agent-review-title").textContent = "Review agents";
  document.querySelector("#agent-review-setup").hidden = false;
  const summary = document.querySelector("#agent-review-summary");
  summary.hidden = true;
  summary.textContent = "";
  const tabs = document.querySelector("#agent-review-tabs");
  tabs.hidden = true;
  tabs.replaceChildren();
  document.querySelector("#agent-review-panels").replaceChildren();
  const error = document.querySelector("#agent-review-error");
  error.hidden = true;
  error.textContent = "";
  document.querySelector("#agent-review-start").hidden = false;
  document.querySelector("#agent-review-apply").hidden = true;
  document.querySelector("#agent-review-live").hidden = true;
  setReviewBusy(false);
}

function setReviewBusy(busy) {
  const start = document.querySelector("#agent-review-start");
  document.querySelector("#agent-review-tool").disabled = busy;
  document.querySelector("#agent-review-model").disabled = busy;
  start.disabled = busy;
  start.textContent = busy ? "Reviewing…" : "Review";
  if (busy) showReviewLive();
}

function showReviewLive() {
  const live = document.querySelector("#agent-review-live");
  live.hidden = false;
  const thinking = document.querySelector("#agent-review-thinking");
  thinking.hidden = false;
  thinking.dataset.waiting = "true";
  thinking.textContent = "Waiting for the model…";
  const output = document.querySelector("#agent-review-output");
  output.hidden = true;
  output.textContent = "";
}

function appendReviewLog(event) {
  if (!event || event.type !== "log" || !event.text) return;
  const thinking = document.querySelector("#agent-review-thinking");
  if (thinking.dataset.waiting === "true") {
    thinking.dataset.waiting = "";
    thinking.textContent = "";
    thinking.hidden = event.channel !== "think";
  }
  const node = event.channel === "think" ? thinking : document.querySelector("#agent-review-output");
  node.hidden = false;
  node.textContent += event.text;
  const log = document.querySelector("#agent-review-log");
  log.scrollTop = log.scrollHeight;
}

function reviewError(message) {
  const error = document.querySelector("#agent-review-error");
  error.hidden = !message;
  error.textContent = message || "";
}

async function startAgentReview() {
  if (reviewRun) return;
  const tool = document.querySelector("#agent-review-tool").value;
  const model = document.querySelector("#agent-review-model").value;
  reviewError("");
  if (!tool) {
    reviewError("Choose an AI Tool.");
    return;
  }
  const controller = new AbortController();
  reviewRun = controller;
  setReviewBusy(true);
  try {
    const response = await kikiFetch("/api/agents/review", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ tool, model }),
      signal: controller.signal,
    });
    const result = await readReviewResult(response);
    if (reviewRun !== controller) return;
    showReviewResult(result.agents, result.text, result.answer, result.thought);
  } catch (err) {
    if (err.name === "AbortError" || reviewRun !== controller) return;
    reviewError(err.message);
  } finally {
    if (reviewRun === controller) {
      reviewRun = null;
      setReviewBusy(false);
    }
  }
}

async function readReviewResult(response) {
  if (!response.ok) {
    const data = await response.json().catch(() => ({}));
    throw new Error(data.error || response.statusText);
  }
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  let agents = [];
  let text = null;
  let answer = "";
  let thought = "";
  while (text === null) {
    const chunk = await reader.read();
    if (chunk.done) break;
    buffer += decoder.decode(chunk.value, { stream: true });
    const lines = buffer.split("\n");
    buffer = lines.pop();
    for (const line of lines) {
      if (!line.trim()) continue;
      const event = JSON.parse(line);
      if (event.type === "snapshot") agents = event.agents || [];
      if (event.type === "log") {
        appendReviewLog(event);
        if (event.channel === "think") thought += event.text || "";
        else answer += event.text || "";
      }
      if (event.type === "error") throw new Error(event.error || "The review failed.");
      if (event.type === "done") text = event.text || "";
    }
  }
  if (text === null) throw new Error("The review did not finish.");
  return { agents, text, answer, thought };
}

const reviewAgentKeys = ["name", "description", "category", "enabled", "tool", "model", "prompt", "repos", "worksWith", "mcps", "tools"];

function extractReview(text, answer, thought) {
  const parts = [text, answer, thought];
  let review = null;
  for (const part of parts) {
    const found = findReviewObject(part);
    if (found) review = found;
  }
  if (review) return review;
  let assembled = null;
  let sawObject = false;
  for (const part of parts) {
    const found = assembleReview(part, () => {
      sawObject = true;
    });
    if (found && (!assembled || found.agents.length > assembled.agents.length)) assembled = found;
  }
  if (assembled) return assembled;
  if (sawObject) throw new Error("The review did not list agents.");
  throw new Error("The review was not JSON.");
}

// The model often wraps the object in a fence or a sentence, and a later message
// can replace an earlier draft. The last object with an agents array is the review.
function findReviewObject(raw) {
  const source = String(raw || "");
  let found = null;
  for (let start = source.indexOf("{"); start >= 0; start = source.indexOf("{", start + 1)) {
    const data = reviewObjectAt(source, start);
    if (data && Array.isArray(data.agents)) found = data;
  }
  return found;
}

// A draft sometimes breaks before the agents array closes. The agent objects
// inside it still parse, and a summary-only object means nothing should change.
function assembleReview(raw, onObject) {
  const source = String(raw || "");
  const byId = new Map();
  let summary = "";
  for (let start = source.indexOf("{"); start >= 0; start = source.indexOf("{", start + 1)) {
    const data = reviewObjectAt(source, start);
    if (!data) continue;
    if (onObject) onObject();
    if (!summary && typeof data.summary === "string") summary = data.summary;
    const id = typeof data.id === "string" ? data.id.trim() : "";
    if (!id || !reviewAgentKeys.some((key) => Object.prototype.hasOwnProperty.call(data, key))) continue;
    const weight = reviewAgentKeys.filter((key) => Object.prototype.hasOwnProperty.call(data, key)).length;
    const prev = byId.get(id);
    if (!prev || weight > prev.weight) byId.set(id, { weight, data });
  }
  if (!byId.size) {
    if (!summary) summary = reviewSummary(source);
    if (!summary) return null;
    return { summary, agents: [] };
  }
  if (!summary) summary = reviewSummary(source);
  return { summary, agents: [...byId.values()].map((item) => item.data) };
}

function reviewObjectAt(source, start) {
  const end = reviewJsonEnd(source, start);
  if (end < 0) return null;
  const data = parseReviewJson(source.slice(start, end + 1));
  if (!data || typeof data !== "object" || Array.isArray(data)) return null;
  return data;
}

function reviewSummary(source) {
  const match = String(source || "").match(/"summary"\s*:\s*"((?:\\.|[^"\\])*)"/);
  if (!match) return "";
  try {
    return JSON.parse('"' + match[1] + '"');
  } catch (err) {
    return "";
  }
}

function parseReviewJson(slice) {
  try {
    return JSON.parse(slice);
  } catch (err) {
    try {
      return JSON.parse(slice.replace(/,\s*([}\]])/g, "$1"));
    } catch (again) {
      return null;
    }
  }
}

function reviewJsonEnd(source, start) {
  let depth = 0;
  let quote = false;
  let escape = false;
  for (let index = start; index < source.length; index++) {
    const ch = source[index];
    if (quote) {
      if (escape) escape = false;
      else if (ch === "\\") escape = true;
      else if (ch === "\"") quote = false;
      continue;
    }
    if (ch === "\"") {
      quote = true;
      continue;
    }
    if (ch === "{") depth++;
    else if (ch === "}") {
      depth--;
      if (depth === 0) return index;
    }
  }
  return -1;
}

function showReviewResult(snapshot, text, answer, thought) {
  if (reviewDismiss === "cancel") return;
  presentReview(snapshot, extractReview(text, answer, thought), null);
}

function restoreSavedReview(saved) {
  try {
    presentReview(saved.snapshot, saved.data, saved.accepts || null);
    return true;
  } catch (err) {
    clearSavedReview();
    return false;
  }
}

function presentReview(snapshot, data, accepts) {
  reviewKey = 1;
  const allow = reviewAllowed(snapshot);
  const entries = [];
  const seen = new Set();
  const proposedAgents = Array.isArray(data && data.agents) ? data.agents : [];
  for (const proposed of proposedAgents) {
    const id = String((proposed && proposed.id) || "").trim();
    if (!id || seen.has(id)) continue;
    seen.add(id);
    const current = (snapshot || []).find((agent) => agent.id === id);
    if (!current || !proposed || typeof proposed !== "object") continue;
    const entry = buildReviewEntry(current, proposed, allow);
    if (entry.changes.length) entries.push(entry);
  }
  applySavedAccepts(entries, accepts);
  reviewEntries = entries;
  reviewError("");
  document.querySelector("#agent-review-live").hidden = true;
  document.querySelector("#agent-review-setup").hidden = true;
  document.querySelector("#agent-review-start").hidden = true;
  document.querySelector("#agent-review-title").textContent = entries.length ? "Suggested changes" : "Review agents";
  const summary = document.querySelector("#agent-review-summary");
  summary.hidden = false;
  if (!entries.length) {
    summary.textContent = String((data && data.summary) || "").trim() || "Nothing to change. The agent setup and the messages between agents look consistent.";
    document.querySelector("#agent-review-tabs").hidden = true;
    document.querySelector("#agent-review-tabs").replaceChildren();
    document.querySelector("#agent-review-panels").replaceChildren();
    document.querySelector("#agent-review-apply").hidden = true;
    rememberReview(snapshot, data);
    return;
  }
  summary.textContent = String((data && data.summary) || "").trim() || "Choose the fields to update. Anything left unticked stays as it is.";
  paintReviewEntries(entries);
  document.querySelector("#agent-review-apply").hidden = false;
  rememberReview(snapshot, data);
}

function applySavedAccepts(entries, accepts) {
  if (!accepts) return;
  for (const entry of entries) {
    const chosen = accepts[entry.id];
    if (!chosen) continue;
    for (const change of entry.changes) {
      if (Object.prototype.hasOwnProperty.call(chosen, change.key)) change.accept = !!chosen[change.key];
    }
  }
}

function collectAccepts(entries) {
  const accepts = {};
  for (const entry of entries) {
    accepts[entry.id] = {};
    for (const change of entry.changes) accepts[entry.id][change.key] = !!change.accept;
  }
  return accepts;
}

function rememberReview(snapshot, data) {
  if (reviewDismiss === "cancel") return;
  reviewDraft = {
    version: 1,
    snapshot: snapshot || [],
    data: {
      summary: data && data.summary ? String(data.summary) : "",
      agents: Array.isArray(data && data.agents) ? data.agents : [],
    },
    accepts: collectAccepts(reviewEntries),
  };
  writeSavedReview();
}

function rememberReviewAccepts() {
  if (!reviewDraft || reviewDismiss === "cancel") return;
  reviewDraft.accepts = collectAccepts(reviewEntries);
  writeSavedReview();
}

function writeSavedReview() {
  try {
    if (!reviewDraft) {
      localStorage.removeItem(REVIEW_STORAGE_KEY);
      return;
    }
    localStorage.setItem(REVIEW_STORAGE_KEY, JSON.stringify(reviewDraft));
  } catch (err) {
    // The dialog still shows the review when the browser cannot store it.
  }
}

function readSavedReview() {
  try {
    const raw = localStorage.getItem(REVIEW_STORAGE_KEY);
    if (!raw) return null;
    const saved = JSON.parse(raw);
    if (!saved || saved.version !== 1 || !Array.isArray(saved.snapshot) || !saved.data || typeof saved.data !== "object") return null;
    return saved;
  } catch (err) {
    return null;
  }
}

function clearSavedReview() {
  reviewDraft = null;
  try {
    localStorage.removeItem(REVIEW_STORAGE_KEY);
  } catch (err) {}
}

function stopAgentReview() {
  const running = reviewRun;
  if (!running) return;
  reviewRun = null;
  kikiFetch("/api/agents/review/cancel", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
    keepalive: true,
  }).catch(() => {});
  running.abort();
}

function paintReviewEntries(entries) {
  const tabs = document.querySelector("#agent-review-tabs");
  const panels = document.querySelector("#agent-review-panels");
  tabs.replaceChildren();
  panels.replaceChildren();
  tabs.hidden = false;
  entries.forEach((entry, index) => {
    const tab = el("button", "task-tab", entry.title);
    tab.type = "button";
    tab.dataset.reviewTab = entry.id;
    tab.setAttribute("role", "tab");
    tab.setAttribute("aria-selected", index === 0 ? "true" : "false");
    tab.addEventListener("click", () => showReviewTab(entry.id));
    tabs.append(tab);
    const panel = renderReviewPanel(entry);
    panel.hidden = index !== 0;
    panels.append(panel);
  });
}

function showReviewTab(id) {
  for (const tab of document.querySelectorAll("#agent-review-tabs [data-review-tab]")) {
    tab.setAttribute("aria-selected", tab.dataset.reviewTab === id ? "true" : "false");
  }
  for (const panel of document.querySelectorAll("#agent-review-panels [data-review-panel]")) {
    panel.hidden = panel.dataset.reviewPanel !== id;
  }
}

function setEntryAccept(entry, accept) {
  for (const change of entry.changes) {
    change.accept = accept;
    if (change.box) change.box.checked = accept;
  }
}

function renderReviewPanel(entry) {
  const panel = el("div", "review-panel");
  panel.dataset.reviewPanel = entry.id;
  const bar = el("div", "review-actions");
  const toggle = el("button", "text-button", "Select all");
  toggle.type = "button";
  const syncToggle = () => {
    const allOn = entry.changes.length > 0 && entry.changes.every((change) => change.accept);
    toggle.textContent = allOn ? "Unselect all" : "Select all";
  };
  toggle.addEventListener("click", () => {
    const allOn = entry.changes.every((change) => change.accept);
    setEntryAccept(entry, !allOn);
    syncToggle();
    rememberReviewAccepts();
  });
  bar.append(toggle);
  panel.append(bar);
  let sectionName = "";
  let sectionEl = null;
  let blockName = "";
  let blockEl = null;
  for (const row of entry.rows) {
    if (!row.change) continue;
    if (row.section !== sectionName) {
      sectionEl = el("section", "prompt-section");
      sectionEl.append(el("h3", "", row.section));
      panel.append(sectionEl);
      sectionName = row.section;
      blockName = "";
      blockEl = null;
    }
    let host = sectionEl;
    if (row.block) {
      if (row.block !== blockName) {
        blockEl = el("div", "review-block");
        blockEl.append(el("h4", "", row.block));
        sectionEl.append(blockEl);
        blockName = row.block;
      }
      host = blockEl;
    }
    host.append(reviewChangeField(row.change, syncToggle));
  }
  syncToggle();
  return panel;
}

function reviewChangeField(change, onToggle) {
  const wrap = el("div", "field review-changed");
  const choice = el("label", "review-choice");
  const box = el("input");
  box.type = "checkbox";
  box.checked = change.accept !== false;
  change.accept = box.checked;
  change.box = box;
  box.addEventListener("change", () => {
    change.accept = box.checked;
    if (onToggle) onToggle();
    rememberReviewAccepts();
  });
  choice.append(box, el("span", "", "Update " + change.label));
  wrap.append(choice);
  const grid = el("div", "compare-grid");
  wrap.append(grid);
  showSideBySideDiff(reviewLineDiff(change.before, change.after), {
    grid,
    titles: ["Current", "Suggestion"],
  });
  return wrap;
}

function reviewLineDiff(before, after) {
  const left = reviewLines(before);
  const right = reviewLines(after);
  if (left.length * right.length > 4000) {
    return left.map((text) => ({ kind: "del", text })).concat(right.map((text) => ({ kind: "add", text })));
  }
  const width = right.length + 1;
  const scores = new Uint16Array((left.length + 1) * width);
  const at = (row, col) => row * width + col;
  for (let row = left.length - 1; row >= 0; row--) {
    for (let col = right.length - 1; col >= 0; col--) {
      scores[at(row, col)] = left[row] === right[col]
        ? scores[at(row + 1, col + 1)] + 1
        : Math.max(scores[at(row + 1, col)], scores[at(row, col + 1)]);
    }
  }
  const lines = [];
  let row = 0;
  let col = 0;
  while (row < left.length && col < right.length) {
    if (left[row] === right[col]) {
      lines.push({ kind: "same", text: left[row] });
      row++;
      col++;
    } else if (scores[at(row + 1, col)] >= scores[at(row, col + 1)]) {
      lines.push({ kind: "del", text: left[row] });
      row++;
    } else {
      lines.push({ kind: "add", text: right[col] });
      col++;
    }
  }
  while (row < left.length) lines.push({ kind: "del", text: left[row++] });
  while (col < right.length) lines.push({ kind: "add", text: right[col++] });
  return lines.length ? lines : [{ kind: "same", text: "" }];
}

function reviewLines(text) {
  const value = String(text ?? "");
  return value === "" ? [] : value.split("\n");
}

function reviewText(value) {
  return String(value == null ? "" : value).replace(/\r\n/g, "\n");
}

function sameReviewText(left, right) {
  return reviewText(left).trim() === reviewText(right).trim();
}

function reviewTag(item) {
  item._key = "r" + reviewKey++;
  return item;
}

function reviewAllowed(snapshot) {
  const data = state.data || {};
  const allow = {
    agents: new Set((data.agents || []).map((agent) => agent.id)),
    repos: new Set((data.repos || []).map((repo) => repo.kind)),
    mcps: new Set((data.mcps || []).map((item) => item.id)),
    tools: new Set((data.tools || []).map((item) => item.id)),
    aiTools: new Set((data.orcaAgents || []).length ? data.orcaAgents : ["cursor", "claude", "codex", "gemini"]),
  };
  for (const agent of snapshot || []) {
    if (agent.id) allow.agents.add(agent.id);
    for (const repo of agent.repos || []) if (repo.kind) allow.repos.add(repo.kind);
    for (const mcp of agent.mcps || []) if (mcp.id) allow.mcps.add(mcp.id);
    for (const tool of agent.tools || []) if (tool.id) allow.tools.add(tool.id);
    for (const peer of agent.worksWith || []) if (peer.id) allow.agents.add(peer.id);
  }
  return allow;
}

function cloneReviewAgent(agent) {
  const promptModel = parseAgentPrompt(agent.prompt || "");
  promptModel.inputs.forEach(reviewTag);
  promptModel.outputs.forEach(reviewTag);
  return {
    id: agent.id,
    name: agent.name || "",
    description: agent.description || "",
    category: agent.category || "",
    enabled: agent.enabled !== false,
    tool: agent.tool || "",
    model: agent.model || "",
    repos: (agent.repos || []).map((repo) => reviewTag({
      kind: repo.kind,
      description: repo.description || "",
      readonly: !!repo.readonly,
    })),
    worksWith: (agent.worksWith || []).map((peer) => reviewTag({
      id: peer.id,
      handoffs: (peer.handoffs || []).map((pair) => reviewTag({
        when: pair.when || "",
        send: pair.send || "",
        reply: pair.reply || "",
        maxLoops: Number(pair.maxLoops) || 0,
      })),
    })),
    mcps: (agent.mcps || []).map((item) => reviewTag(Object.assign({ id: item.id, description: item.description || "" }, placeOf(item)))),
    tools: (agent.tools || []).map((item) => reviewTag({ id: item.id })),
    promptModel,
  };
}

function placeOf(item) {
  const place = {};
  for (const key of reviewPlaceKeys) {
    if (item && item[key]) place[key] = item[key];
  }
  return place;
}

function buildReviewEntry(current, proposed, allow) {
  const base = cloneReviewAgent(current);
  const rows = [];
  const changes = [];
  addReviewIdentity(rows, changes, base, proposed, allow);
  addReviewPrompt(rows, changes, base, current, proposed);
  addReviewRepos(rows, changes, base, proposed, allow);
  addReviewWorks(rows, changes, base, proposed, allow);
  addReviewMcps(rows, changes, base, proposed, allow);
  addReviewTools(rows, changes, base, proposed, allow);
  for (const section of reviewSections) {
    if (!rows.some((row) => row.section === section)) {
      rows.push({ section, block: "", label: "Selected", value: "None" });
    }
  }
  rows.sort((left, right) => reviewSections.indexOf(left.section) - reviewSections.indexOf(right.section));
  return {
    id: current.id,
    title: current.name || current.id,
    originalName: current.name || "",
    base,
    rows,
    changes,
  };
}

function addReviewRow(rows, changes, spec) {
  const before = spec.before == null ? "" : String(spec.before);
  const after = spec.after == null ? "" : String(spec.after);
  if (before === after) {
    rows.push({ section: spec.section, block: spec.block || "", label: spec.label, value: before });
    return;
  }
  const change = {
    key: spec.key,
    label: spec.label,
    before,
    after,
    accept: true,
    apply: spec.apply,
  };
  changes.push(change);
  rows.push({ section: spec.section, block: spec.block || "", change });
}

function addReviewIdentity(rows, changes, base, proposed, allow) {
  const section = "Setup";
  let nextTool = base.tool;
  if (proposed.tool != null) {
    const tool = String(proposed.tool).trim();
    if (allow.aiTools.has(tool)) nextTool = tool;
  }
  let nextModel = base.model;
  if (proposed.model != null) {
    const model = acceptableReviewModel(nextTool, proposed.model);
    if (model) nextModel = model;
  }
  if (nextTool !== base.tool && !reviewModelFits(nextTool, nextModel)) {
    nextTool = base.tool;
    nextModel = base.model;
    if (proposed.model != null) {
      const model = acceptableReviewModel(base.tool, proposed.model);
      if (model) nextModel = model;
    }
  }
  const tool = nextTool;
  const model = nextModel;
  const toolBefore = toolLabel(base.tool) || base.tool || "None";
  const toolAfter = toolLabel(tool) || tool || "None";
  addReviewRow(rows, changes, {
    section,
    key: "tool",
    label: "AI Tool",
    before: toolBefore,
    after: tool === base.tool ? toolBefore : toolAfter,
    apply(body) { body.tool = tool; },
  });
  const modelBefore = modelLabel(base.tool, base.model);
  addReviewRow(rows, changes, {
    section,
    key: "model",
    label: "Model",
    before: modelBefore,
    after: model === base.model ? modelBefore : modelLabel(tool, model),
    apply(body) { body.model = model; },
  });
  const name = proposed.name == null ? base.name : reviewText(proposed.name).trim();
  addReviewRow(rows, changes, {
    section,
    key: "name",
    label: "Name",
    before: base.name,
    after: sameReviewText(base.name, name) ? base.name : name,
    apply(body) { body.name = name; },
  });
  const category = proposed.category == null ? base.category : reviewText(proposed.category).replace(/\s+/g, " ").trim();
  const categoryBefore = reviewCategoryLabel(base.category);
  addReviewRow(rows, changes, {
    section,
    key: "category",
    label: "Category",
    before: categoryBefore,
    after: sameReviewText(base.category, category) ? categoryBefore : reviewCategoryLabel(category),
    apply(body) { body.category = category; },
  });
  const description = proposed.description == null ? base.description : reviewText(proposed.description).trim();
  addReviewRow(rows, changes, {
    section,
    key: "description",
    label: "Description",
    before: base.description,
    after: sameReviewText(base.description, description) ? base.description : description,
    apply(body) { body.description = description; },
  });
  const enabled = proposed.enabled == null ? base.enabled : !!proposed.enabled;
  addReviewRow(rows, changes, {
    section,
    key: "enabled",
    label: "On",
    before: base.enabled ? "On" : "Off",
    after: enabled ? "On" : "Off",
    apply(body) { body.enabled = enabled; },
  });
}

function reviewCategoryLabel(value) {
  const text = String(value || "").trim();
  return text ? categoryLabel(text) : "None";
}

function acceptableReviewModel(tool, model) {
  const id = reviewText(model).trim();
  if (!id || /[\r\n]/.test(id)) return "";
  const known = modelsFor(tool);
  if (known.length && !known.some((item) => item.id === id)) return "";
  return id;
}

function reviewModelFits(tool, model) {
  const known = modelsFor(tool);
  if (!known.length) return true;
  return known.some((item) => item.id === model);
}

function proposedPrompt(current, proposed) {
  const base = parseAgentPrompt(current.prompt || "");
  const prompt = proposed.prompt;
  if (prompt == null) return { role: base.role, principles: base.principles, startup: base.startup, inputs: null, outputs: null };
  if (typeof prompt === "string") {
    const parsed = parseAgentPrompt(prompt);
    return { role: parsed.role, principles: parsed.principles, startup: parsed.startup, inputs: parsed.inputs, outputs: parsed.outputs };
  }
  if (typeof prompt !== "object") return { role: base.role, principles: base.principles, startup: base.startup, inputs: null, outputs: null };
  return {
    role: prompt.role == null ? base.role : reviewText(prompt.role),
    principles: prompt.principles == null ? base.principles : reviewText(prompt.principles),
    startup: prompt.startup == null ? base.startup : reviewText(prompt.startup),
    inputs: Array.isArray(prompt.inputs) ? prompt.inputs : null,
    outputs: Array.isArray(prompt.outputs) ? prompt.outputs : null,
  };
}

function addReviewPrompt(rows, changes, base, current, proposed) {
  const section = "Prompt";
  const next = proposedPrompt(current, proposed);
  addReviewText(rows, changes, section, "", "role", "Role", base.promptModel.role, next.role, (body, value) => {
    body.promptModel.role = value;
  });
  addReviewText(rows, changes, section, "", "principles", "Principles", base.promptModel.principles, next.principles, (body, value) => {
    body.promptModel.principles = value;
  });
  addReviewText(rows, changes, section, "", "startup", "Startup behavior", base.promptModel.startup, next.startup, (body, value) => {
    body.promptModel.startup = value;
  });
  addReviewInputs(rows, changes, base, next.inputs);
  addReviewOutputs(rows, changes, base, next.outputs);
}

function addReviewText(rows, changes, section, block, key, label, before, after, write) {
  const next = sameReviewText(before, after) ? before : reviewText(after).trim();
  addReviewRow(rows, changes, {
    section,
    block,
    key,
    label,
    before: before || "",
    after: next || "",
    apply(body) { write(body, next); },
  });
}

function addReviewInputs(rows, changes, base, proposed) {
  const current = base.promptModel.inputs;
  if (!proposed) {
    const items = current.length ? current : [{ _key: "blank-input", name: "", description: "", defaultValue: "", required: false }];
    items.forEach((item, index) => addInputFields(rows, changes, item, item, index));
    return;
  }
  pairReviewItems(current, proposed, (item) => reviewText(item && item.name).trim()).forEach((pair, index) => {
    if (pair.before && pair.after) addInputFields(rows, changes, pair.before, mergeInput(pair.before, pair.after), index);
    else if (pair.before) addReviewWhole(rows, changes, "Prompt", "", "remove-input-" + pair.before._key, "Remove input " + (pair.before.name || index + 1), formatInput(pair.before), "(removed)", (body) => {
      const item = body.promptModel.inputs.find((input) => input._key === pair.before._key);
      if (item) item._remove = true;
    });
    else {
      const item = normalizeReviewInput(pair.after);
      addReviewWhole(rows, changes, "Prompt", "", "add-input-" + index, "Add input " + (item.name || ""), "(none)", formatInput(item), (body) => {
        body.promptModel.inputs.push(normalizeReviewInput(item));
      });
    }
  });
}

function addInputFields(rows, changes, before, after, index) {
  const currentText = formatInput(before);
  const suggestedText = formatInput(after);
  if (currentText === suggestedText) return;
  const key = before._key;
  const label = "Input: " + (after.name || before.name || ("Input " + (index + 1)));
  addReviewWhole(rows, changes, "Prompt", "", key + "-input", label, currentText, suggestedText, (body) => {
    const item = body.promptModel.inputs.find((input) => input._key === key);
    if (!item) return;
    item.name = after.name;
    item.description = after.description;
    item.defaultValue = after.defaultValue;
    item.required = !!after.required;
  });
}

function addReviewOutputs(rows, changes, base, proposed) {
  const current = base.promptModel.outputs;
  if (!proposed) {
    const items = current.length ? current : [{ _key: "blank-output", name: "", description: "" }];
    items.forEach((item, index) => addOutputFields(rows, changes, item, item, index));
    return;
  }
  pairReviewItems(current, proposed, (item) => reviewText(item && item.name).trim()).forEach((pair, index) => {
    if (pair.before && pair.after) addOutputFields(rows, changes, pair.before, mergeOutput(pair.before, pair.after), index);
    else if (pair.before) addReviewWhole(rows, changes, "Prompt", "", "remove-output-" + pair.before._key, "Remove output " + (pair.before.name || index + 1), formatOutput(pair.before), "(removed)", (body) => {
      const item = body.promptModel.outputs.find((output) => output._key === pair.before._key);
      if (item) item._remove = true;
    });
    else {
      const item = normalizeReviewOutput(pair.after);
      addReviewWhole(rows, changes, "Prompt", "", "add-output-" + index, "Add output " + (item.name || ""), "(none)", formatOutput(item), (body) => {
        body.promptModel.outputs.push(normalizeReviewOutput(item));
      });
    }
  });
}

function addOutputFields(rows, changes, before, after, index) {
  const currentText = formatOutput(before);
  const suggestedText = formatOutput(after);
  if (currentText === suggestedText) return;
  const key = before._key;
  const label = "Output: " + (after.name || before.name || ("Output " + (index + 1)));
  addReviewWhole(rows, changes, "Prompt", "", key + "-output", label, currentText, suggestedText, (body) => {
    const item = body.promptModel.outputs.find((output) => output._key === key);
    if (!item) return;
    item.name = after.name;
    item.description = after.description;
  });
}

function addReviewRepos(rows, changes, base, proposed, allow) {
  const section = "Repositories";
  const proposedRepos = Array.isArray(proposed.repos) ? uniqueBy(proposed.repos, (repo) => String((repo && repo.kind) || "").trim()).filter((repo) => allow.repos.has(String(repo.kind || "").trim())) : null;
  if (!proposedRepos) {
    base.repos.forEach((repo) => addRepoFields(rows, changes, repo, repo));
    return;
  }
  pairReviewItems(base.repos, proposedRepos, (repo) => repo.kind).forEach((pair) => {
    if (pair.before && pair.after) addRepoFields(rows, changes, pair.before, mergedRepo(pair.before, pair.after));
    else if (pair.before) addReviewWhole(rows, changes, section, "", "remove-repo-" + pair.before._key, "Remove " + repoTitle(pair.before.kind), formatRepo(pair.before), "(removed)", (body) => {
      const repo = body.repos.find((item) => item._key === pair.before._key);
      if (repo) repo._remove = true;
    });
    else addReviewWhole(rows, changes, section, "", "add-repo-" + pair.after.kind, "Add " + repoTitle(pair.after.kind), "(none)", formatRepo(pair.after), (body) => {
      body.repos.push({
        kind: String(pair.after.kind).trim(),
        description: reviewText(pair.after.description).trim(),
        readonly: !!pair.after.readonly,
      });
    });
  });
}

function addRepoFields(rows, changes, before, after) {
  const block = repoTitle(before.kind);
  addReviewText(rows, changes, "Repositories", block, before._key + "-description", "What the agent does", before.description, after.description, (body, value) => {
    const repo = body.repos.find((item) => item._key === before._key);
    if (repo) repo.description = value;
  });
  const readonly = !!after.readonly;
  addReviewRow(rows, changes, {
    section: "Repositories",
    block,
    key: before._key + "-readonly",
    label: "Readonly",
    before: before.readonly ? "Yes" : "No",
    after: readonly ? "Yes" : "No",
    apply(body) {
      const repo = body.repos.find((item) => item._key === before._key);
      if (repo) repo.readonly = readonly;
    },
  });
}

function addReviewWorks(rows, changes, base, proposed, allow) {
  const section = "Agents Coordination";
  const proposedPeers = Array.isArray(proposed.worksWith)
    ? uniqueBy(proposed.worksWith, (peer) => String((peer && peer.id) || "").trim()).filter((peer) => allow.agents.has(String(peer.id || "").trim()) && peer.id !== base.id)
    : null;
  if (!proposedPeers) {
    base.worksWith.forEach((peer) => addPeerFields(rows, changes, peer, peer));
    return;
  }
  pairReviewItems(base.worksWith, proposedPeers, (peer) => peer.id).forEach((pair) => {
    if (pair.before && pair.after) addPeerFields(rows, changes, pair.before, pair.after);
    else if (pair.before) addReviewWhole(rows, changes, section, "", "remove-peer-" + pair.before._key, "Stop working with " + peerTitle(pair.before.id), formatPeer(pair.before), "(removed)", (body) => {
      const peer = body.worksWith.find((item) => item._key === pair.before._key);
      if (peer) peer._remove = true;
    });
    else addReviewWhole(rows, changes, section, "", "add-peer-" + pair.after.id, "Work with " + peerTitle(pair.after.id), "(none)", formatPeer(pair.after), (body) => {
      body.worksWith.push(cleanPeer(pair.after));
    });
  });
}

function addPeerFields(rows, changes, before, after) {
  const title = peerTitle(before.id);
  const current = before.handoffs || [];
  const proposed = (after.handoffs || []).map((pair, index) => mergeHandoff(current[index], pair));
  const count = Math.max(current.length, proposed.length);
  if (!count) {
    addReviewRow(rows, changes, {
      section: "Agents Coordination",
      block: title,
      key: before._key + "-empty",
      label: "Messages",
      before: "None",
      after: "None",
      apply() {},
    });
    return;
  }
  for (let index = 0; index < count; index++) {
    const handoff = current[index];
    const next = proposed[index];
    const block = "Message " + (index + 1) + " to " + title;
    if (handoff && next) addHandoffFields(rows, changes, before.id, handoff, next, block);
    else if (handoff) addReviewWhole(rows, changes, "Agents Coordination", "", "remove-handoff-" + handoff._key, "Remove message " + (index + 1) + " to " + title, formatHandoff(handoff), "(removed)", (body) => {
      const pair = findHandoff(body, before.id, handoff._key);
      if (pair) pair._remove = true;
    });
    else addReviewWhole(rows, changes, "Agents Coordination", "", "add-handoff-" + before._key + "-" + index, "Add message " + (index + 1) + " to " + title, "(none)", formatHandoff(next), (body) => {
      const peer = body.worksWith.find((item) => item.id === before.id && !item._remove);
      if (peer) peer.handoffs.push(cleanHandoff(next));
    });
  }
}

function addHandoffFields(rows, changes, peerId, before, after, block) {
  const key = before._key;
  addReviewText(rows, changes, "Agents Coordination", block, key + "-when", "Send when", before.when, after.when, (body, value) => {
    const pair = findHandoff(body, peerId, key);
    if (pair) pair.when = value;
  });
  addReviewText(rows, changes, "Agents Coordination", block, key + "-send", "What to send", before.send, after.send, (body, value) => {
    const pair = findHandoff(body, peerId, key);
    if (pair) pair.send = value;
  });
  addReviewText(rows, changes, "Agents Coordination", block, key + "-reply", "Report back", before.reply, after.reply, (body, value) => {
    const pair = findHandoff(body, peerId, key);
    if (pair) pair.reply = value;
  });
  const loops = reviewLoops(after.maxLoops);
  addReviewRow(rows, changes, {
    section: "Agents Coordination",
    block,
    key: key + "-loops",
    label: "Max loops",
    before: String(before.maxLoops || 0),
    after: String(loops),
    apply(body) {
      const pair = findHandoff(body, peerId, key);
      if (pair) pair.maxLoops = loops;
    },
  });
}

function addReviewMcps(rows, changes, base, proposed, allow) {
  const section = "MCP Servers";
  const proposedMcps = Array.isArray(proposed.mcps)
    ? uniqueBy(proposed.mcps, (item) => String((item && item.id) || "").trim()).filter((item) => allow.mcps.has(String(item.id || "").trim()))
    : null;
  if (!proposedMcps) {
    base.mcps.forEach((item) => addMcpFields(rows, changes, item, item));
    return;
  }
  pairReviewItems(base.mcps, proposedMcps, (item) => item.id).forEach((pair) => {
    if (pair.before && pair.after) addMcpFields(rows, changes, pair.before, mergeMcp(pair.before, pair.after));
    else if (pair.before) addReviewWhole(rows, changes, section, "", "remove-mcp-" + pair.before._key, "Remove " + useName("mcps", pair.before.id), formatMcp(pair.before), "(removed)", (body) => {
      const item = body.mcps.find((mcp) => mcp._key === pair.before._key);
      if (item) item._remove = true;
    });
    else addReviewWhole(rows, changes, section, "", "add-mcp-" + pair.after.id, "Add " + useName("mcps", pair.after.id), "(none)", formatMcp(pair.after), (body) => {
      body.mcps.push(cleanMcp(pair.after));
    });
  });
}

function addMcpFields(rows, changes, before, after) {
  const block = useName("mcps", before.id);
  addReviewText(rows, changes, "MCP Servers", block, before._key + "-description", "How the agent uses it", before.description, after.description, (body, value) => {
    const item = body.mcps.find((mcp) => mcp._key === before._key);
    if (item) item.description = value;
  });
  const beforePlace = placeText(before);
  const afterPlace = placeText(after);
  if (beforePlace || afterPlace) {
    addReviewRow(rows, changes, {
      section: "MCP Servers",
      block,
      key: before._key + "-place",
      label: "Place",
      before: beforePlace,
      after: afterPlace,
      apply(body) {
        const item = body.mcps.find((mcp) => mcp._key === before._key);
        if (!item) return;
        for (const key of reviewPlaceKeys) item[key] = after[key] || "";
      },
    });
  }
}

function addReviewTools(rows, changes, base, proposed, allow) {
  const section = "Tools";
  const proposedTools = Array.isArray(proposed.tools)
    ? uniqueBy(proposed.tools, (item) => String((item && item.id) || "").trim()).filter((item) => allow.tools.has(String(item.id || "").trim()))
    : null;
  if (!proposedTools) {
    base.tools.forEach((item) => {
      addReviewRow(rows, changes, {
        section,
        key: item._key,
        label: "Tool",
        before: useName("tools", item.id),
        after: useName("tools", item.id),
        apply() {},
      });
    });
    return;
  }
  pairReviewItems(base.tools, proposedTools, (item) => item.id).forEach((pair) => {
    if (pair.before && pair.after) {
      addReviewRow(rows, changes, {
        section,
        key: pair.before._key,
        label: "Tool",
        before: useName("tools", pair.before.id),
        after: useName("tools", pair.after.id),
        apply() {},
      });
    } else if (pair.before) {
      addReviewWhole(rows, changes, section, "", "remove-tool-" + pair.before._key, "Remove " + useName("tools", pair.before.id), useName("tools", pair.before.id), "(removed)", (body) => {
        const item = body.tools.find((tool) => tool._key === pair.before._key);
        if (item) item._remove = true;
      });
    } else {
      addReviewWhole(rows, changes, section, "", "add-tool-" + pair.after.id, "Add " + useName("tools", pair.after.id), "(none)", useName("tools", pair.after.id), (body) => {
        body.tools.push({ id: String(pair.after.id).trim() });
      });
    }
  });
}

function addReviewWhole(rows, changes, section, block, key, label, before, after, apply) {
  addReviewRow(rows, changes, { section, block, key, label, before, after, apply });
}

function pairReviewItems(current, proposed, nameOf) {
  const currentKeys = occurrenceKeys(current, nameOf);
  const proposedKeys = occurrenceKeys(proposed, nameOf);
  const used = new Set();
  const pairs = [];
  current.forEach((item, index) => {
    const found = proposedKeys.findIndex((key, at) => !used.has(at) && key === currentKeys[index]);
    if (found >= 0) {
      used.add(found);
      pairs.push({ before: item, after: proposed[found] });
    } else {
      pairs.push({ before: item, after: null });
    }
  });
  proposed.forEach((item, index) => {
    if (!used.has(index)) pairs.push({ before: null, after: item });
  });
  return pairs;
}

function occurrenceKeys(items, nameOf) {
  const seen = new Map();
  return items.map((item) => {
    const name = String(nameOf(item) || "").trim() || "(unnamed)";
    const count = (seen.get(name) || 0) + 1;
    seen.set(name, count);
    return name + "\0" + count;
  });
}

function uniqueBy(items, keyOf) {
  const seen = new Set();
  const out = [];
  for (const item of items || []) {
    const key = keyOf(item);
    if (!key || seen.has(key)) continue;
    seen.add(key);
    out.push(item);
  }
  return out;
}

function hasReviewKey(item, keys) {
  return !!item && keys.some((key) => item[key] != null && typeof item[key] !== "object");
}

function mergeInput(current, proposed) {
  if (!current || typeof proposed === "string") return normalizeReviewInput(proposed);
  proposed = proposed || {};
  const nameKeys = ["name", "title", "label"];
  const textKeys = ["description", "text", "content", "body", "detail"];
  return {
    name: hasReviewKey(proposed, nameKeys) ? firstReviewText(proposed, nameKeys) : current.name,
    description: hasReviewKey(proposed, textKeys) ? firstReviewText(proposed, textKeys) : current.description,
    defaultValue: proposed.defaultValue == null && proposed.default == null
      ? current.defaultValue
      : reviewText(proposed.defaultValue != null ? proposed.defaultValue : proposed.default).trim(),
    required: proposed.required == null ? !!current.required : reviewRequired(proposed.required),
  };
}

function mergeOutput(current, proposed) {
  if (!current || typeof proposed === "string") return normalizeReviewOutput(proposed);
  proposed = proposed || {};
  const nameKeys = ["name", "title", "label"];
  const textKeys = ["description", "text", "content", "body", "detail"];
  return {
    name: hasReviewKey(proposed, nameKeys) ? firstReviewText(proposed, nameKeys) : current.name,
    description: hasReviewKey(proposed, textKeys) ? firstReviewText(proposed, textKeys) : current.description,
  };
}

function firstReviewText(item, keys) {
  if (typeof item === "string") return reviewText(item).trim();
  for (const key of keys) {
    if (!item || item[key] == null || typeof item[key] === "object") continue;
    const text = reviewText(item[key]).trim();
    if (text) return text;
  }
  return "";
}

function reviewRequired(value) {
  if (typeof value === "string") {
    const text = value.trim().toLowerCase();
    if (!text || text === "no" || text === "false" || text === "0") return false;
    return true;
  }
  return !!value;
}

function normalizeReviewInput(item) {
  if (typeof item === "string") return { name: reviewText(item).trim(), description: "", defaultValue: "", required: false };
  item = item || {};
  return {
    name: firstReviewText(item, ["name", "title", "label"]),
    description: firstReviewText(item, ["description", "text", "content", "body", "detail"]),
    defaultValue: reviewText(item.defaultValue != null ? item.defaultValue : item.default).trim(),
    required: reviewRequired(item.required),
  };
}

function normalizeReviewOutput(item) {
  if (typeof item === "string") return { name: reviewText(item).trim(), description: "" };
  item = item || {};
  return {
    name: firstReviewText(item, ["name", "title", "label"]),
    description: firstReviewText(item, ["description", "text", "content", "body", "detail"]),
  };
}

function mergedRepo(current, proposed) {
  return {
    kind: current.kind,
    description: proposed.description == null ? current.description : reviewText(proposed.description),
    readonly: proposed.readonly == null ? current.readonly : !!proposed.readonly,
  };
}

function mergeHandoff(current, proposed) {
  proposed = proposed || {};
  return {
    when: proposed.when == null ? (current ? current.when : "") : reviewText(proposed.when),
    send: proposed.send == null ? (current ? current.send : "") : reviewText(proposed.send),
    reply: proposed.reply == null ? (current ? current.reply : "") : reviewText(proposed.reply),
    maxLoops: proposed.maxLoops == null ? (current ? current.maxLoops : 0) : reviewLoops(proposed.maxLoops),
  };
}

function mergeMcp(current, proposed) {
  const next = {
    id: current.id,
    description: proposed.description == null ? current.description : reviewText(proposed.description),
  };
  for (const key of reviewPlaceKeys) next[key] = proposed[key] == null ? (current[key] || "") : reviewText(proposed[key]).trim();
  return next;
}

function cleanPeer(peer) {
  return {
    id: String(peer.id).trim(),
    handoffs: (peer.handoffs || []).map((pair) => cleanHandoff(mergeHandoff(null, pair))).filter((pair) => pair.when || pair.send),
  };
}

function cleanHandoff(pair) {
  return {
    when: reviewText(pair.when).trim(),
    send: reviewText(pair.send).trim(),
    reply: reviewText(pair.reply).trim(),
    maxLoops: reviewLoops(pair.maxLoops),
  };
}

function cleanMcp(item) {
  const mcp = { id: String(item.id).trim(), description: reviewText(item.description).trim() };
  for (const key of reviewPlaceKeys) if (item[key]) mcp[key] = reviewText(item[key]).trim();
  return mcp;
}

function reviewLoops(value) {
  const count = Math.trunc(Number(value));
  return count >= 1 && count <= maxLoopsLimit ? count : 0;
}

function findHandoff(body, peerId, key) {
  const peer = body.worksWith.find((item) => item.id === peerId && !item._remove);
  if (!peer) return null;
  return (peer.handoffs || []).find((pair) => pair._key === key) || null;
}

function peerTitle(id) {
  const agent = agentById(id);
  return (agent && (agent.title || agent.name)) || id;
}

function useName(listName, id) {
  const list = (state.data && state.data[listName]) || [];
  const found = list.find((item) => item.id === id);
  return (found && found.name) || id;
}

function formatInput(item) {
  item = item || {};
  return [
    "Name: " + reviewText(item.name).trim(),
    "Description: " + reviewText(item.description).trim(),
    "Default value: " + reviewText(item.defaultValue).trim(),
    "Required: " + (item.required ? "Yes" : "No"),
  ].join("\n");
}

function formatOutput(item) {
  item = item || {};
  return [
    "Name: " + reviewText(item.name).trim(),
    "Description: " + reviewText(item.description).trim(),
  ].join("\n");
}

function formatRepo(repo) {
  return [
    "Repository: " + repoTitle(repo.kind),
    "What the agent does: " + (repo.description || ""),
    "Readonly: " + (repo.readonly ? "Yes" : "No"),
  ].join("\n");
}

function formatHandoff(pair) {
  return [
    "Send when: " + (pair.when || ""),
    "What to send: " + (pair.send || ""),
    "Report back: " + (pair.reply || ""),
    "Max loops: " + reviewLoops(pair.maxLoops),
  ].join("\n");
}

function formatPeer(peer) {
  const messages = (peer.handoffs || []).map((pair, index) => "Message " + (index + 1) + "\n" + formatHandoff(mergeHandoff(null, pair)));
  return messages.length ? messages.join("\n\n") : "No messages";
}

function formatMcp(item) {
  const lines = ["How the agent uses it: " + (item.description || "")];
  const place = placeText(item);
  if (place) lines.push(place);
  return lines.join("\n");
}

function placeText(item) {
  const lines = [];
  const board = item.boardName || item.boardId;
  const space = item.spaceName || item.spaceKey || item.spaceId;
  const parent = item.parentTitle || item.parentId;
  if (board) lines.push("Board: " + board);
  if (space) lines.push("Space: " + space);
  if (parent) lines.push("Parent page: " + parent);
  return lines.join("\n");
}

function reviewPayload(entry) {
  const body = structuredClone(entry.base);
  for (const change of entry.changes) {
    if (change.accept) change.apply(body);
  }
  if (body.name !== entry.originalName && body.promptModel.title === entry.originalName) {
    body.promptModel.title = body.name;
  }
  body.promptModel.inputs = body.promptModel.inputs.filter((item) => !item._remove);
  body.promptModel.outputs = body.promptModel.outputs.filter((item) => !item._remove);
  const worksWith = body.worksWith.filter((peer) => !peer._remove).map((peer) => ({
    id: peer.id,
    handoffs: (peer.handoffs || []).filter((pair) => !pair._remove).map((pair) => ({
      when: reviewText(pair.when).trim(),
      send: reviewText(pair.send).trim(),
      reply: reviewText(pair.reply).trim(),
      maxLoops: reviewText(pair.reply).trim() ? reviewLoops(pair.maxLoops) : 0,
    })),
  }));
  return {
    id: body.id,
    name: reviewText(body.name).trim(),
    description: reviewText(body.description).trim(),
    category: reviewText(body.category).trim(),
    enabled: body.enabled !== false,
    tool: body.tool,
    model: body.model,
    repos: body.repos.filter((repo) => !repo._remove).map((repo) => ({
      kind: repo.kind,
      description: reviewText(repo.description).trim(),
      readonly: !!repo.readonly,
    })),
    worksWith,
    mcps: body.mcps.filter((item) => !item._remove).map((item) => {
      const row = { id: item.id, description: reviewText(item.description).trim() };
      for (const key of reviewPlaceKeys) {
        const value = reviewText(item[key]).trim();
        if (value) row[key] = value;
      }
      return row;
    }),
    tools: body.tools.filter((item) => !item._remove).map((item) => ({ id: item.id })),
    prompt: compileAgentPrompt(body.promptModel, body.name).trim(),
  };
}

async function applyAgentReview() {
  const chosen = reviewEntries.filter((entry) => entry.changes.some((change) => change.accept));
  if (!chosen.length) {
    reviewError("Choose a field to update, or press Cancel to leave every agent as it is.");
    return;
  }
  const button = document.querySelector("#agent-review-apply");
  button.disabled = true;
  reviewError("");
  let data = null;
  try {
    for (const entry of chosen) {
      const payload = reviewPayload(entry);
      const problem = missingHandoff(payload.worksWith);
      if (problem) {
        reviewError((entry.title || entry.id) + ": " + problem.message);
        if (data) {
          render(data);
          showTab("agents");
        }
        return;
      }
      data = await api("/api/agents/" + encodeURIComponent(entry.id), {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
    }
    render(data);
    showTab("agents");
    clearSavedReview();
    document.querySelector("#agent-review-dialog").close();
    banner("Updated " + chosen.length + (chosen.length === 1 ? " agent." : " agents."));
  } catch (err) {
    if (data) {
      render(data);
      showTab("agents");
    }
    reviewError(err.message);
  } finally {
    button.disabled = false;
  }
}

document.querySelector("#agent-review-tool").addEventListener("change", () => {
  const tool = document.querySelector("#agent-review-tool");
  const model = document.querySelector("#agent-review-model");
  model.dataset.previousModel = model.value;
  refreshModels(model, tool.value);
});

document.querySelector("#agent-review-start").addEventListener("click", () => {
  startAgentReview();
});

document.querySelector("#agent-review-apply").addEventListener("click", () => {
  applyAgentReview();
});

function reviewResultOnScreen() {
  if (reviewRun) return false;
  const setup = document.querySelector("#agent-review-setup");
  return !!(reviewDraft && setup && setup.hidden);
}

function confirmLeaveReview() {
  const dialog = document.querySelector("#agent-review-leave-dialog");
  if (dialog.open) return;
  let settled = false;
  const finish = (choice) => {
    if (settled) return;
    settled = true;
    dialog.removeEventListener("close", onClose);
    if (dialog.open) dialog.close();
    if (choice === "keep") {
      rememberReviewAccepts();
      document.querySelector("#agent-review-dialog").close();
      return;
    }
    if (choice === "discard") {
      reviewDismiss = "cancel";
      document.querySelector("#agent-review-dialog").close();
    }
  };
  const onClose = () => finish("back");
  dialog.addEventListener("close", onClose);
  document.querySelector("#agent-review-keep").onclick = () => finish("keep");
  document.querySelector("#agent-review-discard").onclick = () => finish("discard");
  dialog.showModal();
}

document.querySelector("#agent-review-cancel").addEventListener("click", () => {
  if (reviewResultOnScreen()) {
    confirmLeaveReview();
    return;
  }
  reviewDismiss = "cancel";
  document.querySelector("#agent-review-dialog").close();
});

document.querySelector("#agent-review-dialog").addEventListener("cancel", (event) => {
  event.preventDefault();
});

document.querySelector("#agent-review-dialog").addEventListener("keydown", (event) => {
  if (event.key !== "Escape") return;
  event.preventDefault();
  event.stopPropagation();
});

document.querySelector("#agent-review-dialog").addEventListener("close", () => {
  const why = reviewDismiss;
  reviewDismiss = "";
  if (why === "cancel") {
    stopAgentReview();
    clearSavedReview();
  }
});

window.addEventListener("pagehide", () => {
  if (!reviewRun) return;
  kikiFetch("/api/agents/review/cancel", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
    keepalive: true,
  }).catch(() => {});
});
