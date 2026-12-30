//! Installs and disables plugins in each AI tool whose CLI is on PATH.
//!
//! Pattern: Strategy. [`plan`] is what differs per tool (the command lines). [`sync`] is the shared flow:
//! skip a tool whose CLI is missing, and touch a plugin only when its on/off choice changed. Turning a
//! plugin on tries a local enable first, and installs only when that cannot turn the plugin on.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{anyhow, Result};
use kiki_aitool::AiTool;
use kiki_util::{run_output, Ctx};

use crate::builtin;
use crate::{Origin, Selection, Spec};

/// How long one plugin CLI call may take. Installing from GitHub clones the repository.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(180);
/// How long a read-only plugin list may take. Codex refreshes its marketplace cache.
const LIST_TIMEOUT: Duration = Duration::from_secs(60);

/// What [`sync`] needs from the machine. Tests substitute a fake that records the commands.
pub trait Host: Send + Sync {
    /// Whether this CLI is on `PATH`.
    fn command_exists(&self, name: &str) -> bool;
    /// Runs `program` with `args` and `HOME` set to `home`. A non-zero exit is an error.
    fn run(&self, home: &str, program: &str, args: &[String]) -> Result<()>;
    /// Like [`Host::run`], and returns what the command wrote to stdout.
    fn output(&self, home: &str, program: &str, args: &[String]) -> Result<String> {
        let _ = (home, program, args);
        Err(anyhow!("plugin list is not available"))
    }
}

/// The real machine.
#[derive(Debug, Default, Clone, Copy)]
pub struct Machine;

impl Host for Machine {
    fn command_exists(&self, name: &str) -> bool {
        kiki_util::look_path(name).is_some()
    }

    fn run(&self, home: &str, program: &str, args: &[String]) -> Result<()> {
        let output = command_output(home, program, args, COMMAND_TIMEOUT)?;
        if output.status.success() {
            return Ok(());
        }
        let mut text = output.stderr;
        text.extend_from_slice(&output.stdout);
        Err(anyhow!("{}: {}", status_text(&output.status), trim(&text)))
    }

    fn output(&self, home: &str, program: &str, args: &[String]) -> Result<String> {
        let output = command_output(home, program, args, LIST_TIMEOUT)?;
        if output.status.success() {
            return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
        }
        let mut text = output.stderr;
        text.extend_from_slice(&output.stdout);
        Err(anyhow!("{}: {}", status_text(&output.status), trim(&text)))
    }
}

fn command_output(home: &str, program: &str, args: &[String], timeout: Duration) -> Result<std::process::Output> {
    let ctx = Ctx::background().with_timeout(timeout);
    let mut cmd = Command::new(program);
    cmd.args(args).env("HOME", home);
    Ok(run_output(&ctx, &mut cmd)?)
}

/// Makes the installed AI tool CLIs match `next`. `previous` is what was saved before this change.
/// A tool whose CLI is not on PATH is left alone. A failing tool does not stop the others.
pub fn sync(home: &str, previous: &Selection, next: &Selection, host: &dyn Host) -> Result<()> {
    let home = home.trim();
    if home.is_empty() {
        return Err(anyhow!("home directory is not set"));
    }
    let mut errs = Vec::new();
    for tool in AiTool::ALL {
        if !host.command_exists(tool.binary()) {
            continue;
        }
        for plugin in crate::catalog() {
            let was = previous.on(plugin.id);
            let on = next.on(plugin.id);
            // An unchanged choice already matches the CLI. Re-running enable or install on every Save
            // is what makes Settings wait on Cursor, Claude, Codex, and Gemini.
            let result = if was == on {
                Ok(())
            } else if on {
                ensure_enabled(host, home, tool, plugin, was)
            } else {
                disable(host, home, tool, plugin)
            };
            if let Err(err) = result {
                errs.push(format!("{} {}: {err:#}", tool_name(tool), plugin.id));
            }
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(anyhow!("{}", errs.join("; ")))
    }
}

/// [`sync`] on the real machine.
pub fn sync_machine(home: &str, previous: &Selection, next: &Selection) -> Result<()> {
    sync(home, previous, next, &Machine)
}

/// One enabled plugin that an installed AI tool CLI does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub tool: AiTool,
    /// A catalog id.
    pub plugin: &'static str,
}

/// Enabled plugins that are missing from installed CLIs, plus list commands that could not be read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    pub missing: Vec<Gap>,
    pub errors: Vec<String>,
}

/// The display name of an AI tool, in the same order as [`AiTool::ALL`].
pub fn tool_title(tool: AiTool) -> &'static str {
    tool_name(tool)
}

/// Compares `enabled` with each installed CLI. A CLI that is not on PATH is left out.
/// A list command that fails is reported in [`Scan::errors`] and does not count as missing.
pub fn missing(home: &str, enabled: &Selection, host: &dyn Host) -> Result<Scan> {
    let home = home.trim();
    if home.is_empty() {
        return Err(anyhow!("home directory is not set"));
    }
    let mut scan = Scan::default();
    if enabled.is_empty() {
        return Ok(scan);
    }
    for tool in AiTool::ALL {
        if !host.command_exists(tool.binary()) {
            continue;
        }
        let listed = match host.output(home, tool.binary(), &list_args(tool)) {
            Ok(text) => text,
            Err(err) => {
                scan.errors.push(format!("{}: {err:#}", tool_name(tool)));
                continue;
            }
        };
        for plugin in crate::catalog() {
            if !enabled.on(plugin.id) {
                continue;
            }
            match plugin_listed(tool, plugin, &listed) {
                Ok(true) => {}
                Ok(false) => scan.missing.push(Gap {
                    tool,
                    plugin: plugin.id,
                }),
                Err(err) => {
                    scan.errors.push(format!("{}: {err:#}", tool_name(tool)));
                    break;
                }
            }
        }
    }
    Ok(scan)
}

/// [`missing`] on the real machine.
pub fn missing_machine(home: &str, enabled: &Selection) -> Result<Scan> {
    missing(home, enabled, &Machine)
}

/// Installs every enabled plugin that an installed CLI does not have yet.
/// Codex and Gemini are installed even when the plugin was already saved as on.
pub fn install_missing(home: &str, enabled: &Selection, host: &dyn Host) -> Result<()> {
    let scan = missing(home, enabled, host)?;
    let mut errs = scan.errors;
    for gap in scan.missing {
        let Some(plugin) = crate::find(gap.plugin) else {
            continue;
        };
        if let Err(err) = ensure_enabled(host, home, gap.tool, plugin, false) {
            errs.push(format!("{} {}: {err:#}", tool_name(gap.tool), plugin.id));
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(anyhow!("{}", errs.join("; ")))
    }
}

/// [`install_missing`] on the real machine.
pub fn install_missing_machine(home: &str, enabled: &Selection) -> Result<()> {
    install_missing(home, enabled, &Machine)
}

/// The read-only command that lists plugins already on one tool.
fn list_args(tool: AiTool) -> Vec<String> {
    match tool {
        AiTool::Cursor | AiTool::Claude | AiTool::Codex => {
            vec!["plugin".into(), "list".into(), "--json".into()]
        }
        AiTool::Gemini => vec!["skills".into(), "list".into()],
    }
}

/// Reports that `text` is the list output for a tool that already has `plugin`.
fn plugin_listed(tool: AiTool, plugin: Spec, text: &str) -> Result<bool> {
    let text = text.trim();
    match tool {
        AiTool::Cursor => Ok(json_names(text)?.iter().any(|name| name == plugin.id)),
        AiTool::Claude => Ok(json_ids(text)?
            .iter()
            .any(|id| id == plugin.id || id.starts_with(&format!("{}@", plugin.id)))),
        AiTool::Codex => codex_has(text, plugin.id),
        AiTool::Gemini => gemini_has(text, plugin.skill),
    }
}

fn json_names(text: &str) -> Result<Vec<String>> {
    let value = parse_json(text)?;
    let Some(items) = value.as_array() else {
        return Err(anyhow!("plugin list was not a JSON list"));
    };
    Ok(items
        .iter()
        .filter_map(|item| item.get("name")?.as_str().map(str::to_string))
        .collect())
}

fn json_ids(text: &str) -> Result<Vec<String>> {
    let value = parse_json(text)?;
    let Some(items) = value.as_array() else {
        return Err(anyhow!("plugin list was not a JSON list"));
    };
    Ok(items
        .iter()
        .filter_map(|item| item.get("id")?.as_str().map(str::to_string))
        .collect())
}

fn codex_has(text: &str, id: &str) -> Result<bool> {
    let value = parse_json(text)?;
    let Some(items) = value.get("installed").and_then(|item| item.as_array()) else {
        return Err(anyhow!("plugin list was not a Codex JSON list"));
    };
    let prefix = format!("{id}@");
    Ok(items.iter().any(|item| {
        let plugin_id = item.get("pluginId").and_then(|value| value.as_str()).unwrap_or("");
        let name = item.get("name").and_then(|value| value.as_str()).unwrap_or("");
        plugin_id == id || plugin_id.starts_with(&prefix) || name == id
    }))
}

fn gemini_has(text: &str, skill: &str) -> Result<bool> {
    let trimmed = text.trim();
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        return Ok(json_names(trimmed)?.iter().any(|name| name == skill));
    }
    Ok(trimmed.lines().any(|line| {
        let line = line.trim().trim_start_matches(['|', '│', '-', '*', '•']).trim();
        let token = line
            .split(|c: char| c.is_whitespace() || c == '|' || c == '│')
            .find(|part| !part.is_empty())
            .unwrap_or("");
        token.trim_matches(|c: char| matches!(c, ':' | ',' | '"' | '\'')) == skill
    }))
}

fn parse_json(text: &str) -> Result<serde_json::Value> {
    serde_json::from_str(text.trim()).map_err(|err| anyhow!("plugin list was not JSON: {err}"))
}

/// Turns the plugin on. A tool that can enable an already installed plugin does that first, so Save
/// does not clone the repository again. Install runs when enable is missing or the plugin is not there.
fn ensure_enabled(host: &dyn Host, home: &str, tool: AiTool, plugin: Spec, was_on: bool) -> Result<()> {
    if let Some(args) = enable_args(tool, plugin) {
        if host.run(home, tool.binary(), &args).is_ok() {
            return Ok(());
        }
    } else if was_on {
        return Ok(());
    }
    let local = match plugin.origin {
        Origin::Kiki => Some(builtin::materialize(Path::new(home), plugin)?),
        Origin::Github => None,
    };
    run_all(host, home, tool.binary(), &install_args(tool, plugin, local.as_deref()))
}

fn disable(host: &dyn Host, home: &str, tool: AiTool, plugin: Spec) -> Result<()> {
    run_all(host, home, tool.binary(), &disable_args(tool, plugin))
}

fn run_all(host: &dyn Host, home: &str, program: &str, commands: &[Vec<String>]) -> Result<()> {
    for args in commands {
        host.run(home, program, args)?;
    }
    Ok(())
}

/// The enable command, when this tool can turn an installed plugin back on without installing it.
fn enable_args(tool: AiTool, plugin: Spec) -> Option<Vec<String>> {
    match tool {
        AiTool::Cursor => Some(vec!["plugin".into(), "enable".into(), plugin.id.into()]),
        AiTool::Claude => Some(vec![
            "plugin".into(),
            "enable".into(),
            plugin.qualified(),
            "--scope".into(),
            "user".into(),
        ]),
        // Codex and Gemini only add or remove. Repeating that on every Save clones the repository.
        AiTool::Codex | AiTool::Gemini => None,
    }
}

/// The commands that install `plugin` for one tool. `local` is the directory of a plugin KIKI ships.
fn install_args(tool: AiTool, plugin: Spec, local: Option<&Path>) -> Vec<Vec<String>> {
    let source = match plugin.origin {
        Origin::Github => plugin.shorthand(),
        Origin::Kiki => local
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
    };
    match tool {
        AiTool::Cursor => vec![vec!["plugin".into(), "install".into(), source, "--trust".into()]],
        AiTool::Claude => vec![vec![
            "plugin".into(),
            "install".into(),
            plugin.id.into(),
            "--marketplace".into(),
            source,
            "--scope".into(),
            "user".into(),
            "-y".into(),
        ]],
        AiTool::Codex => vec![
            vec!["plugin".into(), "marketplace".into(), "add".into(), source],
            vec!["plugin".into(), "add".into(), plugin.qualified()],
        ],
        AiTool::Gemini => {
            let from = match plugin.origin {
                Origin::Github => plugin.git_url(),
                Origin::Kiki => source,
            };
            vec![vec![
                "skills".into(),
                "install".into(),
                from,
                "--path".into(),
                plugin.skill_path.into(),
                "--consent".into(),
                "--scope".into(),
                "user".into(),
            ]]
        }
    }
}

/// The command that turns the plugin off. Codex and Gemini remove it; the others leave it installed.
fn disable_args(tool: AiTool, plugin: Spec) -> Vec<Vec<String>> {
    match tool {
        AiTool::Cursor => vec![vec!["plugin".into(), "disable".into(), plugin.id.into()]],
        AiTool::Claude => vec![vec![
            "plugin".into(),
            "disable".into(),
            plugin.qualified(),
            "--scope".into(),
            "user".into(),
        ]],
        AiTool::Codex => vec![vec!["plugin".into(), "remove".into(), plugin.qualified()]],
        AiTool::Gemini => vec![vec![
            "skills".into(),
            "uninstall".into(),
            plugin.skill.into(),
            "--scope".into(),
            "user".into(),
        ]],
    }
}

fn tool_name(tool: AiTool) -> &'static str {
    match tool {
        AiTool::Cursor => "Cursor",
        AiTool::Claude => "Claude",
        AiTool::Codex => "Codex",
        AiTool::Gemini => "Gemini",
    }
}

fn status_text(status: &std::process::ExitStatus) -> String {
    match status.code() {
        Some(code) => format!("exit status {code}"),
        None => "exit status unknown".into(),
    }
}

fn trim(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    if text.len() <= 500 {
        return text.to_string();
    }
    let mut end = 500;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{find, Selection};
    use std::sync::Mutex;

    struct Fake {
        bins: Vec<&'static str>,
        /// Enable commands fail, so the install commands have to run.
        fail_enable: bool,
        calls: Mutex<Vec<String>>,
    }

    impl Fake {
        fn new(bins: &[&'static str], fail_enable: bool) -> Fake {
            Fake {
                bins: bins.to_vec(),
                fail_enable,
                calls: Mutex::new(Vec::new()),
            }
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Host for Fake {
        fn command_exists(&self, name: &str) -> bool {
            self.bins.contains(&name)
        }

        fn run(&self, home: &str, program: &str, args: &[String]) -> Result<()> {
            assert!(!home.is_empty(), "home is empty");
            self.calls.lock().unwrap().push(format!("{program} {}", args.join(" ")));
            if self.fail_enable && args.len() >= 2 && args[0] == "plugin" && args[1] == "enable" {
                return Err(anyhow!("not installed"));
            }
            Ok(())
        }
    }

    fn plugin(id: &str) -> Spec {
        find(id).unwrap()
    }

    fn on(id: &str) -> Selection {
        Selection::from_ids([id])
    }

    #[test]
    fn enable_installs_only_the_clis_that_exist() {
        let home = tempfile::tempdir().unwrap();
        let host = Fake::new(&["claude"], true);
        sync(
            home.path().to_str().unwrap(),
            &Selection::none(),
            &on("diagram-design"),
            &host,
        )
        .unwrap();
        assert_eq!(
            host.calls(),
            vec![
                "claude plugin enable diagram-design@diagram-design --scope user".to_string(),
                "claude plugin install diagram-design --marketplace cathrynlavery/diagram-design --scope user -y"
                    .to_string(),
            ]
        );
    }

    #[test]
    fn enable_stops_when_the_plugin_is_already_installed() {
        let home = tempfile::tempdir().unwrap();
        let host = Fake::new(&["cursor-agent", "claude"], false);
        sync(
            home.path().to_str().unwrap(),
            &Selection::none(),
            &on("diagram-design"),
            &host,
        )
        .unwrap();
        assert_eq!(
            host.calls(),
            vec![
                "cursor-agent plugin enable diagram-design".to_string(),
                "claude plugin enable diagram-design@diagram-design --scope user".to_string(),
            ]
        );
    }

    #[test]
    fn a_second_save_does_not_touch_an_unchanged_plugin() {
        let home = tempfile::tempdir().unwrap();
        let host = Fake::new(&["cursor-agent", "codex", "gemini", "claude"], false);
        let selected = on("diagram-design");
        sync(home.path().to_str().unwrap(), &Selection::none(), &selected, &host).unwrap();
        host.calls.lock().unwrap().clear();
        sync(home.path().to_str().unwrap(), &selected, &selected, &host).unwrap();
        assert!(host.calls().is_empty(), "calls = {:?}", host.calls());
    }

    #[test]
    fn turning_one_plugin_on_leaves_the_others_alone() {
        let home = tempfile::tempdir().unwrap();
        let host = Fake::new(&["claude"], false);
        sync(
            home.path().to_str().unwrap(),
            &on("kiki-task"),
            &Selection::from_ids(["kiki-task", "diagram-design"]),
            &host,
        )
        .unwrap();
        assert_eq!(
            host.calls(),
            vec!["claude plugin enable diagram-design@diagram-design --scope user".to_string()]
        );
    }

    #[test]
    fn turning_on_runs_every_installed_cli() {
        let home = tempfile::tempdir().unwrap();
        let host = Fake::new(&["cursor-agent", "claude", "codex", "gemini"], true);
        sync(
            home.path().to_str().unwrap(),
            &Selection::none(),
            &on("diagram-design"),
            &host,
        )
        .unwrap();
        assert_eq!(
            host.calls(),
            vec![
                "cursor-agent plugin enable diagram-design".to_string(),
                "cursor-agent plugin install cathrynlavery/diagram-design --trust".to_string(),
                "claude plugin enable diagram-design@diagram-design --scope user".to_string(),
                "claude plugin install diagram-design --marketplace cathrynlavery/diagram-design --scope user -y"
                    .to_string(),
                "codex plugin marketplace add cathrynlavery/diagram-design".to_string(),
                "codex plugin add diagram-design@diagram-design".to_string(),
                "gemini skills install https://github.com/cathrynlavery/diagram-design.git --path skills/diagram-design --consent --scope user"
                    .to_string(),
            ]
        );
    }

    #[test]
    fn the_new_github_plugins_use_their_own_marketplace_and_skill_path() {
        let home = tempfile::tempdir().unwrap();
        let host = Fake::new(&["claude", "gemini"], true);
        sync(
            home.path().to_str().unwrap(),
            &Selection::none(),
            &Selection::from_ids(["ui-ux-pro-max", "andrej-karpathy-skills"]),
            &host,
        )
        .unwrap();
        assert_eq!(
            host.calls(),
            vec![
                "claude plugin enable ui-ux-pro-max@ui-ux-pro-max-skill --scope user".to_string(),
                "claude plugin install ui-ux-pro-max --marketplace nextlevelbuilder/ui-ux-pro-max-skill --scope user -y"
                    .to_string(),
                "claude plugin enable andrej-karpathy-skills@karpathy-skills --scope user".to_string(),
                "claude plugin install andrej-karpathy-skills --marketplace multica-ai/andrej-karpathy-skills --scope user -y"
                    .to_string(),
                "gemini skills install https://github.com/nextlevelbuilder/ui-ux-pro-max-skill.git --path .claude/skills/ui-ux-pro-max --consent --scope user"
                    .to_string(),
                "gemini skills install https://github.com/multica-ai/andrej-karpathy-skills.git --path skills/karpathy-guidelines --consent --scope user"
                    .to_string(),
            ]
        );
    }

    #[test]
    fn disable_uses_each_tools_off_switch() {
        let home = tempfile::tempdir().unwrap();
        let host = Fake::new(&["cursor-agent", "claude", "codex", "gemini"], false);
        sync(
            home.path().to_str().unwrap(),
            &on("diagram-design"),
            &Selection::none(),
            &host,
        )
        .unwrap();
        assert_eq!(
            host.calls(),
            vec![
                "cursor-agent plugin disable diagram-design".to_string(),
                "claude plugin disable diagram-design@diagram-design --scope user".to_string(),
                "codex plugin remove diagram-design@diagram-design".to_string(),
                "gemini skills uninstall diagram-design --scope user".to_string(),
            ]
        );
    }

    #[test]
    fn a_missing_cli_is_skipped_and_an_unchanged_off_plugin_is_left_alone() {
        let home = tempfile::tempdir().unwrap();
        let host = Fake::new(&[], true);
        sync(
            home.path().to_str().unwrap(),
            &Selection::none(),
            &on("diagram-design"),
            &host,
        )
        .unwrap();
        sync(
            home.path().to_str().unwrap(),
            &Selection::none(),
            &Selection::none(),
            &host,
        )
        .unwrap();
        assert!(host.calls().is_empty(), "calls = {:?}", host.calls());
        let err = sync("", &Selection::none(), &Selection::none(), &host).unwrap_err();
        assert_eq!(err.to_string(), "home directory is not set");
    }

    #[test]
    fn the_builtin_plugin_is_written_then_installed_from_that_directory() {
        let home = tempfile::tempdir().unwrap();
        let host = Fake::new(&["cursor-agent"], true);
        sync(
            home.path().to_str().unwrap(),
            &Selection::none(),
            &on("kiki-task"),
            &host,
        )
        .unwrap();
        let dir = home.path().join(".kiki/plugins/kiki-task");
        let skill = std::fs::read_to_string(dir.join("skills/kiki-task/SKILL.md")).unwrap();
        let market = std::fs::read_to_string(dir.join(".claude-plugin/marketplace.json")).unwrap();
        assert!(
            skill.contains("===== QUESTIONS =====") && market.contains("\"name\": \"kiki-task\""),
            "skill or marketplace was not written"
        );
        let source = dir.to_string_lossy();
        assert_eq!(
            host.calls(),
            vec![
                "cursor-agent plugin enable kiki-task".to_string(),
                format!("cursor-agent plugin install {source} --trust"),
            ]
        );
        assert_eq!(
            install_args(AiTool::Gemini, plugin("kiki-task"), Some(&dir)),
            vec![vec![
                "skills".to_string(),
                "install".to_string(),
                source.to_string(),
                "--path".to_string(),
                "skills/kiki-task".to_string(),
                "--consent".to_string(),
                "--scope".to_string(),
                "user".to_string(),
            ]]
        );
    }

    #[test]
    fn one_failing_tool_does_not_stop_the_others() {
        struct Boom;
        impl Host for Boom {
            fn command_exists(&self, name: &str) -> bool {
                name == "claude" || name == "codex"
            }
            fn run(&self, _: &str, program: &str, _: &[String]) -> Result<()> {
                if program == "claude" {
                    return Err(anyhow!("marketplace refused"));
                }
                Ok(())
            }
        }
        let home = tempfile::tempdir().unwrap();
        let err = sync(
            home.path().to_str().unwrap(),
            &Selection::none(),
            &on("diagram-design"),
            &Boom,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("Claude diagram-design") && err.contains("marketplace refused") && !err.contains("Codex"),
            "err = {err}"
        );
    }

    struct Lists {
        bins: Vec<&'static str>,
        stdout: Mutex<Vec<(String, String)>>,
        calls: Mutex<Vec<String>>,
    }

    impl Lists {
        fn new(bins: &[&'static str], stdout: &[(&str, &str)]) -> Lists {
            Lists {
                bins: bins.to_vec(),
                stdout: Mutex::new(
                    stdout
                        .iter()
                        .map(|(program, text)| (program.to_string(), text.to_string()))
                        .collect(),
                ),
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl Host for Lists {
        fn command_exists(&self, name: &str) -> bool {
            self.bins.contains(&name)
        }

        fn run(&self, home: &str, program: &str, args: &[String]) -> Result<()> {
            assert!(!home.is_empty(), "home is empty");
            self.calls.lock().unwrap().push(format!("{program} {}", args.join(" ")));
            if args.first().is_some_and(|arg| arg == "plugin") && args.get(1).is_some_and(|arg| arg == "enable") {
                return Err(anyhow!("not installed"));
            }
            Ok(())
        }

        fn output(&self, home: &str, program: &str, args: &[String]) -> Result<String> {
            assert!(!home.is_empty(), "home is empty");
            self.calls.lock().unwrap().push(format!("{program} {}", args.join(" ")));
            self.stdout
                .lock()
                .unwrap()
                .iter()
                .find(|(name, _)| name == program)
                .map(|(_, text)| text.clone())
                .ok_or_else(|| anyhow!("no list for {program}"))
        }
    }

    #[test]
    fn a_plugin_already_listed_is_not_missing_and_a_new_cli_is() {
        let home = tempfile::tempdir().unwrap();
        let host = Lists::new(
            &["cursor-agent", "claude"],
            &[
                ("cursor-agent", r#"[{"name":"kiki-task","status":"installed"}]"#),
                ("claude", "[]"),
            ],
        );
        let scan = missing(home.path().to_str().unwrap(), &Selection::defaults(), &host).unwrap();
        assert!(
            scan.errors.is_empty()
                && scan.missing.len() == 1
                && scan.missing[0].tool == AiTool::Claude
                && scan.missing[0].plugin == "kiki-task",
            "scan = {scan:?}"
        );
        assert_eq!(
            host.calls.lock().unwrap().clone(),
            vec![
                "cursor-agent plugin list --json".to_string(),
                "claude plugin list --json".to_string(),
            ]
        );
    }

    #[test]
    fn installing_a_missing_plugin_runs_even_when_the_choice_was_already_on() {
        let home = tempfile::tempdir().unwrap();
        let host = Lists::new(&["codex"], &[("codex", r#"{"installed":[],"available":[]}"#)]);
        let selected = on("diagram-design");
        install_missing(home.path().to_str().unwrap(), &selected, &host).unwrap();
        assert_eq!(
            host.calls.lock().unwrap().clone(),
            vec![
                "codex plugin list --json".to_string(),
                "codex plugin marketplace add cathrynlavery/diagram-design".to_string(),
                "codex plugin add diagram-design@diagram-design".to_string(),
            ]
        );
    }

    #[test]
    fn list_output_recognizes_each_tools_installed_plugin() {
        let diagram = plugin("diagram-design");
        let task = plugin("kiki-task");
        assert!(plugin_listed(AiTool::Cursor, task, r#"[{"status":"installed","name":"kiki-task"}]"#).unwrap());
        assert!(!plugin_listed(AiTool::Cursor, diagram, "[]").unwrap());
        assert!(plugin_listed(
            AiTool::Claude,
            diagram,
            r#"[{"id":"diagram-design@diagram-design","enabled":false,"scope":"user"}]"#
        )
        .unwrap());
        assert!(plugin_listed(
            AiTool::Codex,
            diagram,
            r#"{"installed":[{"pluginId":"diagram-design@diagram-design","name":"Diagram Design","installed":true}],"available":[]}"#
        )
        .unwrap());
        assert!(plugin_listed(
            AiTool::Gemini,
            task,
            "Agent skills:\n\n  kiki-task\n    Asks the user.\n"
        )
        .unwrap());
        assert!(!plugin_listed(AiTool::Gemini, diagram, "Agent skills:\n\n  kiki-task\n").unwrap());
        assert!(plugin_listed(AiTool::Cursor, task, "not json").is_err());
    }

    #[test]
    fn an_empty_choice_does_not_ask_the_clis() {
        let home = tempfile::tempdir().unwrap();
        let host = Lists::new(&["claude"], &[("claude", "[]")]);
        let scan = missing(home.path().to_str().unwrap(), &Selection::none(), &host).unwrap();
        assert!(
            scan.missing.is_empty() && host.calls.lock().unwrap().is_empty(),
            "scan = {scan:?}"
        );
    }
}
