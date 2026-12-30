//! Applying a built-in template creates its agents and writes its repositories, MCP servers, and tools.

use std::fs;

use serde_json::{json, Value};

use super::*;

#[test]
fn a_new_app_has_no_agents_or_repositories() {
    let app = new_test_server();
    let state: Value = serde_json::from_str(&serve(&app, "GET", "/api/state", None)).unwrap();
    assert!(
        state["repos"].as_array().unwrap().is_empty(),
        "repos = {}",
        state["repos"]
    );
    assert!(
        state["agents"].as_array().unwrap().is_empty(),
        "agents = {}",
        state["agents"]
    );
}

fn folder(path: &std::path::Path) -> String {
    fs::create_dir_all(path).unwrap();
    path.to_str().unwrap().to_string()
}

fn apply_body(root: &std::path::Path, token: &str) -> String {
    let repos = ["backend", "website", "mobile", "document"]
        .map(|kind| {
            let dir = root.join(kind);
            if kind == "document" {
                fs::create_dir_all(dir.join(".obsidian")).unwrap();
            }
            json!({ "kind": kind, "folder": folder(&dir) })
        })
        .to_vec();
    json!({
        "repos": repos,
        "username": "ada@example.com",
        "apiToken": token,
        "jiraUrl": "https://ada.atlassian.net",
        "confluenceUrl": "https://ada.atlassian.net/wiki",
    })
    .to_string()
}

#[test]
fn the_list_names_feature_implementation_and_asks_for_a_missing_token() {
    let app = new_test_server();
    let raw = serve(&app, "GET", "/api/templates", None);
    let list: Vec<Value> = serde_json::from_str(&raw).unwrap();
    assert_eq!(list.len(), 1, "templates = {list:?}");
    assert_eq!(list[0]["id"], "feature-implementation");
    assert_eq!(list[0]["name"], "Feature Implementation");
    assert_eq!(list[0]["active"], false);
    assert_eq!(list[0]["mcp"]["tokenSet"], false);
    assert_eq!(list[0]["repos"].as_array().unwrap().len(), 4);
    let indexes: Vec<(&str, &str)> = list[0]["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|repo| (repo["kind"].as_str().unwrap(), repo["index"].as_str().unwrap()))
        .collect();
    assert_eq!(
        indexes,
        vec![
            ("backend", "codegraph"),
            ("website", "codegraph"),
            ("mobile", "codegraph"),
            ("document", "obsidian"),
        ]
    );

    let agents = list[0]["agents"].as_array().unwrap();
    assert_eq!(agents.len(), 9, "agents = {agents:?}");
    let writer = agents
        .iter()
        .find(|agent| agent["id"] == "requirement_document")
        .unwrap();
    assert!(
        writer["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["name"] == "Feature description"),
        "inputs = {}",
        writer["inputs"]
    );
    assert!(
        writer["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["name"] == "Files"),
        "outputs = {}",
        writer["outputs"]
    );
    let repos = writer["repos"].as_array().unwrap();
    assert!(
        repos
            .iter()
            .any(|repo| repo["id"] == "document" && repo["name"] == "Document" && repo["readonly"] == false),
        "repos = {repos:?}"
    );
    assert!(
        repos.iter().any(|repo| {
            repo["id"] == "backend"
                && repo["name"] == "Backend"
                && repo["readonly"] == true
                && repo["detail"].as_str().unwrap_or("").contains("impact scope")
        }),
        "repos = {repos:?}"
    );
    assert!(writer["mcps"].as_array().unwrap().is_empty(), "writer mcps");
    assert!(
        writer["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["id"] == "github_cli" && tool["name"] == "GitHub CLI"),
        "writer tools = {}",
        writer["tools"]
    );
    let sends = writer["sends"].as_array().unwrap();
    assert!(
        sends.iter().any(|message| {
            message["to"] == "requirement_designer" && message["send"].as_str().unwrap_or("").contains("design.html")
        }),
        "sends = {sends:?}"
    );
    let designer = agents
        .iter()
        .find(|agent| agent["id"] == "requirement_designer")
        .unwrap();
    assert!(designer["sends"].as_array().unwrap().is_empty(), "designer sends");
    assert!(
        designer["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["name"] == "Requirement folder"),
        "designer inputs = {}",
        designer["inputs"]
    );
    let runner = agents.iter().find(|agent| agent["id"] == "backend_runner").unwrap();
    assert_eq!(runner["sends"][0]["to"], "backend_reviewer");
    assert!(runner["sends"][0]["maxLoops"].as_i64().unwrap() >= 1);
    let mcps = runner["mcps"].as_array().unwrap();
    assert!(
        mcps.iter().any(|mcp| {
            mcp["id"] == "atlassian_jira"
                && mcp["name"] == "Atlassian - Jira"
                && mcp["detail"].as_str().unwrap_or("").contains("parent ticket")
        }),
        "mcps = {mcps:?}"
    );
    let tools = runner["tools"].as_array().unwrap();
    assert!(
        tools
            .iter()
            .any(|tool| tool["id"] == "github_cli" && tool["name"] == "GitHub CLI"),
        "tools = {tools:?}"
    );
}

#[test]
fn applying_feature_implementation_sets_agents_repos_mcp_and_tools() {
    let app = new_test_server();
    let (status, text) = call(&app, "POST", "/api/templates/missing", "{}");
    assert_eq!(status, 404, "{text}");

    let (status, text) = call(&app, "POST", "/api/templates/feature-implementation", "{}");
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("Backend"), "{text}");

    let body = apply_body(&app.root, "token-1");
    let raw = serve(
        &app,
        "POST",
        "/api/templates/feature-implementation",
        Some(body.as_bytes()),
    );
    let state: Value = serde_json::from_str(&raw).unwrap();

    let agents = state["agents"].as_array().unwrap();
    assert!(agents.iter().any(|agent| agent["id"] == "requirement_document"));
    assert!(agents.iter().any(|agent| agent["id"] == "backend_runner"));
    let runner = agents.iter().find(|agent| agent["id"] == "backend_runner").unwrap();
    assert!(runner["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["id"] == "github_cli"));
    let writer = agents
        .iter()
        .find(|agent| agent["id"] == "requirement_document")
        .unwrap();
    assert!(writer["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["id"] == "github_cli"));
    assert!(
        writer["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["name"] == "Feature description"),
        "state inputs = {}",
        writer["inputs"]
    );

    for (kind, index) in [("backend", "codegraph"), ("document", "obsidian")] {
        let repo = state["repos"]
            .as_array()
            .unwrap()
            .iter()
            .find(|repo| repo["kind"] == kind)
            .unwrap();
        assert_eq!(repo["index"], index);
        assert!(
            repo["folder"].as_str().unwrap().ends_with(kind),
            "folder = {}",
            repo["folder"]
        );
    }
    let website = state["repos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|repo| repo["kind"] == "website")
        .unwrap();
    assert!(
        website["services"].as_array().unwrap().is_empty(),
        "the template does not invent services"
    );
    assert_eq!(website["guides"].as_array().unwrap()[0], "AGENTS.md");
    assert_eq!(state["atlassian"]["enabled"], true);
    assert_eq!(state["atlassian"]["apiTokenSet"], true);
    assert_eq!(state["atlassian"]["jira"]["enabled"], true);
    assert_eq!(state["atlassian"]["confluence"]["enabled"], true);
    let github = state["toolChoices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["id"] == "github_cli")
        .unwrap();
    assert_eq!(github["enabled"], true);

    let dir = app.agent_dir().unwrap();
    let mut file = kiki_agentfile::find(&dir, "requirement_document").unwrap().unwrap();
    file.prompt = "Custom prompt line.\n".to_string();
    kiki_agentfile::save(&dir, "requirement_document", &file).unwrap();

    let again = apply_body(&app.root, "");
    let raw = serve(
        &app,
        "POST",
        "/api/templates/feature-implementation",
        Some(again.as_bytes()),
    );
    let state: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        state["atlassian"]["apiTokenSet"], true,
        "a blank token cleared the saved token"
    );
    let kept = kiki_agentfile::find(&dir, "requirement_document").unwrap().unwrap();
    assert_eq!(kept.prompt, "Custom prompt line.\n");

    let list: Vec<Value> = serde_json::from_str(&serve(&app, "GET", "/api/templates", None)).unwrap();
    assert_eq!(list[0]["active"], true);
}

#[test]
fn overwriting_the_template_in_use_replaces_local_agents_and_repositories() {
    let app = new_test_server();
    let (status, text) = call(&app, "POST", "/api/templates/missing/overwrite", "");
    assert_eq!(status, 404, "{text}");
    let (status, text) = call(&app, "POST", "/api/templates/feature-implementation/overwrite", "");
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("not in use"), "{text}");

    let body = apply_body(&app.root, "token-1");
    serve(
        &app,
        "POST",
        "/api/templates/feature-implementation",
        Some(body.as_bytes()),
    );

    let dir = app.agent_dir().unwrap();
    let mut file = kiki_agentfile::find(&dir, "requirement_document").unwrap().unwrap();
    file.prompt = "Custom prompt line.\n".to_string();
    kiki_agentfile::save(&dir, "requirement_document", &file).unwrap();

    let snap = app.load().unwrap();
    app.store
        .save_repo_layout(
            &snap,
            "backend",
            true,
            &["api".to_string()],
            &["NOTES.md".to_string()],
            &[],
        )
        .unwrap();
    let snap = app.load().unwrap();
    let folder = snap.repo("backend").folder.clone();
    app.store.save_repo_index(&snap, "backend", "obsidian").unwrap();

    let raw = serve(
        &app,
        "POST",
        "/api/templates/feature-implementation/overwrite",
        Some(b"{}"),
    );
    let state: Value = serde_json::from_str(&raw).unwrap();
    let kept = kiki_agentfile::find(&dir, "requirement_document").unwrap().unwrap();
    assert!(
        kept.prompt.contains("Requirement Document Writer"),
        "prompt was not replaced: {}",
        kept.prompt
    );
    assert!(!kept.prompt.contains("Custom prompt line"), "custom prompt stayed");

    let backend = state["repos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|repo| repo["kind"] == "backend")
        .unwrap();
    assert_eq!(backend["index"], "codegraph");
    assert_eq!(backend["guides"].as_array().unwrap()[0], "AGENTS.md");
    assert_eq!(backend["folder"], folder);
    assert_eq!(backend["services"].as_array().unwrap()[0], "api");
    assert_eq!(state["atlassian"]["apiTokenSet"], true);

    fs::remove_dir_all(&folder).unwrap();
    file = kiki_agentfile::find(&dir, "requirement_document").unwrap().unwrap();
    file.prompt = "Custom prompt line.\n".to_string();
    kiki_agentfile::save(&dir, "requirement_document", &file).unwrap();
    let (status, text) = call(&app, "POST", "/api/templates/feature-implementation/overwrite", "");
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("does not exist"), "{text}");
    let kept = kiki_agentfile::find(&dir, "requirement_document").unwrap().unwrap();
    assert_eq!(
        kept.prompt, "Custom prompt line.\n",
        "a missing folder still overwrote agents"
    );
}

#[test]
fn a_missing_site_is_refused_before_anything_is_written() {
    let app = new_test_server();
    let mut body: Value = serde_json::from_str(&apply_body(&app.root, "token-1")).unwrap();
    body["jiraUrl"] = json!("");
    body["confluenceUrl"] = json!("");
    let (status, text) = call(&app, "POST", "/api/templates/feature-implementation", &body.to_string());
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("site"), "{text}");
    let snap = app.load().unwrap();
    assert!(
        snap.repo("backend").folder.is_empty(),
        "a folder was saved before the MCP check failed"
    );
    let saved = app.store.atlassian().unwrap();
    assert!(
        saved.api_token.is_empty() && !saved.enabled,
        "MCP was saved before it was valid"
    );
}

fn run_git(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args([
            "-C",
            &dir.to_string_lossy(),
            "-c",
            "user.email=kiki@example.com",
            "-c",
            "user.name=Kiki",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}\n{}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_template_clone_is_created_next_to_the_app() {
    let app = new_test_server();
    let src = tempfile::tempdir().unwrap();
    run_git(src.path(), &["init", "-b", "main"]);
    fs::write(src.path().join("README.md"), "hello\n").unwrap();
    run_git(src.path(), &["add", "README.md"]);
    run_git(src.path(), &["commit", "-m", "init"]);

    let mut body: Value = serde_json::from_str(&apply_body(&app.root, "token-1")).unwrap();
    body["repos"][0] = json!({
        "kind": "backend",
        "gitUrl": format!("file://{}", src.path().display()),
    });
    let raw = serve(
        &app,
        "POST",
        "/api/templates/feature-implementation",
        Some(body.to_string().as_bytes()),
    );
    let state: Value = serde_json::from_str(&raw).unwrap();
    let repo = state["repos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|repo| repo["kind"] == "backend")
        .unwrap();
    let folder = kiki_toolchain::folder(root_str(&app), "backend");
    assert_eq!(repo["folder"], folder);
    assert_eq!(
        fs::read_to_string(std::path::Path::new(&folder).join("README.md")).unwrap(),
        "hello\n"
    );
}

#[test]
fn a_template_clone_uses_the_chosen_folder_path() {
    let app = new_test_server();
    let src = tempfile::tempdir().unwrap();
    run_git(src.path(), &["init", "-b", "main"]);
    fs::write(src.path().join("README.md"), "hello\n").unwrap();
    run_git(src.path(), &["add", "README.md"]);
    run_git(src.path(), &["commit", "-m", "init"]);
    let url = format!("file://{}", src.path().display());

    let mut body: Value = serde_json::from_str(&apply_body(&app.root, "token-1")).unwrap();
    body["repos"][0] = json!({ "kind": "backend", "folder": "relative/backend", "gitUrl": &url });
    let (status, text) = call(&app, "POST", "/api/templates/feature-implementation", &body.to_string());
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("absolute path"), "{text}");
    assert!(
        app.load().unwrap().repos.is_empty(),
        "a relative folder wrote repositories"
    );

    let busy = app.root.join("busy");
    fs::create_dir_all(&busy).unwrap();
    fs::write(busy.join("keep.txt"), "keep\n").unwrap();
    body["repos"][0] = json!({ "kind": "backend", "folder": busy.to_str().unwrap(), "gitUrl": &url });
    let (status, text) = call(&app, "POST", "/api/templates/feature-implementation", &body.to_string());
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("/busy"), "{text}");
    assert!(text.contains("not empty"), "{text}");
    assert!(app.load().unwrap().repos.is_empty(), "a busy folder wrote repositories");

    let picked = app.root.join("picked");
    body["repos"][0] = json!({ "kind": "backend", "folder": picked.to_str().unwrap(), "gitUrl": url, "sparse": "" });
    let raw = serve(
        &app,
        "POST",
        "/api/templates/feature-implementation",
        Some(body.to_string().as_bytes()),
    );
    let state: Value = serde_json::from_str(&raw).unwrap();
    let repo = state["repos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|repo| repo["kind"] == "backend")
        .unwrap();
    assert_eq!(repo["folder"], picked.to_str().unwrap());
    assert_eq!(fs::read_to_string(picked.join("README.md")).unwrap(), "hello\n");
}

#[test]
fn a_template_clone_refuses_a_bad_url_and_a_busy_folder() {
    let app = new_test_server();
    let mut body: Value = serde_json::from_str(&apply_body(&app.root, "token-1")).unwrap();
    body["repos"][0] = json!({ "kind": "backend", "gitUrl": "not a url" });
    let (status, text) = call(&app, "POST", "/api/templates/feature-implementation", &body.to_string());
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("Git URL"), "{text}");
    assert!(app.load().unwrap().repos.is_empty(), "a bad URL wrote repositories");

    let docs = app.root.join("docs");
    fs::create_dir_all(&docs).unwrap();
    fs::write(docs.join("keep.txt"), "keep\n").unwrap();
    body["repos"][0] = json!({ "kind": "backend", "folder": folder(&app.root.join("backend")) });
    body["repos"][3] = json!({
        "kind": "document",
        "gitUrl": "https://github.com/example/docs.git",
    });
    let (status, text) = call(&app, "POST", "/api/templates/feature-implementation", &body.to_string());
    assert_eq!(status, 400, "{text}");
    assert!(text.contains("/docs"), "{text}");
    assert!(text.contains("not empty"), "{text}");
    assert!(app.load().unwrap().repos.is_empty(), "a busy folder wrote repositories");
}
