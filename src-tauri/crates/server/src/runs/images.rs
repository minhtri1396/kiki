//! Pasted images on a reply. Orca only accepts text, so each image is saved in the agent's repository
//! and the reply names that file for the agent to read.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use kiki_util::path;

/// One image the web UI pasted, still base64.
pub(crate) struct IncomingImage {
    pub media_type: String,
    pub data: String,
}

/// Why a pasted image was refused, in words the user can act on.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ImageError(pub String);

impl std::fmt::Display for ImageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImageError {}

const MAX_IMAGES: usize = 6;
const MAX_BYTES: usize = 4 * 1024 * 1024;

static IMAGE_SEQ: AtomicU64 = AtomicU64::new(1);

/// Writes each image under `{folder}/.kiki/attachments/{task_id}` and returns the absolute paths.
/// The `.kiki` folder is added to the repository's gitignore when that repository is a git checkout.
pub(crate) fn store_images(folder: &str, task_id: &str, images: &[IncomingImage]) -> Result<Vec<String>> {
    if images.is_empty() {
        return Ok(Vec::new());
    }
    let decoded = decode_images(images).map_err(anyhow::Error::from)?;
    let root = path::clean(folder.trim());
    let task_id = task_id.trim();
    if root.is_empty() || root == "." || task_id.is_empty() || task_id.contains(['/', '\\']) {
        return Err(anyhow!("The image could not be saved."));
    }
    let dir = path::join(&[&root, ".kiki", "attachments", task_id]);
    if !inside(&root, &dir) {
        return Err(anyhow!("The image could not be saved."));
    }
    std::fs::create_dir_all(&dir)?;
    let _ = kiki_gitignore::index(&root, &[".kiki"]);
    let mut paths = Vec::with_capacity(decoded.len());
    for (index, (ext, bytes)) in decoded.iter().enumerate() {
        let seq = IMAGE_SEQ.fetch_add(1, Ordering::Relaxed);
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let name = format!("{millis}-{seq}-{index:02}.{ext}");
        let full = path::join(&[&dir, &name]);
        if !inside(&dir, &full) {
            remove_files(&paths);
            return Err(anyhow!("The image could not be saved."));
        }
        if let Err(err) = std::fs::write(&full, bytes) {
            remove_files(&paths);
            return Err(err.into());
        }
        paths.push(full);
    }
    Ok(paths)
}

/// Deletes files written for a reply that never reached the agent.
pub(crate) fn remove_files(paths: &[String]) {
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}

/// The text typed into the agent's terminal: the reply, then the files to read.
pub(crate) fn message_for_agent(text: &str, paths: &[String]) -> String {
    let text = text.trim();
    if paths.is_empty() {
        return text.to_string();
    }
    let mut lines = Vec::new();
    if !text.is_empty() {
        lines.push(text.to_string());
        lines.push(String::new());
    }
    lines.push("The user attached these images. Read each file and use it with this message.".to_string());
    for path in paths {
        lines.push(format!("- {path}"));
    }
    lines.join("\n")
}

/// The reply shown on the task, without the file paths.
pub(crate) fn message_for_user(text: &str, count: usize) -> String {
    let text = text.trim();
    let note = match count {
        0 => String::new(),
        1 => "Attached 1 image.".to_string(),
        n => format!("Attached {n} images."),
    };
    match (text.is_empty(), note.is_empty()) {
        (true, _) => note,
        (false, true) => text.to_string(),
        (false, false) => format!("{text}\n\n{note}"),
    }
}

fn decode_images(images: &[IncomingImage]) -> Result<Vec<(String, Vec<u8>)>, ImageError> {
    if images.len() > MAX_IMAGES {
        return Err(ImageError(format!("Paste up to {MAX_IMAGES} images.")));
    }
    let mut out = Vec::with_capacity(images.len());
    for image in images {
        out.push(decode_one(image)?);
    }
    Ok(out)
}

fn decode_one(image: &IncomingImage) -> Result<(String, Vec<u8>), ImageError> {
    let (declared, payload) = split_data_url(&image.media_type, &image.data);
    let ext = image_ext(&declared).ok_or_else(|| ImageError("Paste a PNG, JPEG, GIF, or WebP image.".to_string()))?;
    let raw = payload.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    if raw.len() > MAX_BYTES.div_ceil(3) * 4 + 4 {
        return Err(ImageError("Each image must be 4 MB or smaller.".to_string()));
    }
    let bytes = decode_base64(&raw).map_err(|_| ImageError("That image could not be read.".to_string()))?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err(ImageError(if bytes.is_empty() {
            "That image could not be read.".to_string()
        } else {
            "Each image must be 4 MB or smaller.".to_string()
        }));
    }
    let found = sniff_ext(&bytes).ok_or_else(|| ImageError("Paste a PNG, JPEG, GIF, or WebP image.".to_string()))?;
    if found != ext {
        return Err(ImageError("Paste a PNG, JPEG, GIF, or WebP image.".to_string()));
    }
    Ok((ext.to_string(), bytes))
}

/// A `data:` URL yields its type and the base64 after the comma. Plain base64 keeps the declared type.
fn split_data_url(media_type: &str, data: &str) -> (String, String) {
    let data = data.trim();
    let rest = data.strip_prefix("data:").unwrap_or("");
    if !rest.is_empty() {
        if let Some((meta, payload)) = rest.split_once(',') {
            let kind = meta.split(';').next().unwrap_or("").trim().to_string();
            if !kind.is_empty() {
                return (kind, payload.to_string());
            }
        }
    }
    (media_type.trim().to_ascii_lowercase(), data.to_string())
}

fn image_ext(media_type: &str) -> Option<&'static str> {
    match media_type.trim().to_ascii_lowercase().as_str() {
        "image/png" => Some("png"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

fn sniff_ext(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

fn inside(root: &str, path: &str) -> bool {
    path == root || path.starts_with(&format!("{root}/"))
}

fn decode_base64(input: &str) -> Result<Vec<u8>, ()> {
    fn value(byte: u8) -> Result<u8, ()> {
        match byte {
            b'A'..=b'Z' => Ok(byte - b'A'),
            b'a'..=b'z' => Ok(byte - b'a' + 26),
            b'0'..=b'9' => Ok(byte - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(()),
        }
    }
    let bytes = input.as_bytes();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(());
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = index + 1 == bytes.len() / 4;
        let pad = match (chunk[2], chunk[3]) {
            (b'=', b'=') if last => 2,
            (_, b'=') if last && chunk[2] != b'=' => 1,
            (b'=', _) => return Err(()),
            _ if chunk.contains(&b'=') => return Err(()),
            _ => 0,
        };
        let a = value(chunk[0])?;
        let b = value(chunk[1])?;
        let c = if pad == 2 { 0 } else { value(chunk[2])? };
        let d = if pad > 0 { 0 } else { value(chunk[3])? };
        out.push((a << 2) | (b >> 4));
        if pad < 2 {
            out.push((b << 4) | (c >> 2));
        }
        if pad < 1 {
            out.push((c << 6) | d);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &str =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

    #[test]
    fn a_png_is_saved_and_named_in_the_reply() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join(".git")).unwrap();
        let folder = tmp.path().to_string_lossy().into_owned();
        let paths = store_images(
            &folder,
            "task1",
            &[IncomingImage {
                media_type: "image/png".into(),
                data: PNG.into(),
            }],
        )
        .unwrap();
        assert_eq!(paths.len(), 1);
        let bytes = std::fs::read(&paths[0]).unwrap();
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']), "bytes = {bytes:?}");
        assert!(paths[0].contains("/.kiki/attachments/task1/"), "path = {}", paths[0]);
        let ignore = std::fs::read_to_string(tmp.path().join(".gitignore")).unwrap();
        assert!(ignore.contains(".kiki/"), "gitignore:\n{ignore}");
        let agent = message_for_agent("look here", &paths);
        assert!(
            agent.starts_with("look here\n\nThe user attached these images."),
            "{agent}"
        );
        assert!(agent.contains(&paths[0]), "{agent}");
        assert_eq!(message_for_user("look here", 1), "look here\n\nAttached 1 image.");
        assert_eq!(message_for_user("", 2), "Attached 2 images.");
        assert_eq!(message_for_user("only words", 0), "only words");
    }

    #[test]
    fn a_file_that_is_not_an_image_is_refused() {
        let err = decode_images(&[IncomingImage {
            media_type: "image/png".into(),
            data: "aGVsbG8=".into(),
        }])
        .unwrap_err();
        assert_eq!(err.0, "Paste a PNG, JPEG, GIF, or WebP image.");
        let err = decode_images(&[IncomingImage {
            media_type: "image/svg+xml".into(),
            data: PNG.into(),
        }])
        .unwrap_err();
        assert_eq!(err.0, "Paste a PNG, JPEG, GIF, or WebP image.");
    }
}
