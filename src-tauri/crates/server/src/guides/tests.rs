use std::path::Path;

use crate::tasks::test_support::{call, new_task_test_server};
use crate::Server;

fn use_backend_folder(app: &Server, folder: &Path) {
    let mut snap = app.store.load().unwrap();
    let repo = snap.repos.iter_mut().find(|repo| repo.kind == "backend").unwrap();
    repo.folder = folder.to_string_lossy().into_owned();
    app.store.save(&snap).unwrap();
}

fn write(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, body).unwrap();
}

#[test]
fn a_missing_guide_is_empty_and_saving_creates_it() {
    let (app, tmp) = new_task_test_server();
    let repo = tmp.path().join("backend");
    std::fs::create_dir_all(&repo).unwrap();
    use_backend_folder(&app, &repo);

    let (status, text) = call(&app, "GET", "/api/repos/backend/guide?path=docs%2FRULES.md", None);
    assert_eq!(status, 200, "{text}");
    let body: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["path"], "docs/RULES.md");
    assert_eq!(body["exists"], false);
    assert_eq!(body["empty"], true);
    assert_eq!(body["content"], "");

    let (status, text) = call(
        &app,
        "PUT",
        "/api/repos/backend/guide",
        Some("{\"path\":\"docs/RULES.md\",\"content\":\"# Rules\\n\\nFollow them.\"}"),
    );
    assert_eq!(status, 200, "{text}");
    let body: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["exists"], true);
    assert_eq!(body["empty"], false);
    assert_eq!(
        std::fs::read_to_string(repo.join("docs/RULES.md")).unwrap(),
        "# Rules\n\nFollow them."
    );

    let (status, text) = call(&app, "GET", "/api/repos/backend/guide?path=docs/RULES.md", None);
    assert_eq!(status, 200, "{text}");
    let body: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["content"], "# Rules\n\nFollow them.");
}

#[test]
fn a_blank_file_and_an_absolute_path_inside_the_repository_are_empty() {
    let (app, tmp) = new_task_test_server();
    let repo = tmp.path().join("backend");
    write(&repo.join("AGENTS.md"), "  \n");
    use_backend_folder(&app, &repo);

    let (status, text) = call(&app, "GET", "/api/repos/backend/guide?path=AGENTS.md", None);
    assert_eq!(status, 200, "{text}");
    let body: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["exists"], true);
    assert_eq!(body["empty"], true);

    let absolute = repo.join("AGENTS.md");
    let query = format!(
        "/api/repos/backend/guide?path={}",
        urlencoding(&absolute.to_string_lossy())
    );
    let (status, text) = call(&app, "GET", &query, None);
    assert_eq!(status, 200, "{text}");
    let body: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["path"], "AGENTS.md");
    assert_eq!(body["empty"], true);
}

#[test]
fn a_path_outside_the_repository_is_refused() {
    let (app, tmp) = new_task_test_server();
    let repo = tmp.path().join("backend");
    write(&repo.join("AGENTS.md"), "# Stay\n");
    write(&tmp.path().join("secret.md"), "secret");
    std::os::unix::fs::symlink(tmp.path().join("secret.md"), repo.join("leak.md")).unwrap();
    use_backend_folder(&app, &repo);

    for path in ["../secret.md", "leak.md", "/etc/passwd", "notes.txt", ""] {
        let query = format!("/api/repos/backend/guide?path={}", urlencoding(path));
        let (status, text) = call(&app, "GET", &query, None);
        assert!(status == 400, "{path} status = {status} body = {text}");
        assert!(!text.contains("secret"), "{path} leaked: {text}");
    }

    let (status, text) = call(
        &app,
        "PUT",
        "/api/repos/backend/guide",
        Some("{\"path\":\"../secret.md\",\"content\":\"no\"}"),
    );
    assert_eq!(status, 400, "{text}");
    assert_eq!(std::fs::read_to_string(tmp.path().join("secret.md")).unwrap(), "secret");

    let (missing, text) = call(&app, "GET", "/api/repos/missing/guide?path=AGENTS.md", None);
    assert_eq!(missing, 404, "{text}");
    let (empty, text) = call(&app, "GET", "/api/repos/website/guide?path=AGENTS.md", None);
    assert_eq!(empty, 400, "{text}");
    assert!(text.contains("no folder"), "{text}");
}

fn urlencoding(raw: &str) -> String {
    let mut out = String::new();
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}
