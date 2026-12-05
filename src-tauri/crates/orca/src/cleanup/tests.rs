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
  printf '%s\n' '{{"ok":true,"result":{{"worktrees":[{{"id":"r1::/tmp/doc","path":"/tmp/doc","displayName":"main","isMainWorktree":true}},{{"id":"r1::/tmp/doc::workspace:w1","path":"/tmp/doc","displayName":"12-document","isMainWorktree":false}}]}}}}'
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
                worktrees: Vec::new(),
            },
        )
        .unwrap();
    let got = std::fs::read_to_string(&log).unwrap();
    for want in [
        "terminal close --terminal term_a --tab --json",
        "worktree list --repo path:/tmp/doc --json",
        "terminal close --worktree id:r1::/tmp/doc::workspace:w1 --all --json",
        "worktree rm --worktree id:r1::/tmp/doc::workspace:w1 --json",
    ] {
        assert!(got.contains(want), "log missing {want:?}\n{got}");
    }
    assert!(
        !(got.contains("project setup-delete")
            || got.contains("--worktree path:")
            || got.matches("terminal close").count() != 2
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
fn remove_task_finds_the_workspace_on_the_repo_folder() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let docs = repo.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    let init = std::process::Command::new("git")
        .args(["init", repo.to_str().unwrap()])
        .status()
        .unwrap();
    assert!(init.success(), "git init failed");
    let log = dir.path().join("args");
    let script = dir.path().join("orca");
    let docs_path = docs.display().to_string();
    let body = format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> "{log}"
if [ "$1" = "status" ]; then
  printf '%s\n' '{{"ok":true,"result":{{"app":{{"running":true}}}}}}'
  exit 0
fi
if [ "$1" = "worktree" ] && [ "$2" = "list" ]; then
  case "$*" in
    *"{docs}"*)
      printf '%s\n' '{{"ok":true,"result":{{"worktrees":[{{"id":"r1::/docs","path":"/docs","displayName":"main","isMainWorktree":true}},{{"id":"r1::/docs::workspace:task","path":"/docs","displayName":"Group: g - Task: 12","isMainWorktree":false}}]}}}}'
      ;;
    *)
      printf '%s\n' '{{"ok":true,"result":{{"worktrees":[]}}}}'
      ;;
  esac
  exit 0
fi
printf '%s\n' '{{"ok":true}}'
"#,
        log = log.display(),
        docs = docs_path
    );
    write_script(&script, &body);
    let client = Client {
        bin: script.to_string_lossy().into_owned(),
        ..Default::default()
    };
    client
        .remove_task(
            &Ctx::background(),
            &TaskScope {
                id: "12".into(),
                slug: "ship_billing".into(),
                ticket: "GE-12".into(),
                repos: vec!["document".into()],
                folders: BTreeMap::from([("document".to_string(), docs_path.clone())]),
                terminals: vec!["term_a".into()],
                worktrees: Vec::new(),
            },
        )
        .unwrap();
    let got = std::fs::read_to_string(&log).unwrap();
    for want in [
        format!("worktree list --repo path:{docs_path} --json"),
        "terminal close --worktree id:r1::/docs::workspace:task --all --json".to_string(),
        "worktree rm --worktree id:r1::/docs::workspace:task --json".to_string(),
    ] {
        assert!(got.contains(&want), "log missing {want:?}\n{got}");
    }
    assert!(
        !got.contains("branch:feat/GE-12-ship_billing-docs"),
        "the missing branch was treated as the task workspace\n{got}"
    );
}

#[test]
fn remove_task_uses_the_saved_worktree_id() {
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
printf '%s\n' '{{"ok":true}}'
"#,
        log = log.display()
    );
    write_script(&script, &body);
    let client = Client {
        bin: script.to_string_lossy().into_owned(),
        ..Default::default()
    };
    client
        .remove_task(
            &Ctx::background(),
            &TaskScope {
                id: "12".into(),
                terminals: vec!["term_a".into()],
                worktrees: vec![" r1::/docs::workspace:task ".into(), "r1::/docs::workspace:task".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let got = std::fs::read_to_string(&log).unwrap();
    for want in [
        "terminal close --terminal term_a --tab --json",
        "terminal close --worktree id:r1::/docs::workspace:task --all --json",
        "worktree rm --worktree id:r1::/docs::workspace:task --json",
    ] {
        assert!(got.contains(want), "log missing {want:?}\n{got}");
    }
    assert!(
        got.matches("worktree rm").count() == 1 && !got.contains("branch:"),
        "another worktree was touched\n{got}"
    );
}

#[test]
fn remove_task_removes_every_worktree_named_for_the_task() {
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
  printf '%s\n' '{{"ok":true,"result":{{"worktrees":[{{"id":"r::/backend","path":"/backend","displayName":"main","isMainWorktree":true}},{{"id":"r::/backend::workspace:a","path":"/backend","displayName":"12-document","isMainWorktree":false}},{{"id":"r::/backend::workspace:b","path":"/backend","displayName":"12-document","isMainWorktree":false}},{{"id":"r::/backend::workspace:c","path":"/backend","displayName":"12-website","isMainWorktree":false}},{{"id":"other::/keep","path":"/keep","displayName":"bread-16","isMainWorktree":false}}]}}}}'
  exit 0
fi
printf '%s\n' '{{"ok":true}}'
"#,
        log = log.display()
    );
    write_script(&script, &body);
    let client = Client {
        bin: script.to_string_lossy().into_owned(),
        ..Default::default()
    };
    client
        .remove_task(
            &Ctx::background(),
            &TaskScope {
                id: "12".into(),
                worktrees: vec!["r::/backend::workspace:a".into()],
                ..Default::default()
            },
        )
        .unwrap();
    let got = std::fs::read_to_string(&log).unwrap();
    for id in ["workspace:a", "workspace:b", "workspace:c"] {
        let want = format!("worktree rm --worktree id:r::/backend::{id} --json");
        assert!(got.contains(&want), "log missing {want}\n{got}");
    }
    assert!(
        !got.contains("id:other::/keep")
            && !got.contains("id:r::/backend --")
            && got.matches("worktree rm").count() == 3,
        "a worktree of another task was removed\n{got}"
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
