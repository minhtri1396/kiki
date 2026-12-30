//! Settings plugins and the AI tool CLIs they update.

use std::sync::{Arc, Mutex};

use super::*;

/// Enabled plugin ids before the save, then the ids after it.
type SyncLog = Vec<(Vec<String>, Vec<String>)>;

#[test]
fn settings_plugins_install_on_save_and_disable_when_turned_off() {
    let mut app = new_test_server();
    let seen: Arc<Mutex<SyncLog>> = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    app.plugin_sync = Some(Arc::new(move |home, previous, next| {
        assert!(!home.is_empty(), "home is empty");
        log.lock().unwrap().push((
            previous.enabled_ids().into_iter().map(str::to_string).collect(),
            next.enabled_ids().into_iter().map(str::to_string).collect(),
        ));
        Ok(())
    }));

    let state = serve(&app, "GET", "/api/state", None);
    assert!(
        state.contains(r#""id":"diagram-design""#)
            && state.contains(r#""category":"Design""#)
            && state.contains(r#""origin":"github""#)
            && state.contains(r#""id":"ui-ux-pro-max""#)
            && state.contains(r#""id":"andrej-karpathy-skills""#)
            && state.contains(r#""category":"Coding""#)
            && state.contains(r#""id":"kiki-task""#)
            && state.contains(r#""category":"KIKI""#)
            && state.contains(r#""origin":"kiki""#)
            && state.contains(r#""enabled":false"#),
        "state = {state}"
    );

    let body = r#"{"workspaceId":"kiki","orchestrator":"orca","repos":[],"plugins":{"diagram-design":true,"kiki-task":false}}"#;
    let saved = serve(&app, "PUT", "/api/setup", Some(body.as_bytes()));
    assert!(
        saved.contains(r#""id":"diagram-design""#) && saved.contains(r#""enabled":true"#),
        "enabled plugins = {saved}"
    );
    {
        let seen = seen.lock().unwrap();
        assert!(
            seen.len() == 1 && seen[0].0 == ["kiki-task"] && seen[0].1 == ["diagram-design"],
            "sync = {seen:?}"
        );
    }
    let plugins = fs::read_to_string(app.root.join("plugins.yaml")).unwrap();
    assert!(
        plugins.contains("diagram-design") && !plugins.contains("kiki-task"),
        "plugins file =\n{plugins}"
    );
    let setup = fs::read_to_string(app.store.file()).unwrap();
    assert!(
        !setup.contains("diagram-design"),
        "setup file contains plugin settings:\n{setup}"
    );

    let body = r#"{"workspaceId":"kiki","orchestrator":"orca","repos":[],"plugins":{"diagram-design":false,"kiki-task":true}}"#;
    serve(&app, "PUT", "/api/setup", Some(body.as_bytes()));
    {
        let seen = seen.lock().unwrap();
        assert!(
            seen.len() == 2 && seen[1].0 == ["diagram-design"] && seen[1].1 == ["kiki-task"],
            "sync = {seen:?}"
        );
    }

    let kept = serve(
        &app,
        "PUT",
        "/api/setup",
        Some(br#"{"workspaceId":"kiki","orchestrator":"orca","repos":[]}"#),
    );
    assert!(
        kept.contains(r#""id":"kiki-task""#) && kept.contains(r#""enabled":true"#),
        "kept = {kept}"
    );
    assert_eq!(seen.lock().unwrap().len(), 2, "a save without plugins updated the CLIs");

    let same = serve(
        &app,
        "PUT",
        "/api/setup",
        Some(br#"{"workspaceId":"kiki","orchestrator":"orca","repos":[],"plugins":{"diagram-design":false,"kiki-task":true}}"#),
    );
    assert!(
        same.contains(r#""id":"kiki-task""#) && same.contains(r#""enabled":true"#),
        "same = {same}"
    );
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "a save with the same plugin choice updated the CLIs"
    );

    let (status, out) = call(
        &app,
        "PUT",
        "/api/setup",
        r#"{"workspaceId":"kiki","orchestrator":"orca","repos":[],"plugins":{"nope":true}}"#,
    );
    assert!(
        status == 400 && out.contains("unknown plugin"),
        "status = {status} body = {out}"
    );
    let still = fs::read_to_string(app.root.join("plugins.yaml")).unwrap();
    assert!(
        still.contains("kiki-task"),
        "a rejected plugin replaced the file:\n{still}"
    );
}

#[test]
fn a_failed_plugin_install_does_not_save_the_choice() {
    let mut app = new_test_server();
    app.plugin_sync = Some(Arc::new(|_, _, _| anyhow::bail!("plugin install failed")));
    let (status, out) = call(
        &app,
        "PUT",
        "/api/setup",
        r#"{"workspaceId":"kiki","orchestrator":"orca","repos":[],"plugins":{"diagram-design":true}}"#,
    );
    assert!(
        status == 400 && out.contains("plugin install failed"),
        "status = {status} body = {out}"
    );
    assert!(
        !app.root.join("plugins.yaml").exists(),
        "a failed install wrote plugins.yaml"
    );
}

#[test]
fn opening_offers_to_install_a_plugin_the_cli_does_not_have() {
    let mut app = new_test_server();
    let seen: Arc<Mutex<Vec<Vec<String>>>> = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    app.plugin_missing = Some(Arc::new(|home, enabled| {
        assert!(!home.is_empty(), "home is empty");
        assert_eq!(enabled.enabled_ids(), ["kiki-task"]);
        Ok(kiki_plugin::Scan {
            missing: vec![kiki_plugin::Gap {
                tool: AiTool::Cursor,
                plugin: "kiki-task",
            }],
            errors: Vec::new(),
        })
    }));
    app.plugin_catch_up = Some(Arc::new(move |home, enabled| {
        assert!(!home.is_empty(), "home is empty");
        log.lock()
            .unwrap()
            .push(enabled.enabled_ids().into_iter().map(str::to_string).collect());
        Ok(())
    }));

    let gaps = serve(&app, "GET", "/api/plugins/missing", None);
    assert!(
        gaps.contains(r#""tool":"cursor""#)
            && gaps.contains(r#""toolName":"Cursor""#)
            && gaps.contains(r#""id":"kiki-task""#)
            && gaps.contains(r#""name":"KIKI task""#)
            && gaps.contains(r#""errors":[]"#),
        "gaps = {gaps}"
    );
    assert!(!app.root.join("plugins.yaml").exists(), "asking wrote plugins.yaml");

    let saved = serve(&app, "POST", "/api/plugins/install", None);
    assert!(
        saved.contains(r#""id":"kiki-task""#) && saved.contains(r#""enabled":true"#),
        "saved = {saved}"
    );
    assert_eq!(seen.lock().unwrap().clone(), vec![vec!["kiki-task".to_string()]]);
    let plugins = fs::read_to_string(app.root.join("plugins.yaml")).unwrap();
    assert!(plugins.contains("kiki-task"), "plugins file =\n{plugins}");
}
