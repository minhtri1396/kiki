//! The folders KIKI started agents in, kept in SQLite so a restart does not forget them.
//! `Store` methods (facade) over [`BindingRepo`].

use anyhow::Result;
use rusqlite::{params, Connection};

use crate::db::text;
use crate::store::Store;

/// Bindings of launches that belong to no task are not removed with a task, so only the newest are kept.
const MAX_TASKLESS: i64 = 40;

/// GuardBinding records that an agent runs in a worktree. `task_id` is the task the agent works for; it is
/// empty for an agent started outside a task. `read_only` means the worktree belongs to a repository the agent
/// must not change. `services` are the Nx projects selected for that repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuardBinding {
    pub task_id: String,
    pub agent_id: String,
    pub worktree: String,
    pub read_only: bool,
    pub services: Vec<String>,
}

/// Pattern: Repository. The only place that runs SQL against `guard_bindings`.
pub(crate) struct BindingRepo<'a> {
    db: &'a Connection,
}

impl<'a> BindingRepo<'a> {
    pub(crate) fn new(db: &'a Connection) -> BindingRepo<'a> {
        BindingRepo { db }
    }

    pub(crate) fn init(db: &Connection) -> Result<()> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS guard_bindings (
		task_id TEXT NOT NULL,
		agent_id TEXT NOT NULL,
		worktree TEXT NOT NULL,
		read_only INTEGER NOT NULL,
		services TEXT NOT NULL,
		PRIMARY KEY (task_id, agent_id, worktree)
	)",
        )?;
        Ok(())
    }

    /// Stores a binding. Binding the same agent, task and worktree again makes it the newest.
    fn save(&self, item: &GuardBinding) -> Result<()> {
        let services = serde_json::to_string(&item.services)?;
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO guard_bindings (task_id, agent_id, worktree, read_only, services)
		VALUES (?, ?, ?, ?, ?)",
            params![item.task_id, item.agent_id, item.worktree, item.read_only, services],
        )?;
        if item.task_id.is_empty() {
            tx.execute(
                "DELETE FROM guard_bindings WHERE task_id = '' AND rowid NOT IN
		(SELECT rowid FROM guard_bindings WHERE task_id = '' ORDER BY rowid DESC LIMIT ?)",
                params![MAX_TASKLESS],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Every binding, oldest first.
    fn all(&self) -> Result<Vec<GuardBinding>> {
        let mut stmt = self
            .db
            .prepare("SELECT task_id, agent_id, worktree, read_only, services FROM guard_bindings ORDER BY rowid")?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let services: String = text(row, 4)?;
            out.push(GuardBinding {
                task_id: text(row, 0)?,
                agent_id: text(row, 1)?,
                worktree: text(row, 2)?,
                read_only: row.get(3)?,
                // A damaged list adds no service limit, which is what an empty list means.
                services: serde_json::from_str(&services).unwrap_or_default(),
            });
        }
        Ok(out)
    }

    pub(crate) fn delete_task(&self, task_id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM guard_bindings WHERE task_id = ?", params![task_id])?;
        Ok(())
    }

    fn delete_agent(&self, task_id: &str, agent_id: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM guard_bindings WHERE task_id = ? AND agent_id = ?",
            params![task_id, agent_id],
        )?;
        Ok(())
    }
}

impl Store {
    /// SaveGuardBinding records the worktree an agent runs in.
    pub fn save_guard_binding(&self, item: &GuardBinding) -> Result<()> {
        self.with_db(|db| BindingRepo::new(db).save(item))
    }

    /// GuardBindings returns every recorded binding, oldest first.
    pub fn guard_bindings(&self) -> Result<Vec<GuardBinding>> {
        self.with_db(|db| BindingRepo::new(db).all())
    }

    /// DeleteTaskGuardBindings forgets the worktrees of one task.
    pub fn delete_task_guard_bindings(&self, task_id: &str) -> Result<()> {
        self.with_db(|db| BindingRepo::new(db).delete_task(task_id.trim()))
    }

    /// DeleteAgentGuardBindings forgets the worktrees one agent used for one task.
    pub fn delete_agent_guard_bindings(&self, task_id: &str, agent_id: &str) -> Result<()> {
        self.with_db(|db| BindingRepo::new(db).delete_agent(task_id.trim(), agent_id.trim()))
    }
}
