use super::*;

use std::fs;
use std::path::Path;

#[test]
fn resolve_defaults_to_agents_beside_app() {
    let td = tmp();
    let root = s(td.path());
    let got = resolve(&root, "").unwrap();
    assert_eq!(got, s(&td.path().join(".kiki").join("agents")));
}

#[test]
fn resolve_rejects_relative_path() {
    let td = tmp();
    let root = s(td.path());
    assert!(
        resolve(&root, "agents").is_err(),
        "expected an error for a relative agent path"
    );
}

#[test]
fn ensure_creates_the_folder_and_writes_no_agents() {
    let td = tmp();
    let dir = s(&td.path().join("agents"));
    ensure(&dir, "cursor").unwrap();
    assert!(Path::new(&dir).is_dir());
    assert!(
        !Path::new(&dir).join("requirement").exists(),
        "ensure wrote catalog agents into an empty folder"
    );
}

#[test]
fn ensure_moves_flat_file_and_leaves_prompt() {
    let td = tmp();
    let dir = agents_dir(&td);
    fs::create_dir_all(&dir).unwrap();
    let flat = Path::new(&dir).join("backend_runner.md");
    let body = "---\nid: backend_runner\nname: Senior Backend Developer\ndescription: Implements a backend ticket.\nai_tool: cursor\nmodel: auto\nrepos:\n    - backend\nworks_with: backend_reviewer\n---\n\nCustom prompt line.\n";
    fs::write(&flat, body).unwrap();
    ensure(&dir, "cursor").unwrap();
    assert!(
        !flat.exists(),
        "flat agent file was left at the top of the agent folder"
    );
    let moved = fs::read_to_string(Path::new(&dir).join("backend").join("backend_runner.md")).unwrap();
    assert_eq!(moved, body, "moving into the category folder changed the file");
    let files = list(&dir).unwrap();
    assert!(
        files.len() == 1 && files[0].category == "backend" && files[0].id == "backend_runner",
        "files = {files:?}"
    );
    assert!(
        files[0].works_with.len() == 1
            && files[0].works_with[0].id == "backend_reviewer"
            && files[0].works_with[0].handoffs.is_empty(),
        "works with = {:?}",
        files[0].works_with
    );
    assert!(
        !Path::new(&dir)
            .join("requirement")
            .join("requirement_document.md")
            .exists(),
        "Ensure created a catalog agent after the folder already had an agent file"
    );
}
