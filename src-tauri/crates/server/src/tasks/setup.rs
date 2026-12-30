//! Stopping a task that is still being started on Orca.
//!
//! Naming the branch and launching each agent register a cancellable context. Stop cancels that
//! step, waits until it has left, removes the terminals and worktrees, then puts the task back in TODO.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use anyhow::{anyhow, Result};

use kiki_store as store;
use kiki_util::Ctx;

use super::cleanup::{orca_is_offline, uses_orca};
use super::error::{task_error, user_error};
use crate::api_error::{ApiError, ApiResult};
use crate::Server;

/// How often Stop looks to see whether the step it cancelled has finished.
const POLL: Duration = Duration::from_millis(20);

/// Holds the cancel handle of one setup step until that step returns.
pub(crate) struct SetupLease {
    slot: Arc<Mutex<HashMap<String, (u64, Ctx)>>>,
    task_id: String,
    id: u64,
    ctx: Ctx,
}

impl SetupLease {
    /// The context the step should run with. Cancelling it stops the Orca commands of this step.
    pub(crate) fn ctx(&self) -> &Ctx {
        &self.ctx
    }
}

impl Drop for SetupLease {
    fn drop(&mut self) {
        if self.id == 0 || self.task_id.is_empty() {
            return;
        }
        let mut guard = self.slot.lock().unwrap_or_else(|err| err.into_inner());
        if guard.get(&self.task_id).is_some_and(|(id, _)| *id == self.id) {
            guard.remove(&self.task_id);
        }
    }
}

impl Server {
    /// A cancellable context for the setup step of `task_id`. An empty id is not registered.
    /// A step already registered for the same task is cancelled.
    pub(crate) fn arm_task_setup(&self, task_id: &str, parent: &Ctx) -> SetupLease {
        let ctx = parent.with_cancel();
        let task_id = task_id.trim().to_string();
        if self.setup_stop_requested(&task_id) {
            ctx.cancel();
        }
        if task_id.is_empty() {
            return SetupLease {
                slot: Arc::clone(&self.task_setup),
                task_id,
                id: 0,
                ctx,
            };
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        {
            let mut guard = self.task_setup.lock().unwrap_or_else(|err| err.into_inner());
            if let Some((_, old)) = guard.insert(task_id.clone(), (id, ctx.clone())) {
                old.cancel();
            }
        }
        SetupLease {
            slot: Arc::clone(&self.task_setup),
            task_id,
            id,
            ctx,
        }
    }

    /// Cancels the setup step, removes its Orca terminals and worktrees, and puts the task back in TODO.
    pub(crate) fn stop_task_setup(&self, ctx: &Ctx, id: &str) -> ApiResult<store::Task> {
        let task = self.store.task(id).map_err(|err| task_error(&err))?;
        if task.column.is_done() {
            return Err(user_error("This task is already done."));
        }
        self.mark_setup_stop(id);
        let stopped = self.finish_setup_stop(ctx, id, task);
        self.clear_setup_stop(id);
        stopped
    }

    /// Cancels the current step, waits for it to leave, then removes Orca state and returns the task to TODO.
    fn finish_setup_stop(&self, ctx: &Ctx, id: &str, task: store::Task) -> ApiResult<store::Task> {
        self.cancel_task_setup(id);
        self.wait_task_setup_idle(ctx, id)
            .map_err(|err| ApiError::from_anyhow(502, &err))?;
        let worktrees = self.store.task_worktrees(id).map_err(|err| task_error(&err))?;
        if uses_orca(&task) || !worktrees.is_empty() {
            if let Err(err) = self.remove_task_from_orca(ctx, &task) {
                if task.started || !worktrees.is_empty() || !orca_is_offline(&err) {
                    return Err(ApiError::from_anyhow(502, &err));
                }
            }
        }
        let task = self.store.abandon_task_setup(id).map_err(|err| task_error(&err))?;
        let _ = self.guard_binder().unbind(id, None);
        // A launch that arrived during cleanup registered a cancelled step. Wait until that step has left
        // before Stop reports that the task is back in TODO.
        self.cancel_task_setup(id);
        self.wait_task_setup_idle(ctx, id)
            .map_err(|err| ApiError::from_anyhow(502, &err))?;
        Ok(task)
    }

    fn mark_setup_stop(&self, task_id: &str) {
        self.task_setup_stop
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .insert(task_id.trim().to_string());
    }

    fn clear_setup_stop(&self, task_id: &str) {
        self.task_setup_stop
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(task_id.trim());
    }

    fn setup_stop_requested(&self, task_id: &str) -> bool {
        !task_id.is_empty()
            && self
                .task_setup_stop
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .contains(task_id)
    }

    fn cancel_task_setup(&self, task_id: &str) {
        let guard = self.task_setup.lock().unwrap_or_else(|err| err.into_inner());
        if let Some((_, ctx)) = guard.get(task_id.trim()) {
            ctx.cancel();
        }
    }

    fn task_setup_running(&self, task_id: &str) -> bool {
        self.task_setup
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .contains_key(task_id.trim())
    }

    /// Waits until the cancelled step has dropped its lease, or `ctx` runs out of time.
    fn wait_task_setup_idle(&self, ctx: &Ctx, task_id: &str) -> Result<()> {
        while self.task_setup_running(task_id) {
            if ctx.done() {
                return Err(anyhow!("The setup did not stop in time."));
            }
            thread::sleep(POLL);
        }
        Ok(())
    }
}
