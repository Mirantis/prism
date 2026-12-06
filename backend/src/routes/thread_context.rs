//! `GET /agents/threads/{threadId}/context`: what fills the thread's context, for
//! the `/context` command. Answers `ContextBreakdown`.

use axum::Router;
use axum::extract::Path;
use axum::response::Response;
use axum::routing::get;

use super::threads::{agent_id, answer, owned_thread};
use crate::config::CONFIG;
use crate::services::context_breakdown_service::context_breakdown;
use crate::support::http::json;

pub fn router() -> Router {
    Router::new().route("/agents/threads/{threadId}/context", get(thread_context))
}

/// GET /agents/threads/{threadId}/context
async fn thread_context(Path(requested): Path<String>) -> Response {
    let result = async {
        let thread = match owned_thread(&requested).await? {
            Ok(thread) => thread,
            Err(response) => return Ok(response),
        };
        let agent_id = match agent_id() {
            Ok(agent_id) => agent_id,
            Err(response) => return Ok(response),
        };
        let breakdown = context_breakdown(&CONFIG.owner_user_id(), &agent_id, &thread).await?;
        Ok(json(200, breakdown))
    }
    .await;
    answer(result, "GET /agents/threads/:threadId/context failed")
}
