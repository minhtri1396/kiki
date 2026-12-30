//! Pattern: Controller. The task routes: parse the request, call the service methods, shape the reply.

use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use super::branch::TaskBranch;
use super::error::{null_default, task_error, task_id};
use super::inputs::fill_error;
use crate::api_error::ApiResult;
use crate::controller::Controller;
use crate::http::{read_json, write_json, Request, Response, Router};
use crate::Server;

/// How long the Orca cleanup of a deleted task may take.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2 * 60);

pub(crate) struct TaskController;

impl Controller for TaskController {
    fn register(router: &mut Router<Server>) {
        router.api("POST /api/tasks", TaskController::create);
        router.api("POST /api/tasks/inputs", TaskController::fill_inputs);
        router.api("PUT /api/tasks/{id}", TaskController::update);
        router.api("DELETE /api/tasks/{id}", TaskController::delete);
        router.api("POST /api/tasks/{id}/branch", TaskController::branch);
        router.api("POST /api/tasks/{id}/setup/stop", TaskController::stop_setup);
    }
}

impl TaskController {
    fn create(server: &Server, req: &Request) -> ApiResult<Response> {
        let input = server.read_task(req, "")?;
        let task = server.store.create_task(input).map_err(|err| task_error(&err))?;
        Ok(write_json(201, &json!({ "task": task })))
    }

    fn fill_inputs(server: &Server, req: &Request) -> ApiResult<Response> {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Body {
            #[serde(deserialize_with = "null_default")]
            name: String,
            #[serde(deserialize_with = "null_default")]
            description: String,
            #[serde(deserialize_with = "null_default")]
            agents: Vec<String>,
        }
        let body: Body = read_json(req)?;
        let ctx = req.ctx.with_timeout(Duration::from_secs(120));
        let agents = server
            .fill_task_inputs(&ctx, &body.name, &body.description, &body.agents)
            .map_err(|err| fill_error(&err))?;
        Ok(write_json(200, &json!({ "agents": agents })))
    }

    fn update(server: &Server, req: &Request) -> ApiResult<Response> {
        let id = task_id(req)?;
        let input = server.read_task(req, &id)?;
        let task = server.store.update_task(&id, input).map_err(|err| task_error(&err))?;
        Ok(write_json(200, &json!({ "task": task })))
    }

    fn delete(server: &Server, req: &Request) -> ApiResult<Response> {
        let id = task_id(req)?;
        server.delete_task(&req.ctx.with_timeout(CLEANUP_TIMEOUT), &id)?;
        Ok(write_json(200, &json!({ "ok": true })))
    }

    fn branch(server: &Server, req: &Request) -> ApiResult<Response> {
        let id = task_id(req)?;
        let TaskBranch { task_id, slug, ticket } = server.task_branch(&req.ctx, &id)?;
        Ok(write_json(
            200,
            &json!({ "taskId": task_id, "slug": slug, "ticket": ticket }),
        ))
    }

    fn stop_setup(server: &Server, req: &Request) -> ApiResult<Response> {
        let id = task_id(req)?;
        let task = server.stop_task_setup(&req.ctx.with_timeout(CLEANUP_TIMEOUT), &id)?;
        Ok(write_json(200, &json!({ "task": task })))
    }
}
