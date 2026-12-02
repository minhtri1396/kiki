//! Tests for the agent folder: saving and parsing.

use crate::*;

use std::path::Path;

mod catalog;
mod lifecycle;
mod parse;
mod save;

pub(super) fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

pub(super) fn s(p: &Path) -> String {
    p.to_str().unwrap().to_string()
}

pub(super) fn agents_dir(td: &tempfile::TempDir) -> String {
    s(&td.path().join("agents"))
}

pub(super) fn find_ok(dir: &str, id: &str) -> File {
    find(dir, id).unwrap().unwrap_or_else(|| panic!("agent {id} not found"))
}

/// Writes the few agent files the save and delete tests start from.
pub(super) fn seed(dir: &str) {
    use std::fs;
    use std::path::Path;
    let root = Path::new(dir);
    fs::create_dir_all(root.join("requirement")).unwrap();
    fs::create_dir_all(root.join("backend")).unwrap();
    let write = |rel: &str, body: &str| fs::write(root.join(rel), body).unwrap();
    write(
        "requirement/requirement_document.md",
        "---\nid: requirement_document\nname: Document Writer\ndescription: Writes the requirement.\nenabled: true\nai_tool: cursor\nmodel: auto\nrepos:\n    - id: document\n      description: Write the requirement files.\nworks_with: requirement_designer\n---\n\n# Agent: Document Writer\n\nWrite the requirement.\n",
    );
    write(
        "requirement/requirement_designer.md",
        "---\nid: requirement_designer\nname: UI Designer\ndescription: Draws the design.\nenabled: true\nai_tool: cursor\nmodel: auto\nrepos:\n    - id: document\nworks_with: requirement_document\n---\n\n# Agent: UI Designer\n\nDraw the design.\n",
    );
    write(
        "requirement/requirement_planner.md",
        "---\nid: requirement_planner\nname: Planner\ndescription: Plans the tickets.\nenabled: true\nai_tool: cursor\nmodel: auto\nrepos:\n    - id: document\n---\n\n# Agent: Planner\n\nPlan the tickets.\n",
    );
    write(
        "backend/backend_runner.md",
        "---\nid: backend_runner\nname: Senior Backend Developer\ndescription: Implements a backend ticket.\nenabled: true\nai_tool: cursor\nmodel: auto\nrepos:\n    - id: backend\nworks_with: backend_reviewer\n---\n\n# Agent: Senior Backend Developer\n\nRunner prompt line.\n",
    );
    write(
        "backend/backend_reviewer.md",
        "---\nid: backend_reviewer\nname: Backend Reviewer\ndescription: Reviews the pull request.\nenabled: true\nai_tool: cursor\nmodel: auto\nrepos:\n    - id: backend\nworks_with: backend_runner\n---\n\n# Agent: Backend Reviewer\n\nReview the pull request.\n",
    );
}
