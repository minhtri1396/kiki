//! Generate text and the saved orchestrator.

use super::*;

#[test]
fn review_rejects_an_unknown_tool_and_an_empty_agent_list() {
    let app = new_test_server();
    let (status, body) = call(&app, "POST", "/api/agents/review", r#"{"tool":"vim"}"#);
    assert_eq!(status, 400, "status = {status} body = {body}");
    assert!(body.contains("AI Tool is not supported"), "body = {body}");
    let (status, body) = call(&app, "POST", "/api/agents/review", r#"{"tool":"cursor"}"#);
    assert_eq!(status, 400, "status = {status} body = {body}");
    assert!(body.contains("No agents to review."), "body = {body}");
}

#[test]
fn draft_rejects_an_empty_prompt_and_an_unknown_tool() {
    let app = new_test_server();
    let (status, body) = call(&app, "POST", "/api/agents/draft", r#"{"tool":"cursor","brief":"  "}"#);
    assert_eq!(status, 400, "status = {status} body = {body}");
    assert!(body.contains("Enter a prompt first."), "body = {body}");
    let (status, body) = call(
        &app,
        "POST",
        "/api/agents/draft",
        r#"{"tool":"vim","brief":"Write the docs."}"#,
    );
    assert_eq!(status, 400, "status = {status} body = {body}");
    assert!(body.contains("AI Tool is not supported"), "body = {body}");
}

#[test]
fn generate_in_the_agent_dialog_uses_the_requested_tool() {
    let app = new_test_server();
    let (status, body) = call(
        &app,
        "POST",
        "/api/generate",
        r#"{"kind":"prompt","text":"Hello","tool":"vim"}"#,
    );
    assert_eq!(status, 400, "status = {status} body = {body}");
    assert!(body.contains("AI Tool is not supported"), "body = {body}");
    let (status, body) = call(&app, "POST", "/api/generate", r#"{"kind":"prompt","text":"Hello"}"#);
    assert_eq!(status, 400, "status = {status} body = {body}");
    assert!(body.contains("choose an AI Tool for Generate text"), "body = {body}");
}

#[test]
fn draft_cancel_is_safe_when_nothing_is_running() {
    let app = new_test_server();
    let (status, body) = call(&app, "POST", "/api/agents/draft/cancel", "{}");
    assert_eq!(status, 200, "status = {status} body = {body}");
    assert!(!app.cancel_agent_draft());
}

#[test]
fn generate_rejects_empty_text() {
    let app = new_test_server();
    let (status, body) = call(&app, "POST", "/api/generate", r#"{"kind":"prompt","text":"  "}"#);
    assert_eq!(status, 400, "status = {status} body = {body}");
    assert!(body.contains("Enter some text first."), "body = {body}");
}

#[test]
fn save_keeps_generate_choice() {
    let app = new_test_server();
    let body =
        r#"{"workspaceId":"kiki","orcaAgent":"cursor","generateTool":"claude","generateModel":"sonnet","repos":[]}"#;
    let (status, out) = call(&app, "PUT", "/api/setup", body);
    assert_eq!(status, 200, "status = {status} body = {out}");
    assert!(
        out.contains(r#""generateTool":"claude""#) && out.contains(r#""generateModel":"sonnet""#),
        "state = {out}"
    );
    let snap = app.store.load().unwrap();
    assert!(
        snap.generate_tool == "claude" && snap.generate_model == "sonnet",
        "saved = {} {}",
        snap.generate_tool,
        snap.generate_model
    );
    assert!(
        snap.orchestrator == "orca" && out.contains(r#""orchestrator":"orca""#),
        "orchestrator = {} state = {out}",
        snap.orchestrator
    );
}

#[test]
fn save_keeps_input_choice() {
    let app = new_test_server();
    let body = r#"{"workspaceId":"kiki","generateTool":"cursor","generateModel":"auto","inputTool":"claude","inputModel":"sonnet","repos":[]}"#;
    let (status, out) = call(&app, "PUT", "/api/setup", body);
    assert_eq!(status, 200, "status = {status} body = {out}");
    assert!(
        out.contains(r#""inputTool":"claude""#) && out.contains(r#""inputModel":"sonnet""#),
        "state = {out}"
    );
    let snap = app.store.load().unwrap();
    assert!(
        snap.input_tool == "claude" && snap.input_model == "sonnet",
        "saved = {} {}",
        snap.input_tool,
        snap.input_model
    );
    assert!(
        snap.generate_tool == "cursor" && snap.generate_model == "auto",
        "generate = {} {}",
        snap.generate_tool,
        snap.generate_model
    );
}

#[test]
fn fill_inputs_asks_for_the_agent_inputs_tool() {
    let app = new_test_server();
    catalog_agents(&app);
    let (status, body) = call(
        &app,
        "POST",
        "/api/tasks/inputs",
        r#"{"name":"Invoice","description":"Write an invoice.","agents":["requirement_document"]}"#,
    );
    assert_eq!(status, 400, "status = {status} body = {body}");
    assert!(body.contains("choose an AI Tool for Agent inputs"), "body = {body}");
}

#[test]
fn save_rejects_unknown_orchestrator() {
    let app = new_test_server();
    let body = r#"{"workspaceId":"kiki","orcaAgent":"cursor","orchestrator":"other","repos":[]}"#;
    let (status, out) = call(&app, "PUT", "/api/setup", body);
    assert!(
        status == 400 && out.contains("Agent Orchestration tool is not supported"),
        "status = {status} body = {out}"
    );
}

#[test]
fn orchestrator_launch_follows_the_saved_tool() {
    let app = new_test_server();
    let err = app
        .launch_orchestrator(
            &Ctx::background(),
            &LaunchPrep {
                snap: console::Snapshot {
                    orchestrator: "other".into(),
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .expect_err("expected an error");
    assert!(
        format!("{err:#}").contains("Agent Orchestration tool is not supported"),
        "launch err = {err:#}"
    );
    let worktree = tempfile::tempdir().unwrap();
    let (command, project) = app
        .preview_orchestrator(&LaunchPrep {
            snap: console::Snapshot {
                workspace_id: "kiki".into(),
                orchestrator: "orca".into(),
                ..Default::default()
            },
            kind: "document".into(),
            tool: AiTool::Cursor,
            worktree: worktree.path().to_str().unwrap().to_string(),
            agent: agentdef::Agent {
                id: "requirement_document".into(),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    assert!(
        project == "kiki-kiki-document" && command.contains("\norca "),
        "command = {command:?} project = {project:?}"
    );
}
