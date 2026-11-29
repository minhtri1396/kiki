//! Pattern: Controller. The template routes: list the built-in templates, and apply the one the user chose.

use crate::api_error::{ApiResult, OrStatus};
use crate::controller::Controller;
use crate::http::{write_json, Request, Response, Router};
use crate::Server;

pub(crate) struct TemplateController;

impl Controller for TemplateController {
    fn register(router: &mut Router<Server>) {
        router.api("GET /api/templates", |server, _| {
            Ok(write_json(200, &server.template_list().or_status(500)?))
        });
        router.api("POST /api/templates/{id}", TemplateController::apply);
    }
}

impl TemplateController {
    fn apply(server: &Server, req: &Request) -> ApiResult<Response> {
        server.apply_template(req.path_value("id"), req)
    }
}
