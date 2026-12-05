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

pub fn install(dir: &str) -> Result<()> {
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
            Ok(_) => continue,
            Err(err) if not_exist(&err) => {
                let tmp = format!("{path}.tmp");
                fs::write(&tmp, text)?;
                fs::rename(&tmp, &path)?;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::install;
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
}
