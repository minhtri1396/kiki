//! Plan usage read from each installed AI tool's own CLI.
//!
//! A tool with no CLI on PATH is left out. Cursor prints plan usage as JSON (`cursor-agent usage --json`).
//! Claude has no usage subcommand; `claude -p /usage` is a local command that prints plan bars as prose when
//! the CLI is signed in, and session cost when it is not. Codex and Gemini have no command that prints plan
//! quota, so an installed copy is reported as unsupported instead of being scraped another way.

use std::process::Command;
use std::time::Duration;

use anyhow::{anyhow, Result};
use kiki_aitool::AiTool;
use kiki_util::Ctx;
use serde::Serialize;
use serde_json::Value;

use crate::api_error::ApiError;
use crate::controller::Controller;
use crate::http::{write_json, Response, Router};
use crate::Server;

/// `GET /api/ai-usage`.
pub(crate) struct UsageController;

impl Controller for UsageController {
    fn register(router: &mut Router<Server>) {
        router.api("GET /api/ai-usage", |_, req| usage_reply(req.query_get("tool")));
    }
}

fn usage_reply(tool: &str) -> Result<Response, ApiError> {
    let report = match tool.trim() {
        "" => collect(),
        id => collect_one(id).map_err(ApiError::bad_request)?,
    };
    Ok(write_json(200, &report))
}

/// One installed AI tool and whatever plan usage its CLI printed.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToolUsage {
    id: String,
    name: String,
    /// `ok` when the CLI printed plan quota, `unavailable` when it ran but did not, `unsupported` when it has no such command.
    status: String,
    plan: String,
    period: String,
    used_percent: Option<f64>,
    remaining_percent: Option<f64>,
    resets_at: String,
    pay_as_you_go: String,
    detail: String,
    windows: Vec<UsageWindow>,
    /// The provider page that shows this tool's usage. The console opens only this exact address.
    url: String,
}

/// One quota window: a session, a week, or a whole plan.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct UsageWindow {
    label: String,
    used_percent: f64,
    remaining_percent: f64,
    /// An ISO timestamp from Cursor, or the reset phrase Claude printed.
    resets: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct UsageReport {
    tools: Vec<ToolUsage>,
}

/// What one CLI run printed.
struct CliText {
    success: bool,
    stdout: String,
    stderr: String,
}

/// The machine seam. Tests pass a fake so the suite never starts a real CLI.
trait UsageCli: Sync {
    fn installed(&self, binary: &str) -> bool;
    fn run(&self, binary: &str, args: &[&str]) -> Result<CliText>;
}

struct RealCli;

impl UsageCli for RealCli {
    fn installed(&self, binary: &str) -> bool {
        kiki_util::look_path(binary).is_some()
    }

    fn run(&self, binary: &str, args: &[&str]) -> Result<CliText> {
        let ctx = Ctx::background().with_timeout(Duration::from_secs(25));
        let mut cmd = Command::new(binary);
        // A temp directory keeps Claude from loading this workspace's settings and hooks.
        cmd.args(args).current_dir(std::env::temp_dir());
        let output = kiki_util::run_output(&ctx, &mut cmd).map_err(|err| anyhow!("{binary}: {err}"))?;
        Ok(CliText {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

/// Usage for every installed AI tool, in the order Settings lists them.
fn collect() -> UsageReport {
    report(&RealCli)
}

/// Usage for one tool. An id this app does not know is an error. A known tool that is not installed is an empty list.
fn collect_one(id: &str) -> Result<UsageReport, String> {
    report_one(&RealCli, id)
}

fn report_one(cli: &dyn UsageCli, id: &str) -> Result<UsageReport, String> {
    let tool = AiTool::parse(id.trim()).ok_or_else(|| "Unknown AI tool.".to_string())?;
    if !cli.installed(tool.binary()) {
        return Ok(UsageReport { tools: Vec::new() });
    }
    Ok(UsageReport {
        tools: vec![read_tool(cli, tool)],
    })
}

fn report(cli: &dyn UsageCli) -> UsageReport {
    let tools = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for tool in AiTool::ALL {
            if cli.installed(tool.binary()) {
                handles.push((tool, scope.spawn(move || read_tool(cli, tool))));
            }
        }
        handles
            .into_iter()
            .map(|(tool, handle)| {
                handle
                    .join()
                    .unwrap_or_else(|_| unavailable(tool, "Usage check stopped unexpectedly."))
            })
            .collect()
    });
    UsageReport { tools }
}

fn read_tool(cli: &dyn UsageCli, tool: AiTool) -> ToolUsage {
    match tool {
        AiTool::Cursor => read_cursor(cli),
        AiTool::Claude => read_claude(cli),
        AiTool::Codex | AiTool::Gemini => unsupported(tool),
    }
}

const CURSOR_ARGS: &[&str] = &["usage", "--json"];
const CLAUDE_AUTH_ARGS: &[&str] = &["auth", "status"];
const CLAUDE_USAGE_ARGS: &[&str] = &[
    "-p",
    "/usage",
    "--no-session-persistence",
    "--output-format",
    "json",
    "--permission-mode",
    "dontAsk",
];

fn read_cursor(cli: &dyn UsageCli) -> ToolUsage {
    match cli.run(AiTool::Cursor.binary(), CURSOR_ARGS) {
        Ok(text) => cursor_usage(&text),
        Err(err) => unavailable(
            AiTool::Cursor,
            &explain("Cursor CLI did not print plan usage.", &err.to_string()),
        ),
    }
}

fn read_claude(cli: &dyn UsageCli) -> ToolUsage {
    match cli.run(AiTool::Claude.binary(), CLAUDE_AUTH_ARGS) {
        Ok(text) if !text.success => claude_usage(cli, &explain("Claude CLI auth check failed.", &failure_text(&text))),
        Ok(text) if claude_logged_out(&text.stdout) => unavailable(
            AiTool::Claude,
            "Claude CLI is installed and not signed in, so it cannot report plan quota.",
        ),
        Ok(_) => claude_usage(cli, ""),
        Err(err) => claude_usage(cli, &explain("Claude CLI could not read usage.", &err.to_string())),
    }
}

/// `note` is kept only when `/usage` itself does not print plan bars.
fn claude_usage(cli: &dyn UsageCli, note: &str) -> ToolUsage {
    let text = match cli.run(AiTool::Claude.binary(), CLAUDE_USAGE_ARGS) {
        Ok(text) => text,
        Err(err) => {
            let detail = match note.is_empty() {
                true => explain("Claude CLI could not read usage.", &err.to_string()),
                false => note.to_string(),
            };
            return unavailable(AiTool::Claude, &detail);
        }
    };
    let Some(value) = json_value(&text.stdout) else {
        return unavailable(AiTool::Claude, &claude_miss(&text, note));
    };
    if value.get("is_error").and_then(Value::as_bool) == Some(true) {
        let result = value.get("result").and_then(Value::as_str).unwrap_or("");
        let detail = explain("Claude CLI could not read usage.", result);
        return unavailable(AiTool::Claude, &detail);
    }
    let result = value.get("result").and_then(Value::as_str).unwrap_or("");
    let windows = usage_lines(result);
    if windows.is_empty() {
        return unavailable(AiTool::Claude, &claude_miss(&text, note));
    }
    let mut row = blank(AiTool::Claude);
    row.windows = windows;
    apply_single_window(&mut row);
    row.status = "ok".to_string();
    row
}

fn claude_miss(text: &CliText, note: &str) -> String {
    if !note.is_empty() {
        return note.to_string();
    }
    explain("Claude CLI did not print a plan quota.", &failure_text(text))
}

fn claude_logged_out(stdout: &str) -> bool {
    json_value(stdout)
        .and_then(|value| value.get("loggedIn").and_then(Value::as_bool))
        .is_some_and(|logged_in| !logged_in)
}

fn cursor_usage(text: &CliText) -> ToolUsage {
    let Some(value) = json_value(&text.stdout) else {
        return unavailable(AiTool::Cursor, &cursor_miss(text));
    };
    let status = value.get("status").and_then(Value::as_str).unwrap_or("ok");
    if !status.eq_ignore_ascii_case("ok") {
        return unavailable(AiTool::Cursor, &cursor_error(&value, text));
    }
    let mut row = blank(AiTool::Cursor);
    row.plan = value
        .get("plan")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    row.period = sentence_case(value.get("period").and_then(Value::as_str).unwrap_or(""));
    row.pay_as_you_go = pay_mode(&value);
    row.detail = note_value(value.get("partialFailure"));
    row.windows = cursor_windows(&value, &row.period);
    if row.windows.is_empty() {
        return unavailable(AiTool::Cursor, &cursor_miss(text));
    }
    apply_single_window(&mut row);
    row.status = "ok".to_string();
    row
}

/// One plan percent, or the two legacy pools when the CLI prints both.
/// `autoPercentUsed` is Cursor Models and `apiPercentUsed` is Other Models. The single `usedPercent` is used
/// only when those pools are absent, because it is the whole plan rather than one of the two pools.
fn cursor_windows(value: &Value, period: &str) -> Vec<UsageWindow> {
    let resets = value
        .get("resetsAt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let mut windows = Vec::new();
    if let Some(list) = value.get("pools").and_then(Value::as_array) {
        for item in list {
            if let Some(window) = named_pool(item, &resets) {
                windows.push(window);
            }
        }
    }
    if let Some(plan) = value.get("planUsage").filter(|item| item.is_object()) {
        push_pool(
            &mut windows,
            plan,
            &["autoPercentUsed", "cursorModels"],
            "Cursor Models",
            &resets,
        );
        push_pool(
            &mut windows,
            plan,
            &["apiPercentUsed", "otherModels"],
            "Other Models",
            &resets,
        );
    }
    push_pool(
        &mut windows,
        value,
        &["autoPercentUsed", "cursorModels"],
        "Cursor Models",
        &resets,
    );
    push_pool(
        &mut windows,
        value,
        &["apiPercentUsed", "otherModels"],
        "Other Models",
        &resets,
    );
    if windows.is_empty() {
        if let Some(used) = finite_percent(value.get("usedPercent")) {
            let label = if period.is_empty() {
                "Plan".to_string()
            } else {
                format!("{period} plan")
            };
            windows.push(usage_window(label, used, &resets));
        }
    }
    windows
}

fn push_pool(windows: &mut Vec<UsageWindow>, value: &Value, keys: &[&str], label: &str, resets: &str) {
    if windows.iter().any(|item| item.label == label) {
        return;
    }
    for key in keys {
        let Some(used) = finite_percent(percent_at(value, key)) else {
            continue;
        };
        windows.push(usage_window(label.to_string(), used, resets));
        return;
    }
}

fn percent_at<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    let direct = value.get(key)?;
    if direct.is_number() {
        return Some(direct);
    }
    direct.get("usedPercent").or_else(|| direct.get("used"))
}

fn named_pool(item: &Value, resets: &str) -> Option<UsageWindow> {
    let label = item
        .get("label")
        .or_else(|| item.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if label.is_empty() {
        return None;
    }
    let used = finite_percent(item.get("usedPercent"))?;
    let own = item.get("resetsAt").and_then(Value::as_str).unwrap_or("").trim();
    let resets = if own.is_empty() { resets } else { own };
    Some(usage_window(pool_label(label), used, resets))
}

fn pool_label(label: &str) -> String {
    if label.eq_ignore_ascii_case("cursor models") || label.eq_ignore_ascii_case("auto") {
        "Cursor Models".to_string()
    } else if label.eq_ignore_ascii_case("other models") || label.eq_ignore_ascii_case("api") {
        "Other Models".to_string()
    } else {
        label.to_string()
    }
}

fn usage_window(label: String, used: f64, resets: &str) -> UsageWindow {
    UsageWindow {
        label,
        used_percent: used,
        remaining_percent: remaining(used),
        resets: resets.to_string(),
    }
}

fn finite_percent(value: Option<&Value>) -> Option<f64> {
    value.and_then(Value::as_f64).filter(|n| n.is_finite() && *n >= 0.0)
}

fn cursor_error(value: &Value, text: &CliText) -> String {
    json_message(value).unwrap_or_else(|| cursor_miss(text))
}

fn cursor_miss(text: &CliText) -> String {
    explain("Cursor CLI did not print plan usage.", &failure_text(text))
}

/// Lines shaped like `Current session: 60% used · resets Aug 10 at 8:59pm`.
fn usage_lines(text: &str) -> Vec<UsageWindow> {
    let mut windows = Vec::new();
    for line in text.lines() {
        let Some((label, rest)) = line.trim().split_once(':') else {
            continue;
        };
        let label = label.trim();
        let rest = rest.trim();
        if label.is_empty() || label.len() > 80 {
            continue;
        }
        let Some(mark) = rest.find('%') else { continue };
        let Ok(used) = rest[..mark].trim().parse::<f64>() else {
            continue;
        };
        if !used.is_finite() || used < 0.0 {
            continue;
        }
        let after = rest[mark + 1..].trim();
        if !after.to_ascii_lowercase().starts_with("used") {
            continue;
        }
        let tail = after[4..].trim().trim_start_matches(['·', '•', '-', '|', ':']).trim();
        let resets = tail
            .strip_prefix("resets")
            .or_else(|| tail.strip_prefix("Resets"))
            .unwrap_or("")
            .trim()
            .to_string();
        windows.push(UsageWindow {
            label: label.to_string(),
            used_percent: used,
            remaining_percent: remaining(used),
            resets,
        });
    }
    windows
}

fn apply_single_window(row: &mut ToolUsage) {
    if row.windows.len() == 1 {
        row.used_percent = Some(row.windows[0].used_percent);
        row.remaining_percent = Some(row.windows[0].remaining_percent);
        row.resets_at = row.windows[0].resets.clone();
    }
}

fn remaining(used: f64) -> f64 {
    (100.0 - used).clamp(0.0, 100.0)
}

fn pay_mode(value: &Value) -> String {
    let mode = value
        .get("payAsYouGo")
        .and_then(|item| item.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if mode.is_empty() || mode.eq_ignore_ascii_case("disabled") || mode.eq_ignore_ascii_case("off") {
        String::new()
    } else {
        mode.to_string()
    }
}

fn sentence_case(text: &str) -> String {
    let text = text.trim();
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

fn json_value(text: &str) -> Option<Value> {
    let text = text.trim();
    if let Ok(value) = serde_json::from_str::<Value>(text) {
        return Some(value);
    }
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str(&text[start..=end]).ok()
}

fn note_value(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => human_line(text).unwrap_or_default(),
        Some(item @ (Value::Object(_) | Value::Array(_))) => json_message(item).unwrap_or_default(),
        _ => String::new(),
    }
}

/// A short reason. A JSON blob is never copied onto the card; only a message field inside it is.
fn explain(fallback: &str, text: &str) -> String {
    human_line(text).unwrap_or_else(|| fallback.to_string())
}

fn human_line(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if json_blob(text) {
        return json_value(text).as_ref().and_then(json_message);
    }
    Some(brief(text))
}

fn json_message(value: &Value) -> Option<String> {
    for key in ["message", "error", "detail"] {
        let Some(message) = value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if json_blob(message) {
            continue;
        }
        return Some(brief(message));
    }
    None
}

fn json_blob(text: &str) -> bool {
    let text = text.trim();
    (text.starts_with('{') && text.ends_with('}')) || (text.starts_with('[') && text.ends_with(']'))
}

fn failure_text(text: &CliText) -> String {
    let err = text.stderr.trim();
    if !err.is_empty() {
        return err.to_string();
    }
    text.stdout.trim().to_string()
}

fn brief(text: &str) -> String {
    let flat = text.trim().replace('\n', " ");
    let mut chars = flat.chars();
    let short: String = chars.by_ref().take(240).collect();
    match chars.next() {
        Some(_) => format!("{short}…"),
        None => short,
    }
}

/// The provider page for this tool's plan usage.
pub(crate) fn usage_page(tool: AiTool) -> &'static str {
    match tool {
        AiTool::Cursor => "https://cursor.com/dashboard/usage",
        AiTool::Claude => "https://claude.ai/settings/usage",
        AiTool::Codex => "https://chatgpt.com/codex/settings/usage",
        AiTool::Gemini => "https://aistudio.google.com/usage",
    }
}

/// Whether `raw` is one of the usage pages, with nothing added after it.
pub(crate) fn is_usage_page(raw: &str) -> bool {
    let page = raw.trim();
    AiTool::ALL.iter().any(|tool| usage_page(*tool) == page)
}

fn title(tool: AiTool) -> &'static str {
    match tool {
        AiTool::Cursor => "Cursor",
        AiTool::Claude => "Claude",
        AiTool::Codex => "Codex",
        AiTool::Gemini => "Gemini",
    }
}

fn blank(tool: AiTool) -> ToolUsage {
    ToolUsage {
        id: tool.id().to_string(),
        name: title(tool).to_string(),
        status: String::new(),
        plan: String::new(),
        period: String::new(),
        used_percent: None,
        remaining_percent: None,
        resets_at: String::new(),
        pay_as_you_go: String::new(),
        detail: String::new(),
        windows: Vec::new(),
        url: usage_page(tool).to_string(),
    }
}

fn unavailable(tool: AiTool, detail: &str) -> ToolUsage {
    let mut row = blank(tool);
    row.status = "unavailable".to_string();
    row.detail = detail.to_string();
    row
}

fn unsupported(tool: AiTool) -> ToolUsage {
    let mut row = unavailable(
        tool,
        &format!("{} CLI has no command that prints plan quota.", title(tool)),
    );
    row.status = "unsupported".to_string();
    row
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    struct FakeCli {
        installed: &'static [&'static str],
        answers: HashMap<String, Result<CliText, String>>,
        calls: Mutex<Vec<String>>,
    }

    impl FakeCli {
        fn new(installed: &'static [&'static str]) -> FakeCli {
            FakeCli {
                installed,
                answers: HashMap::new(),
                calls: Mutex::new(Vec::new()),
            }
        }

        fn answer(mut self, command: &str, stdout: &str) -> FakeCli {
            self.answers.insert(
                command.to_string(),
                Ok(CliText {
                    success: true,
                    stdout: stdout.to_string(),
                    stderr: String::new(),
                }),
            );
            self
        }

        fn fail(mut self, command: &str, stderr: &str) -> FakeCli {
            self.answers.insert(
                command.to_string(),
                Ok(CliText {
                    success: false,
                    stdout: String::new(),
                    stderr: stderr.to_string(),
                }),
            );
            self
        }
    }

    impl UsageCli for FakeCli {
        fn installed(&self, binary: &str) -> bool {
            self.installed.contains(&binary)
        }

        fn run(&self, binary: &str, args: &[&str]) -> Result<CliText> {
            let command = format!("{binary} {}", args.join(" "));
            self.calls.lock().expect("calls").push(command.clone());
            match self.answers.get(&command) {
                Some(Ok(text)) => Ok(CliText {
                    success: text.success,
                    stdout: text.stdout.clone(),
                    stderr: text.stderr.clone(),
                }),
                Some(Err(err)) => Err(anyhow!("{err}")),
                None => Err(anyhow!("unexpected command {command}")),
            }
        }
    }

    fn calls(cli: &FakeCli) -> Vec<String> {
        cli.calls.lock().expect("calls").clone()
    }

    #[test]
    fn cursor_json_becomes_used_and_remaining() {
        let cli = FakeCli::new(&["cursor-agent"]).answer(
            "cursor-agent usage --json",
            r#"{"status":"ok","plan":"Pro+","period":"monthly","usedPercent":25.5,"resetsAt":"2027-01-01T03:03:01Z","payAsYouGo":{"mode":"disabled"},"partialFailure":null}"#,
        );
        let report = report(&cli);
        assert_eq!(calls(&cli), ["cursor-agent usage --json"]);
        assert_eq!(report.tools.len(), 1);
        let tool = &report.tools[0];
        assert_eq!(tool.id, "cursor");
        assert_eq!(tool.url, "https://cursor.com/dashboard/usage");
        assert_eq!(tool.status, "ok");
        assert_eq!(tool.plan, "Pro+");
        assert_eq!(tool.period, "Monthly");
        assert_eq!(tool.used_percent, Some(25.5));
        assert_eq!(tool.remaining_percent, Some(74.5));
        assert_eq!(tool.resets_at, "2027-01-01T03:03:01Z");
        assert_eq!(tool.pay_as_you_go, "");
        assert_eq!(tool.windows[0].label, "Monthly plan");
        assert_eq!(tool.windows[0].remaining_percent, 74.5);
    }

    #[test]
    fn cursor_pay_as_you_go_is_kept_when_it_is_on() {
        let cli = FakeCli::new(&["cursor-agent"]).answer(
            "cursor-agent usage --json",
            r#"{"status":"ok","plan":"Pro","period":"weekly","usedPercent":100,"resetsAt":"2026-12-12T00:00:00Z","payAsYouGo":{"mode":"enabled"}}"#,
        );
        let tool = &report(&cli).tools[0];
        assert_eq!(tool.remaining_percent, Some(0.0));
        assert_eq!(tool.pay_as_you_go, "enabled");
        assert_eq!(tool.period, "Weekly");
    }

    #[test]
    fn cursor_splits_cursor_models_and_other_models() {
        let cli = FakeCli::new(&["cursor-agent"]).answer(
            "cursor-agent usage --json",
            r#"{"status":"ok","plan":"Pro+","period":"monthly","usedPercent":40,"autoPercentUsed":12.5,"apiPercentUsed":80,"resetsAt":"2027-01-01T03:03:01Z","payAsYouGo":{"mode":"disabled"}}"#,
        );
        let tool = &report(&cli).tools[0];
        assert_eq!(tool.status, "ok");
        assert_eq!(tool.used_percent, None);
        assert_eq!(tool.windows.len(), 2);
        assert_eq!(tool.windows[0].label, "Cursor Models");
        assert_eq!(tool.windows[0].used_percent, 12.5);
        assert_eq!(tool.windows[0].remaining_percent, 87.5);
        assert_eq!(tool.windows[1].label, "Other Models");
        assert_eq!(tool.windows[1].used_percent, 80.0);
        assert_eq!(tool.windows[1].remaining_percent, 20.0);
        assert_eq!(tool.windows[0].resets, "2027-01-01T03:03:01Z");
    }

    #[test]
    fn cursor_failure_json_is_not_copied_onto_the_card() {
        let cli = FakeCli::new(&["cursor-agent"]).answer(
            "cursor-agent usage --json",
            r#"{"status":"error","error":"{\"code\":12}","dump":{"usedPercent":1}}"#,
        );
        let tool = &report(&cli).tools[0];
        assert_eq!(tool.status, "unavailable");
        assert_eq!(tool.detail, "Cursor CLI did not print plan usage.");
        assert!(!tool.detail.contains('{'), "{}", tool.detail);
    }

    #[test]
    fn cursor_failure_keeps_a_plain_reason() {
        let cli = FakeCli::new(&["cursor-agent"]).answer(
            "cursor-agent usage --json",
            r#"{"status":"error","error":"not signed in","dump":{"usedPercent":1}}"#,
        );
        let tool = &report(&cli).tools[0];
        assert_eq!(tool.detail, "not signed in");
    }

    #[test]
    fn one_tool_can_be_refreshed_on_its_own() {
        let cli = FakeCli::new(&["cursor-agent", "claude"]).answer(
            "cursor-agent usage --json",
            r#"{"status":"ok","plan":"Pro+","period":"monthly","usedPercent":10,"resetsAt":"2027-01-01T00:00:00Z"}"#,
        );
        let report = report_one(&cli, "cursor").unwrap();
        assert_eq!(calls(&cli), ["cursor-agent usage --json"]);
        assert_eq!(report.tools.len(), 1);
        assert_eq!(report.tools[0].id, "cursor");
        assert!(report_one(&cli, "nope").is_err());
    }

    #[test]
    fn cursor_without_json_says_the_cli_failed() {
        let cli = FakeCli::new(&["cursor-agent"]).fail("cursor-agent usage --json", "not signed in");
        let tool = &report(&cli).tools[0];
        assert_eq!(tool.status, "unavailable");
        assert!(tool.detail.contains("not signed in"), "{}", tool.detail);
        assert!(tool.windows.is_empty());
    }

    #[test]
    fn claude_signed_out_does_not_ask_for_usage() {
        let cli = FakeCli::new(&["claude"]).answer("claude auth status", r#"{"loggedIn":false}"#);
        let report = report(&cli);
        assert_eq!(calls(&cli), ["claude auth status"]);
        let tool = &report.tools[0];
        assert_eq!(tool.id, "claude");
        assert_eq!(tool.status, "unavailable");
        assert!(tool.detail.contains("not signed in"), "{}", tool.detail);
    }

    #[test]
    fn claude_usage_prose_becomes_windows() {
        let prose = "Current session: 60% used · resets Aug 10 at 8:59pm (Asia/Seoul)\nCurrent week (all models): 96% used · resets Aug 13 at 7:59am (Asia/Seoul)\nCurrent week (Fable): 100% used · resets Aug 13 at 8am (Asia/Seoul)\n";
        let body = serde_json::json!({
            "is_error": false,
            "result": prose,
            "local_command": "usage"
        });
        let cli = FakeCli::new(&["claude"])
            .answer("claude auth status", r#"{"loggedIn":true}"#)
            .answer(
                "claude -p /usage --no-session-persistence --output-format json --permission-mode dontAsk",
                &body.to_string(),
            );
        let tool = &report(&cli).tools[0];
        assert_eq!(tool.status, "ok");
        assert_eq!(tool.used_percent, None, "several windows stay on the window list");
        assert_eq!(tool.windows.len(), 3);
        assert_eq!(tool.windows[0].label, "Current session");
        assert_eq!(tool.windows[0].used_percent, 60.0);
        assert_eq!(tool.windows[0].remaining_percent, 40.0);
        assert_eq!(tool.windows[0].resets, "Aug 10 at 8:59pm (Asia/Seoul)");
        assert_eq!(tool.windows[2].used_percent, 100.0);
        assert_eq!(tool.windows[2].remaining_percent, 0.0);
    }

    #[test]
    fn claude_session_cost_is_not_plan_quota() {
        let body = serde_json::json!({
            "is_error": false,
            "result": "Total cost: $0.0000\nUsage: 0 input, 0 output, 0 cache read, 0 cache write\n"
        });
        let cli = FakeCli::new(&["claude"])
            .answer("claude auth status", r#"{"loggedIn":true}"#)
            .answer(
                "claude -p /usage --no-session-persistence --output-format json --permission-mode dontAsk",
                &body.to_string(),
            );
        let tool = &report(&cli).tools[0];
        assert_eq!(tool.status, "unavailable");
        assert!(tool.detail.contains("did not print a plan quota"), "{}", tool.detail);
    }

    #[test]
    fn installed_codex_and_gemini_are_unsupported_and_missing_tools_are_omitted() {
        let cli = FakeCli::new(&["codex"]);
        let report = report(&cli);
        assert!(calls(&cli).is_empty());
        assert_eq!(report.tools.len(), 1);
        assert_eq!(report.tools[0].id, "codex");
        assert_eq!(report.tools[0].status, "unsupported");
        assert!(
            report.tools[0].detail.contains("no command"),
            "{}",
            report.tools[0].detail
        );
    }

    #[test]
    fn nothing_installed_is_an_empty_list() {
        let cli = FakeCli::new(&[]);
        assert!(report(&cli).tools.is_empty());
    }
}
