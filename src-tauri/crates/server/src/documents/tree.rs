//! The folder tree of HTML files inside one repository.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::api_error::{ApiError, ApiResult};

#[derive(Serialize)]
pub(crate) struct Node {
    name: String,
    path: String,
    dir: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    children: Vec<Node>,
}

/// Folders that contain an HTML file, and those HTML files. Hidden folders, `node_modules`, and
/// `target` are left out so the tree stays the documents the user would open.
pub(crate) fn list_html(root: &Path) -> ApiResult<Vec<Node>> {
    let mut seen = HashSet::new();
    walk(root, root, "", &mut seen)
}

fn walk(root: &Path, dir: &Path, rel: &str, seen: &mut HashSet<PathBuf>) -> ApiResult<Vec<Node>> {
    let canon = match std::fs::canonicalize(dir) {
        Ok(path) => path,
        Err(_) => return Ok(Vec::new()),
    };
    if !canon.starts_with(root) || !seen.insert(canon) {
        return Ok(Vec::new());
    }
    let read = match std::fs::read_dir(dir) {
        Ok(read) => read,
        Err(err) if rel.is_empty() => return Err(ApiError::new(500, format!("read folder: {err}"))),
        Err(_) => return Ok(Vec::new()),
    };
    let mut dirs = Vec::new();
    let mut files = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if skipped(&name) {
            continue;
        }
        let path = entry.path();
        let meta = match std::fs::metadata(&path) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        let child_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if meta.is_dir() {
            let children = walk(root, &path, &child_rel, seen)?;
            if !children.is_empty() {
                dirs.push(Node {
                    name,
                    path: child_rel,
                    dir: true,
                    children,
                });
            }
        } else if meta.is_file() && is_html(&name) {
            files.push(Node {
                name,
                path: child_rel,
                dir: false,
                children: Vec::new(),
            });
        }
    }
    dirs.sort_by(|a, b| cmp_name(&a.name, &b.name));
    files.sort_by(|a, b| cmp_name(&a.name, &b.name));
    dirs.extend(files);
    Ok(dirs)
}

fn skipped(name: &str) -> bool {
    name.starts_with('.') || name == "node_modules" || name == "target"
}

fn is_html(name: &str) -> bool {
    matches!(
        Path::new(name)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.to_ascii_lowercase())
            .as_deref(),
        Some("html" | "htm")
    )
}

fn cmp_name(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase().cmp(&right.to_lowercase())
}
