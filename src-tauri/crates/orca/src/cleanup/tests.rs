//! `remove_task` against a scripted `orca` binary and a fake runtime.

use super::TaskScope;
use crate::wire::orca_gone;
use crate::Client;
use kiki_util::Ctx;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn remove_task() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("args");
    let script = dir.path().join("orca");
    let body = format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> "{log}"
if [ "$1" = "status" ]; then
  printf '%s\n' '{{"ok":true,"result":{{"app":{{"running":true}}}}}}'
  exit 0
fi
if [ "$1" = "worktree" ] && [ "$2" = "list" ]; then
  printf '%s\n' '{{"ok":true,"result":{{"worktrees":[{{"id":"r1::/tmp/doc","path":"/tmp/doc","displayName":"main","isMainWorktree":true}},{{"id":"r1::/tmp/doc::workspace:w1","path":"/tmp/doc","displayName":"Group: 4 - Task: 12","isMainWorktree":false}}]}}}}'
  exit 0
fi
if [ "$1" = "worktree" ]; then
  printf '%s\n' '{{"ok":false,"error":{{"code":"selector_not_found","message":"selector_not_found"}}}}'
  exit 0
fi
if [ "$1" = "terminal" ]; then
  printf '%s\n' '{{"ok":false,"error":{{"code":"terminal_handle_stale","message":"terminal_handle_stale"}}}}'
  exit 0
fi
printf '%s\n' '{{"ok":true}}'
"#,
        log = log.display()
    );
    write_script(&script, &body);
    let methods: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let m = methods.clone();
    let client = Client {
        bin: script.to_string_lossy().into_owned(),
        runtime: Some(Arc::new(move |_ctx: &Ctx, method: &str, _params: Option<&Value>| {
            m.lock().unwrap().push(method.to_string());
            Ok(json!({}))
        })),
        ..Default::default()
    };
    client
        .remove_task(
            &Ctx::background(),
            &TaskScope {
                id: "12".into(),
                slug: "ship_billing".into(),
                ticket: "GE-12".into(),
                repos: vec!["document".into(), "document".into()],
                folders: BTreeMap::from([("document".to_string(), "/tmp/doc".to_string())]),
                terminals: vec!["term_a".into(), "term_a".into()],
            },
        )
        .unwrap();
    let got = std::fs::read_to_string(&log).unwrap();
    for want in [
        "terminal close --terminal term_a --tab --json",
        "worktree list --repo path:/tmp/doc --json",
        "worktree rm --worktree id:r1::/tmp/doc::workspace:w1 --json",
    ] {
        assert!(got.contains(want), "log missing {want:?}\n{got}");
    }
    assert!(
        !(got.contains("project setup-delete")
            || got.contains("--worktree path:")
            || got.matches("terminal close").count() != 1
            || got.matches("worktree rm").count() != 1),
        "log = {got}"
    );
    assert!(
        methods.lock().unwrap().is_empty(),
        "the shared folder was touched: {:?}",
        methods.lock().unwrap()
    );
}

#[test]
fn orca_gone_cases() {
    assert!(
        orca_gone(br#"{"ok":false,"error":{"code":"runtime_error","message":"Project host setup not found: x"}}"#),
        "setup not found was kept"
    );
    assert!(
        !orca_gone(br#"{"ok":false,"error":{"code":"runtime_error","message":"still open"}}"#),
        "a real failure was ignored"
    );
}
