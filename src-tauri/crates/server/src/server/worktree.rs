//! Which repository folder an agent works in.

use anyhow::{anyhow, Result};

use kiki_agentdef as agentdef;
use kiki_console as console;

/// The repo kind and folder an agent works in. Without a choice that is its only repo, or else the first one it
/// may change: the others are there to be read. `allow_unset` lets a preview run on a repo without a folder.
pub(crate) fn worktree_of(
    agent: &agentdef::Agent,
    snap: &console::Snapshot,
    kind: &str,
    allow_unset: bool,
) -> Result<(String, String)> {
    let kind = match (kind.is_empty(), agent.repos.as_slice()) {
        (false, _) => kind.to_string(),
        (true, [only]) => only.kind.clone(),
        (true, repos) => match repos.iter().find(|repo| !repo.readonly) {
            Some(own) => own.kind.clone(),
            None => return Err(anyhow!("choose the repo folder for this agent")),
        },
    };
    if !agent.repos.iter().any(|item| item.kind == kind) {
        return Err(anyhow!("that repo is not used by this agent"));
    }
    let folder = snap.repo(&kind).folder.trim().to_string();
    if folder.is_empty() {
        if allow_unset {
            return Ok((kind, String::new()));
        }
        return Err(anyhow!("{kind} folder is not set"));
    }
    Ok((kind, folder))
}

/// Whether the agent may only read the repository of `kind`.
pub(crate) fn repo_readonly(repos: &[agentdef::Repo], kind: &str) -> bool {
    let kind = kind.trim();
    repos
        .iter()
        .find(|repo| repo.kind == kind)
        .map(|repo| repo.readonly)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(repos: &[(&str, bool)]) -> agentdef::Agent {
        agentdef::Agent {
            repos: repos
                .iter()
                .map(|(kind, readonly)| agentdef::Repo {
                    kind: kind.to_string(),
                    readonly: *readonly,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn snap() -> console::Snapshot {
        console::Snapshot {
            repos: ["backend", "document"]
                .iter()
                .map(|kind| console::Repo {
                    kind: kind.to_string(),
                    folder: format!("/work/{kind}"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn an_agent_starts_in_the_repository_it_may_change() {
        // The repositories it only reads are listed first, as in the Document Writer.
        let writer = agent(&[("backend", true), ("document", false)]);
        let (kind, folder) = worktree_of(&writer, &snap(), "", false).unwrap();
        assert_eq!((kind.as_str(), folder.as_str()), ("document", "/work/document"));
        // An explicit choice is still honoured.
        let (kind, _) = worktree_of(&writer, &snap(), "backend", false).unwrap();
        assert_eq!(kind, "backend");
        // With nothing to change there is no default.
        let reader = agent(&[("backend", true), ("document", true)]);
        assert!(worktree_of(&reader, &snap(), "", false).is_err());
    }
}
