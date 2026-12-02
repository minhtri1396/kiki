//! Telling the guardrail which worktree an agent runs in.
//!
//! Pattern: Facade. A [`GuardBinder`] owns just the shared pieces a binding needs (the store, the root, the guard
//! state), so the Orca callback that fires while an agent starts can hold it without borrowing the server.
//!
//! A binding is kept in the store, with the task it belongs to. It outlives a restart, and many tasks can run at
//! once without one pushing another out. It goes away with its task, or when the agent is approved. Launches
//! that belong to no task keep only the newest bindings.

use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use kiki_console as console;
use kiki_guard as kg;
use kiki_store as store;
use kiki_store::Store;
use kiki_util::path;

use super::policy::repo_folders;
use crate::{GuardState, Server};

/// A cheap, thread-safe handle that binds agents to their worktree folders and publishes the result.
#[derive(Clone)]
pub(crate) struct GuardBinder {
    store: Arc<Store>,
    root: String,
    state: Arc<Mutex<GuardState>>,
}

impl GuardBinder {
    /// Records that `agent_id` runs in `worktree` for task `task_id` (empty outside a task) and publishes the
    /// folders to the hooks. Nothing is recorded for a missing agent or a worktree that is not an absolute
    /// path. A binding that cannot be stored is an error, so an agent never starts without its guardrail.
    pub(crate) fn bind(
        &self,
        task_id: &str,
        agent_id: &str,
        worktree: &str,
        readonly: bool,
        services: &[String],
    ) -> Result<()> {
        let (agent_id, worktree) = (agent_id.trim(), worktree.trim());
        if agent_id.is_empty() || worktree.is_empty() || !Path::new(worktree).is_absolute() {
            return Ok(());
        }
        self.store.save_guard_binding(&store::GuardBinding {
            task_id: task_id.trim().to_string(),
            agent_id: agent_id.to_string(),
            worktree: path::clean(worktree),
            read_only: readonly,
            services: services.to_vec(),
        })?;
        self.republish();
        Ok(())
    }

    /// Forgets the worktrees of a task, or of one agent of it, and publishes the folders that are left.
    pub(crate) fn unbind(&self, task_id: &str, agent_id: Option<&str>) -> Result<()> {
        match agent_id {
            Some(agent_id) => self.store.delete_agent_guard_bindings(task_id, agent_id)?,
            None => self.store.delete_task_guard_bindings(task_id)?,
        }
        self.republish();
        Ok(())
    }

    /// Publishes again once the app has an address. The hooks keep working with the last published folders
    /// when this fails, so a failure here is not an error for the caller.
    fn republish(&self) {
        let (home, url) = {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            (state.home.clone(), state.url.clone())
        };
        if home.is_empty() || url.is_empty() {
            return;
        }
        let _ = self.publish(&home, &url);
    }

    /// Writes the app address and every repository and worktree folder where the hooks read them.
    pub(crate) fn publish(&self, home: &str, url: &str) -> Result<()> {
        let snap = console::apply_root(&self.root, self.store.load()?)?;
        let mut paths = repo_folders(&snap);
        paths.extend(
            self.store
                .guard_bindings()?
                .iter()
                .filter(|b| Path::new(&b.worktree).is_absolute())
                .map(|b| path::clean(&b.worktree)),
        );
        kg::publish(
            home,
            kg::Endpoint {
                url: url.to_string(),
                workspace: snap.workspace_id.clone(),
                paths,
            },
        )
    }
}

impl Server {
    /// The handle a launch uses to bind agents to worktrees.
    pub(crate) fn guard_binder(&self) -> GuardBinder {
        GuardBinder {
            store: self.store.clone(),
            root: self.root.clone(),
            state: self.guard.clone(),
        }
    }
}
