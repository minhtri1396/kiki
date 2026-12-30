//! HTML files in a repository folder.
//!
//! The tree route lists folders and only `.html` / `.htm` files. The file route serves any file
//! inside that folder, under `/documents/{repo}/...`, so a page's relative styles, scripts, and
//! images keep working when the web UI shows it in a frame.
//!
//! The file route is not a router pattern: the path has a variable number of segments.

mod tree;

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use crate::api_error::{ApiError, ApiResult, OrStatus};
use crate::controller::Controller;
use crate::http::{write_err, write_json, Request, Response, Router};
use crate::Server;

pub(crate) use tree::list_html;

/// `GET /api/documents?repo=`.
pub(crate) struct DocumentController;

impl Controller for DocumentController {
    fn register(router: &mut Router<Server>) {
        router.api("GET /api/documents", DocumentController::tree);
    }
}

impl DocumentController {
    fn tree(server: &Server, req: &Request) -> ApiResult<Response> {
        let kind = decode_segment(req.query_get("repo"));
        if !kind_ok(&kind) {
            return Err(ApiError::bad_request("Choose a repository."));
        }
        let root = repo_root(server, &kind)?;
        let entries = list_html(&root)?;
        Ok(write_json(
            200,
            &serde_json::json!({
                "repo": kind,
                "folder": root.display().to_string(),
                "entries": entries,
            }),
        ))
    }
}

/// Serves `GET` and `HEAD /documents/{repo}/{path}` when `req` is one of those paths.
pub(crate) fn serve_file(server: &Server, req: &Request) -> Option<Response> {
    let rest = req.path.strip_prefix("/documents/")?;
    if req.method != "GET" && req.method != "HEAD" {
        return Some(write_err(405, &"Method not allowed"));
    }
    Some(match open_document(server, req, rest) {
        Ok(response) => response,
        Err(err) => err.into_response(),
    })
}

fn open_document(server: &Server, req: &Request, rest: &str) -> ApiResult<Response> {
    let (kind, rel) = split_target(rest)?;
    let root = repo_root(server, &kind)?;
    let file = file_inside(&root, &rel)?;
    let mut bytes = std::fs::read(&file).or_status(500)?;
    let content_type = content_type_for(&rel);
    let html = content_type.starts_with("text/html");
    if html {
        bytes = with_find_script(bytes);
    }
    Ok(file_response(bytes, content_type, &request_origin(server, req), html))
}

fn split_target(rest: &str) -> ApiResult<(String, String)> {
    let (kind, file) = rest
        .split_once('/')
        .ok_or_else(|| ApiError::not_found("That file was not found."))?;
    let kind = decode_segment(kind);
    if !kind_ok(&kind) {
        return Err(ApiError::bad_request("Choose a repository."));
    }
    if file.is_empty() {
        return Err(ApiError::not_found("That file was not found."));
    }
    Ok((kind, file.to_string()))
}

fn repo_root(server: &Server, kind: &str) -> ApiResult<PathBuf> {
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
    path.canonicalize().or_status(500)
}

fn file_inside(root: &Path, rel: &str) -> ApiResult<PathBuf> {
    let mut full = root.to_path_buf();
    for seg in rel.split('/') {
        let seg = decode_segment(seg);
        if !segment_ok(&seg) {
            return Err(ApiError::bad_request("That path is outside the repository."));
        }
        full.push(seg);
    }
    let file = std::fs::canonicalize(&full).map_err(|_| ApiError::not_found("That file was not found."))?;
    if !file.starts_with(root) {
        return Err(ApiError::bad_request("That path is outside the repository."));
    }
    if !file.is_file() {
        return Err(ApiError::not_found("That file was not found."));
    }
    Ok(file)
}

fn kind_ok(kind: &str) -> bool {
    segment_ok(kind)
}

/// A single path segment that cannot climb out of the repository or into a hidden folder.
fn segment_ok(seg: &str) -> bool {
    !seg.is_empty() && seg != "." && seg != ".." && !seg.starts_with('.') && !seg.contains(['/', '\\', '\0'])
}

fn decode_segment(raw: &str) -> String {
    let raw = raw.trim();
    url::form_urlencoded::parse(format!("v={}", raw.replace('+', "%2B")).as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .unwrap_or_else(|| raw.to_string())
}

fn request_origin(server: &Server, req: &Request) -> String {
    let stored = {
        let guard = server.guard.lock().unwrap_or_else(|err| err.into_inner());
        guard.url.trim().trim_end_matches('/').to_string()
    };
    if !stored.is_empty() {
        return stored;
    }
    let host = req.header("host").trim();
    if host.is_empty() {
        String::new()
    } else {
        format!("http://{host}")
    }
}

fn file_response(bytes: Vec<u8>, content_type: &str, origin: &str, html: bool) -> Response {
    let mut response = Response::new(200)
        .with_header("Content-Type", content_type)
        .with_header("X-Content-Type-Options", "nosniff")
        .with_header("Cache-Control", "no-store")
        .with_header("Access-Control-Allow-Origin", "null")
        .with_body(bytes);
    if html && !origin.is_empty() {
        let documents = format!("{origin}/documents/");
        let policy = format!(
            "default-src * data: blob: 'unsafe-inline' 'unsafe-eval'; connect-src {documents} https:; form-action {documents}; base-uri {documents}"
        );
        response.set_header("Content-Security-Policy", &policy);
    }
    response
}

/// The page search runs inside the frame. The frame is a unique origin, so the app cannot read its
/// document. This script listens for a query from the parent and marks matches in the page.
const FIND_SCRIPT: &str = r##"<script data-kiki-find>
(function () {
  var marks = [];
  var index = 0;
  function report(count, current) {
    window.parent.postMessage({ source: "kiki-find", count: count, index: current }, "*");
  }
  function ensureStyle() {
    if (document.getElementById("kiki-find-style")) return;
    var style = document.createElement("style");
    style.id = "kiki-find-style";
    style.textContent = "mark[data-kiki-find]{background:#ffe08a!important;color:inherit;padding:0;border-radius:2px;pointer-events:none!important}mark[data-kiki-find][data-kiki-current]{background:#f5a524!important}";
    (document.head || document.documentElement).appendChild(style);
  }
  function clearMarks() {
    var nodes = document.querySelectorAll("mark[data-kiki-find]");
    for (var i = 0; i < nodes.length; i++) {
      var mark = nodes[i];
      var parent = mark.parentNode;
      while (mark.firstChild) parent.insertBefore(mark.firstChild, mark);
      parent.removeChild(mark);
      parent.normalize();
    }
    marks = [];
    index = 0;
  }
  function hidden(node) {
    var parent = node.parentElement;
    if (!parent) return true;
    var tag = parent.tagName;
    if (tag === "SCRIPT" || tag === "STYLE" || tag === "NOSCRIPT" || tag === "TEXTAREA") return true;
    return !!parent.closest("[hidden], mark[data-kiki-find]");
  }
  function collect(query) {
    var root = document.body || document.documentElement;
    var walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    var lower = query.toLowerCase();
    var ranges = [];
    var node;
    while ((node = walker.nextNode())) {
      if (!node.nodeValue || hidden(node)) continue;
      var text = node.nodeValue;
      var folded = text.toLowerCase();
      var from = 0;
      while (from < folded.length) {
        var at = folded.indexOf(lower, from);
        if (at < 0) break;
        ranges.push({ node: node, start: at, end: at + query.length });
        from = at + query.length;
      }
    }
    return ranges;
  }
  function apply(query) {
    clearMarks();
    ensureStyle();
    var ranges = collect(query);
    var groups = new Map();
    for (var i = 0; i < ranges.length; i++) {
      var range = ranges[i];
      var list = groups.get(range.node);
      if (list) list.push(range);
      else groups.set(range.node, [range]);
    }
    groups.forEach(function (list, node) {
      list.sort(function (a, b) { return b.start - a.start; });
      var current = node;
      for (var n = 0; n < list.length; n++) {
        var item = list[n];
        if (item.end > current.nodeValue.length) continue;
        current.splitText(item.end);
        var mid = current.splitText(item.start);
        var mark = document.createElement("mark");
        mark.setAttribute("data-kiki-find", "");
        mid.parentNode.insertBefore(mark, mid);
        mark.appendChild(mid);
      }
    });
    marks = Array.prototype.slice.call(document.querySelectorAll("mark[data-kiki-find]"));
    if (!marks.length) report(0, 0);
    else show(0, false);
  }
  function show(next, forceMark) {
    index = (next + marks.length) % marks.length;
    for (var i = 0; i < marks.length; i++) {
      if (i === index) marks[i].setAttribute("data-kiki-current", "");
      else marks[i].removeAttribute("data-kiki-current");
    }
    var keepSection = !forceMark && hashAt && Date.now() - hashAt < 1000 && scrollToHash(hashWanted || location.hash);
    if (!keepSection) {
      hashAt = 0;
      marks[index].scrollIntoView({ block: "center", inline: "nearest" });
    }
    report(marks.length, index + 1);
  }
  var hashWanted = location.hash || "";
  var hashAt = hashWanted ? Date.now() : 0;
  function hashTarget(hash) {
    if (!hash || hash.length < 2 || hash.charAt(0) !== "#") return null;
    var id = hash.slice(1);
    try { id = decodeURIComponent(id); } catch (error) { return null; }
    if (!id) return null;
    return document.getElementById(id) || (document.getElementsByName ? document.getElementsByName(id)[0] : null) || null;
  }
  function scrollToHash(hash) {
    var target = hashTarget(hash || location.hash);
    if (!target || !target.scrollIntoView) return false;
    target.scrollIntoView({ block: "start", inline: "nearest" });
    return true;
  }
  function noteHash(hash) {
    hashWanted = hash || location.hash || "";
    hashAt = Date.now();
    setTimeout(function () { scrollToHash(hashWanted); }, 0);
  }
  function samePageHash(href) {
    var at = href.indexOf("#");
    if (at < 0) return "";
    var hash = href.slice(at);
    if (hash.length < 2) return "";
    var before = href.slice(0, at);
    if (!before) return hash;
    var file = location.pathname.split("/").pop();
    if (before === file || before === "./" + file) return hash;
    return "";
  }
  document.addEventListener("click", function (event) {
    var node = event.target;
    if (!node) return;
    if (node.nodeType !== 1) node = node.parentElement;
    if (!node || !node.closest) return;
    var link = node.closest("a[href]");
    if (!link) return;
    var hash = samePageHash(link.getAttribute("href") || "");
    if (!hash) return;
    noteHash(hash);
  }, true);
  window.addEventListener("hashchange", function () { noteHash(location.hash); });
  window.addEventListener("message", function (event) {
    if (event.source !== window.parent) return;
    var data = event.data || {};
    if (data.source !== "kiki-find") return;
    var query = String(data.query || "");
    if (data.action === "clear" || (data.action === "query" && !query.trim())) {
      clearMarks();
      report(0, 0);
      return;
    }
    if (data.action === "query") apply(query.trim());
    if (data.action === "step" && marks.length) show(index + (data.delta || 1), true);
  });
})();
</script>"##;

fn with_find_script(bytes: Vec<u8>) -> Vec<u8> {
    let script = FIND_SCRIPT.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() + script.len());
    if let Some(at) = find_last_tag(&bytes, b"</body>") {
        out.extend_from_slice(&bytes[..at]);
        out.extend_from_slice(script);
        out.extend_from_slice(&bytes[at..]);
        return out;
    }
    out.extend_from_slice(&bytes);
    out.extend_from_slice(script);
    out
}

fn find_last_tag(bytes: &[u8], tag: &[u8]) -> Option<usize> {
    if tag.is_empty() || bytes.len() < tag.len() {
        return None;
    }
    bytes
        .windows(tag.len())
        .rposition(|window| window.eq_ignore_ascii_case(tag))
}

fn content_type_for(rel: &str) -> &'static str {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    match Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
        .as_deref()
    {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("json" | "map") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml",
        Some("pdf") => "application/pdf",
        Some("wasm") => "application/wasm",
        Some("mp4") => "video/mp4",
        Some("webm") => "video/webm",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        _ => "application/octet-stream",
    }
}
