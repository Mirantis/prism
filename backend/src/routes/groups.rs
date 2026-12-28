//! Groups Route
//!
//! GET /agents/groups — `{ "groups": [{ id, name, threadId, members: [{ id, name }] }] }`,
//! the group chats the agent is in, oldest first. `threadId` is the group's conversation,
//! which `GET /messages` reads.

use axum::Router;
use axum::response::Response;
use axum::routing::get;
use serde::Serialize;

use crate::routes::threads::{agent_id, answer};
use crate::services::groups::group_service::{GROUP_SERVICE, GroupSummary};
use crate::support::http::json;

pub fn router() -> Router {
    Router::new().route("/agents/groups", get(list_groups))
}

/// The body of `GET /agents/groups`.
#[derive(Debug, Clone, Serialize)]
pub struct GroupsBody {
    pub groups: Vec<GroupSummary>,
}

/// GET /agents/groups
async fn list_groups() -> Response {
    if let Err(response) = agent_id() {
        return response;
    }
    let groups = GROUP_SERVICE.list().await;
    answer(
        groups.map(|groups| json(200, GroupsBody { groups })),
        "[Groups] GET /agents/groups failed",
    )
}
