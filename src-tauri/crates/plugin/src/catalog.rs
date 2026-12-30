//! The plugins Settings can turn on. Each one is either a GitHub repository or a plugin KIKI ships.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, Result};

/// Where a plugin's files come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A GitHub repository that is itself a plugin.
    Github,
    /// Files shipped inside this app.
    Kiki,
}

/// One plugin the Settings page can offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spec {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub detail: &'static str,
    pub page: &'static str,
    pub origin: Origin,
    /// The marketplace name in `marketplace.json`. Claude and Codex install `id@marketplace`.
    pub marketplace: &'static str,
    /// GitHub owner. Empty when [`Origin::Kiki`].
    pub owner: &'static str,
    /// GitHub repository. Empty when [`Origin::Kiki`].
    pub repo: &'static str,
    /// Directory name Gemini lists and uninstalls.
    pub skill: &'static str,
    /// Path inside the repository that Gemini installs.
    pub skill_path: &'static str,
}

impl Spec {
    /// `owner/repo` for a GitHub plugin.
    pub fn shorthand(self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }

    /// `id@marketplace`, the id Claude and Codex use after the marketplace is added.
    pub fn qualified(self) -> String {
        format!("{}@{}", self.id, self.marketplace)
    }

    /// `https://github.com/owner/repo.git`.
    pub fn git_url(self) -> String {
        format!("https://github.com/{}/{}.git", self.owner, self.repo)
    }
}

/// Design plugins, then coding guidelines, then the plugin KIKI ships. Settings lists them in this order, grouped by category.
pub fn catalog() -> Vec<Spec> {
    vec![
        Spec {
            id: "diagram-design",
            name: "Diagram Design",
            category: "Design",
            detail: "Editorial diagrams as self-contained HTML and SVG: architecture, flowcharts, sequence, and charts. Redraws draw.io, Mermaid, Excalidraw, and PlantUML.",
            page: "https://github.com/cathrynlavery/diagram-design",
            origin: Origin::Github,
            marketplace: "diagram-design",
            owner: "cathrynlavery",
            repo: "diagram-design",
            skill: "diagram-design",
            skill_path: "skills/diagram-design",
        },
        Spec {
            id: "ui-ux-pro-max",
            name: "UI/UX Pro Max",
            category: "Design",
            detail: "Design intelligence for UI work: styles, color palettes, font pairings, UX guidelines, and chart types. The search scripts need Python 3.",
            page: "https://github.com/nextlevelbuilder/ui-ux-pro-max-skill",
            origin: Origin::Github,
            marketplace: "ui-ux-pro-max-skill",
            owner: "nextlevelbuilder",
            repo: "ui-ux-pro-max-skill",
            skill: "ui-ux-pro-max",
            skill_path: ".claude/skills/ui-ux-pro-max",
        },
        Spec {
            id: "andrej-karpathy-skills",
            name: "Karpathy guidelines",
            category: "Coding",
            detail: "Guidelines from Andrej Karpathy: think before coding, keep the change simple, edit only what the task needs, and work toward checks that can be verified.",
            page: "https://github.com/multica-ai/andrej-karpathy-skills",
            origin: Origin::Github,
            marketplace: "karpathy-skills",
            owner: "multica-ai",
            repo: "andrej-karpathy-skills",
            skill: "karpathy-guidelines",
            skill_path: "skills/karpathy-guidelines",
        },
        Spec {
            id: "kiki-task",
            name: "KIKI task",
            category: "KIKI",
            detail: "Asks the user with a questions block and reports finished work with a result block, so this app can show the questions and Approve.",
            page: "",
            origin: Origin::Kiki,
            marketplace: "kiki-task",
            owner: "",
            repo: "",
            skill: "kiki-task",
            skill_path: "skills/kiki-task",
        },
    ]
}

/// The catalog entry for `id`, or `None` when Settings does not offer it.
pub fn find(id: &str) -> Option<Spec> {
    let id = id.trim();
    catalog().into_iter().find(|plugin| plugin.id == id)
}

/// Which catalog plugins are turned on for this computer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    enabled: BTreeSet<String>,
}

impl Selection {
    /// A selection with nothing turned on.
    pub fn none() -> Selection {
        Selection::default()
    }

    /// The choice used when this computer has never saved plugins.yaml. KIKI task is on.
    pub fn defaults() -> Selection {
        Selection::from_ids(["kiki-task"])
    }

    /// Reports that no plugin is turned on.
    pub fn is_empty(&self) -> bool {
        self.enabled.is_empty()
    }

    /// Reports that this catalog id is turned on.
    pub fn on(&self, id: &str) -> bool {
        self.enabled.contains(id.trim())
    }

    /// The turned-on ids, in catalog order.
    pub fn enabled_ids(&self) -> Vec<&'static str> {
        catalog()
            .into_iter()
            .filter(|plugin| self.enabled.contains(plugin.id))
            .map(|plugin| plugin.id)
            .collect()
    }

    /// The Settings form: a map of catalog id to on or off. An id Settings does not offer is an error.
    /// An id the map leaves out is off.
    pub fn from_flags(flags: &BTreeMap<String, bool>) -> Result<Selection> {
        let mut enabled = BTreeSet::new();
        for (id, on) in flags {
            let id = id.trim();
            if find(id).is_none() {
                return Err(anyhow!("unknown plugin {id:?}"));
            }
            if *on {
                enabled.insert(id.to_string());
            }
        }
        Ok(Selection { enabled })
    }

    /// The ids stored in plugins.yaml. An id that is no longer in the catalog is dropped.
    pub fn from_ids<I, S>(ids: I) -> Selection
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let enabled = ids
            .into_iter()
            .map(|id| id.as_ref().trim().to_string())
            .filter(|id| find(id).is_some())
            .collect();
        Selection { enabled }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_lists_the_github_plugins_then_the_builtin() {
        let list = catalog();
        assert!(
            list.len() == 4
                && list[0].id == "diagram-design"
                && list[0].category == "Design"
                && list[0].origin == Origin::Github
                && list[0].shorthand() == "cathrynlavery/diagram-design"
                && list[0].qualified() == "diagram-design@diagram-design"
                && list[0].skill_path == "skills/diagram-design"
                && list[1].id == "ui-ux-pro-max"
                && list[1].category == "Design"
                && list[1].shorthand() == "nextlevelbuilder/ui-ux-pro-max-skill"
                && list[1].qualified() == "ui-ux-pro-max@ui-ux-pro-max-skill"
                && list[1].skill == "ui-ux-pro-max"
                && list[1].skill_path == ".claude/skills/ui-ux-pro-max"
                && list[2].id == "andrej-karpathy-skills"
                && list[2].category == "Coding"
                && list[2].shorthand() == "multica-ai/andrej-karpathy-skills"
                && list[2].qualified() == "andrej-karpathy-skills@karpathy-skills"
                && list[2].skill == "karpathy-guidelines"
                && list[2].skill_path == "skills/karpathy-guidelines"
                && list[3].id == "kiki-task"
                && list[3].category == "KIKI"
                && list[3].origin == Origin::Kiki
                && list[3].page.is_empty()
                && list[3].skill_path == "skills/kiki-task",
            "catalog = {list:?}"
        );
        assert!(find("diagram-design").is_some() && find("ui-ux-pro-max").is_some() && find("other").is_none());
    }

    #[test]
    fn flags_keep_catalog_ids_and_reject_the_rest() {
        let mut flags = BTreeMap::new();
        flags.insert("diagram-design".into(), true);
        flags.insert(" kiki-task ".into(), false);
        let on = Selection::from_flags(&flags).unwrap();
        assert_eq!(on.enabled_ids(), ["diagram-design"]);
        assert!(on.on("diagram-design") && !on.on("kiki-task") && !on.is_empty());
        flags.insert("nope".into(), true);
        assert_eq!(
            Selection::from_flags(&flags).unwrap_err().to_string(),
            "unknown plugin \"nope\""
        );
        let dropped = Selection::from_ids(["kiki-task", "gone", ""]);
        assert_eq!(dropped.enabled_ids(), ["kiki-task"]);
        assert!(Selection::none().is_empty());
        assert_eq!(Selection::defaults().enabled_ids(), ["kiki-task"]);
    }
}
