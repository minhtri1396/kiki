//! Read and write one guide file inside a repository folder.
//!
//! A guide is a markdown path such as `AGENTS.md` or `docs/RULES.md`. A missing file is empty:
//! saving content creates it.

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use kiki_agentdef::valid_guide_path;
use kiki_toolchain as toolchain;
use serde::{Deserialize, Serialize};

use crate::api_error::{ApiError, ApiResult, OrStatus};
use crate::controller::Controller;
use crate::http::{read_json, write_json, Request, Response, Router};
use crate::Server;

/// `GET` and `PUT /api/repos/{kind}/guide`.
pub(crate) struct GuideController;

impl Controller for GuideController {
    fn register(router: &mut Router<Server>) {
        router.api("GET /api/repos/{kind}/guide", GuideController::read);
        router.api("PUT /api/repos/{kind}/guide", GuideController::write);
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct WriteBody {
    path: String,
    content: String,
}

#[derive(Serialize)]
struct GuideFile {
    path: String,
    location: String,
    exists: bool,
    empty: bool,
    content: String,
}

impl GuideController {
    fn read(server: &Server, req: &Request) -> ApiResult<Response> {
        let (root, folder) = repo_folder(server, req.path_value("kind"))?;
        let rel = relative_guide(&root, &folder, req.query_get("path"))?;
        Ok(write_json(200, &read_guide(&root, &rel)?))
    }

    fn write(server: &Server, req: &Request) -> ApiResult<Response> {
        let (root, folder) = repo_folder(server, req.path_value("kind"))?;
        let body: WriteBody = read_json(req)?;
        let rel = relative_guide(&root, &folder, &body.path)?;
        Ok(write_json(200, &write_guide(&root, &rel, &body.content)?))
    }
}

fn repo_folder(server: &Server, kind: &str) -> ApiResult<(PathBuf, String)> {
    let kind = kind.trim();
    if !toolchain::repo_id(kind) {
        return Err(ApiError::not_found("That repository was not found."));
    }
    let snap = server.load().or_status(500)?;
    let repo = snap
        .repos
        .iter()
        .find(|repo| repo.kind == kind)
        .ok_or_else(|| ApiError::not_found("That repository was not found."))?;
    let folder = repo.folder.trim();
    if folder.is_empty() {
        return Err(ApiError::bad_request("This repository has no folder."));
    }
    let path = PathBuf::from(folder);
    if !path.is_dir() {
        return Err(ApiError::not_found("That folder is missing."));
    }
    Ok((path.canonicalize().or_status(500)?, folder.to_string()))
}

/// A path the user typed, as a markdown file inside `root`.
/// An absolute path is kept only when it already sits in the repository, and comes back relative.
fn relative_guide(root: &Path, folder: &str, raw: &str) -> ApiResult<String> {
    let mut raw = raw.trim().replace('\\', "/");
    if raw.is_empty() {
        return Err(ApiError::bad_request("Enter a guide file name or path."));
    }
    if raw.starts_with('/') {
        raw = strip_root(&raw, root, folder)?;
    }
    while let Some(rest) = raw.strip_prefix("./") {
        raw = rest.to_string();
    }
    if !valid_guide_path(&raw) {
        return Err(ApiError::bad_request(
            "Enter a markdown file in this repository, such as AGENTS.md or docs/AGENTS.md.",
        ));
    }
    Ok(raw)
}

fn strip_root(raw: &str, root: &Path, folder: &str) -> ApiResult<String> {
    for prefix in [
        root.to_string_lossy().trim_end_matches('/').to_string(),
        folder.trim().trim_end_matches('/').to_string(),
    ] {
        if prefix.is_empty() {
            continue;
        }
        if let Some(rest) = raw.strip_prefix(&format!("{prefix}/")) {
            if !rest.is_empty() {
                return Ok(rest.to_string());
            }
        }
    }
    Err(ApiError::bad_request("That path is outside the repository."))
}

fn file_under(root: &Path, rel: &str) -> PathBuf {
    let mut full = root.to_path_buf();
    for part in rel.split('/') {
        full.push(part);
    }
    full
}

fn read_guide(root: &Path, rel: &str) -> ApiResult<GuideFile> {
    let full = file_under(root, rel);
    match std::fs::symlink_metadata(&full) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = full.parent() {
                if parent.exists() && !parent.is_dir() {
                    return Err(ApiError::bad_request("That path is not a file."));
                }
            }
            Ok(GuideFile {
                path: rel.to_string(),
                location: full.display().to_string(),
                exists: false,
                empty: true,
                content: String::new(),
            })
        }
        Err(err) => Err(ApiError::from_anyhow(500, &err.into())),
        Ok(meta) if meta.file_type().is_symlink() || meta.is_file() => {
            let canon = std::fs::canonicalize(&full).or_status(500)?;
            let content = text_file(root, &canon)?;
            Ok(GuideFile {
                path: rel.to_string(),
                location: canon.display().to_string(),
                exists: true,
                empty: content.trim().is_empty(),
                content,
            })
        }
        Ok(_) => Err(ApiError::bad_request("That path is not a file.")),
    }
}

fn write_guide(root: &Path, rel: &str, content: &str) -> ApiResult<GuideFile> {
    let full = file_under(root, rel);
    if let Ok(meta) = std::fs::symlink_metadata(&full) {
        if !meta.file_type().is_symlink() && !meta.is_file() {
            return Err(ApiError::bad_request("That path is not a file."));
        }
        let canon = std::fs::canonicalize(&full).or_status(500)?;
        text_file(root, &canon)?;
    }
    let parent = full
        .parent()
        .ok_or_else(|| ApiError::bad_request("That path is outside the repository."))?;
    std::fs::create_dir_all(parent).or_status(500)?;
    let parent = std::fs::canonicalize(parent).or_status(500)?;
    if !parent.starts_with(root) {
        return Err(ApiError::bad_request("That path is outside the repository."));
    }
    let dest = if full.exists() {
        std::fs::canonicalize(&full).or_status(500)?
    } else {
        parent.join(full.file_name().unwrap_or_default())
    };
    if !dest.starts_with(root) {
        return Err(ApiError::bad_request("That path is outside the repository."));
    }
    std::fs::write(&dest, content.as_bytes()).or_status(500)?;
    Ok(GuideFile {
        path: rel.to_string(),
        location: dest.display().to_string(),
        exists: true,
        empty: content.trim().is_empty(),
        content: content.to_string(),
    })
}

/// The text of a file that stays inside `root`.
fn text_file(root: &Path, file: &Path) -> ApiResult<String> {
    if !file.starts_with(root) || !file.is_file() {
        return Err(ApiError::bad_request("That path is outside the repository."));
    }
    let bytes = std::fs::read(file).or_status(500)?;
    String::from_utf8(bytes).map_err(|_| ApiError::bad_request("This file is not text."))
}
