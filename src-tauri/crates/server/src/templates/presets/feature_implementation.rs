//! Feature Implementation agent files baked from the reference KIKI setup.

use std::fs;

use super::agent_path;
use anyhow::Result;

const FILES: &[(&str, &str)] = &[
    (
        "requirement/requirement_document.md",
        include_str!("feature_implementation/agents/requirement/requirement_document.md"),
    ),
    (
        "requirement/requirement_designer.md",
        include_str!("feature_implementation/agents/requirement/requirement_designer.md"),
    ),
    (
        "requirement/requirement_planner.md",
        include_str!("feature_implementation/agents/requirement/requirement_planner.md"),
    ),
    (
        "backend/backend_runner.md",
        include_str!("feature_implementation/agents/backend/backend_runner.md"),
    ),
    (
        "backend/backend_reviewer.md",
        include_str!("feature_implementation/agents/backend/backend_reviewer.md"),
    ),
    (
        "website/website_runner.md",
        include_str!("feature_implementation/agents/website/website_runner.md"),
    ),
    (
        "website/website_reviewer.md",
        include_str!("feature_implementation/agents/website/website_reviewer.md"),
    ),
    (
        "mobile/mobile_runner.md",
        include_str!("feature_implementation/agents/mobile/mobile_runner.md"),
    ),
    (
        "mobile/mobile_reviewer.md",
        include_str!("feature_implementation/agents/mobile/mobile_reviewer.md"),
    ),
];

pub(super) fn sources() -> &'static [(&'static str, &'static str)] {
    FILES
}

fn not_exist(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::NotFound
}

/// Writes preset files that are not already on disk.
pub fn install(dir: &str) -> Result<()> {
    write_files(dir, false)
}

/// Writes every preset file, replacing a file that is already on disk.
pub fn overwrite(dir: &str) -> Result<()> {
    write_files(dir, true)
}

/// Writes each preset file. An existing file stays unless `replace` is set.
fn write_files(dir: &str, replace: bool) -> Result<()> {
    fs::create_dir_all(dir)?;
    for (rel, text) in FILES {
        let (category, file) = rel
            .split_once('/')
            .ok_or_else(|| anyhow::anyhow!("preset agent path {rel} is invalid"))?;
        let path = agent_path(dir, category, file);
        if let Some(parent) = std::path::Path::new(&path).parent() {
            fs::create_dir_all(parent)?;
        }
        match fs::metadata(&path) {
            Ok(_) if !replace => continue,
            Ok(_) => {}
            Err(err) if not_exist(&err) => {}
            Err(err) => return Err(err.into()),
        }
        let tmp = format!("{path}.tmp");
        fs::write(&tmp, text)?;
        fs::rename(&tmp, &path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{install, overwrite};
    use std::fs;

    #[test]
    fn preset_writes_nine_agent_files() {
        let dir = tempfile::tempdir().unwrap();
        let agents = dir.path().join("agents");
        install(agents.to_str().unwrap()).unwrap();
        fn count_md(dir: &std::path::Path) -> usize {
            let mut count = 0;
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        count += count_md(&path);
                    } else if path.extension().is_some_and(|ext| ext == "md") {
                        count += 1;
                    }
                }
            }
            count
        }
        let count = count_md(&agents);
        assert_eq!(count, 9, "expected nine preset agent files");
    }

    #[test]
    fn overwrite_replaces_an_agent_file_install_left_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let agents = dir.path().join("agents");
        let path = agents.to_str().unwrap();
        install(path).unwrap();
        let file = agents.join("backend").join("backend_runner.md");
        fs::write(&file, "local edit\n").unwrap();
        install(path).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "local edit\n");
        overwrite(path).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("id: backend_runner"), "{text}");
        assert!(!text.contains("local edit"), "{text}");
    }
}
