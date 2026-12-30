use std::path::Path;

use crate::http::Request;
use crate::tasks::test_support::{call, new_task_test_server};
use crate::Server;

fn use_document_folder(app: &Server, folder: &Path) {
    let mut snap = app.store.load().unwrap();
    let repo = snap.repos.iter_mut().find(|repo| repo.kind == "document").unwrap();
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
fn the_tree_lists_html_files_and_skips_the_rest() {
    let (app, tmp) = new_task_test_server();
    let docs = tmp.path().join("docs");
    write(&docs.join("home.html"), "<h1>Home</h1>");
    write(&docs.join("guide/spec.htm"), "<p>Spec</p>");
    write(&docs.join("notes.md"), "no");
    write(&docs.join("node_modules/pkg/hidden.html"), "<p>hidden</p>");
    write(&docs.join(".git/config.html"), "<p>git</p>");
    write(&docs.join("empty/readme.txt"), "no");
    use_document_folder(&app, &docs);

    let (status, text) = call(&app, "GET", "/api/documents?repo=document", None);
    assert_eq!(status, 200, "{text}");
    let body: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(body["repo"], "document");
    let entries = body["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["path"], "guide");
    assert_eq!(entries[0]["children"][0]["path"], "guide/spec.htm");
    assert_eq!(entries[1]["path"], "home.html");
    assert!(entries[1].get("children").is_none());
}

#[test]
fn a_page_and_its_stylesheet_are_served_from_the_repository() {
    let (app, tmp) = new_task_test_server();
    let docs = tmp.path().join("docs");
    write(&docs.join("guide/home.html"), "<h1>Hi</h1>");
    write(&docs.join("guide/page.css"), "body{}");
    write(&docs.join("My File.html"), "<p>spaced</p>");
    use_document_folder(&app, &docs);
    app.note_listen_url("127.0.0.1:9");

    let page = app.handle(&Request::new("GET", "/documents/document/guide/home.html"));
    assert_eq!(page.status, 200);
    assert_eq!(page.header("Content-Type"), "text/html; charset=utf-8");
    assert!(page
        .header("Content-Security-Policy")
        .contains("http://127.0.0.1:9/documents/"));
    assert_eq!(page.header("Access-Control-Allow-Origin"), "null");
    let page_text = page.into_text();
    assert!(page_text.contains("<h1>Hi</h1>"), "{page_text}");
    assert!(page_text.contains("data-kiki-find"), "{page_text}");
    assert!(page_text.contains("pointer-events:none"), "{page_text}");
    assert!(page_text.contains("hashchange"), "{page_text}");

    let css = app.handle(&Request::new("GET", "/documents/document/guide/page.css"));
    assert_eq!(css.status, 200);
    assert_eq!(css.header("Content-Type"), "text/css; charset=utf-8");
    assert_eq!(css.into_text(), "body{}");

    let spaced = app.handle(&Request::new("GET", "/documents/document/My%20File.html"));
    assert_eq!(spaced.status, 200);
    let spaced_text = spaced.into_text();
    assert!(spaced_text.contains("<p>spaced</p>"), "{spaced_text}");
    assert!(spaced_text.contains("data-kiki-find"), "{spaced_text}");
}

#[test]
fn the_find_script_lands_before_the_closing_body_tag() {
    let raw = b"<html><BODY><p>Hi</p></BODY></html>".to_vec();
    let text = String::from_utf8(super::with_find_script(raw)).unwrap();
    let script = text.find("data-kiki-find").unwrap();
    let close = text.find("</BODY>").unwrap();
    assert!(script < close, "{text}");
    assert!(text.contains("<p>Hi</p>"), "{text}");
}

#[test]
fn a_path_outside_the_repository_is_refused() {
    let (app, tmp) = new_task_test_server();
    let docs = tmp.path().join("docs");
    write(&docs.join("home.html"), "<h1>Home</h1>");
    write(&tmp.path().join("secret.html"), "secret");
    std::os::unix::fs::symlink(tmp.path().join("secret.html"), docs.join("leak.html")).unwrap();
    use_document_folder(&app, &docs);

    for path in [
        "/documents/document/../secret.html",
        "/documents/document/%2e%2e/secret.html",
        "/documents/document/leak.html",
        "/documents/document/.git/config",
    ] {
        let (status, text) = call(&app, "GET", path, None);
        assert!(status == 400 || status == 404, "{path} status = {status} body = {text}");
        assert!(!text.contains("secret"), "{path} leaked: {text}");
    }

    let (missing, _) = call(&app, "GET", "/api/documents?repo=missing", None);
    assert_eq!(missing, 404);
    let (empty, text) = call(&app, "GET", "/api/documents?repo=backend", None);
    assert_eq!(empty, 400, "{text}");
}
