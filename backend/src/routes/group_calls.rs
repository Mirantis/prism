//! Group Calls Route
//!
//! GET /agents/calls — the WebSocket on which the call server puts this agent on a group's
//! voice call (`services/voice/group_call_socket.rs`). Served on `AGENT_MESSAGES_PORT` alone,
//! beside `POST /agents/groups` and with its check of who connects. That check is what the
//! socket's authority comes from, so no field of a frame says who sent it.

use axum::Router;
use axum::extract::Request;
use axum::response::Response;
use axum::routing::get;

use crate::protocol::chat_protocol::MAX_FRAME_BYTES;
use crate::routes::agent_messages::refused_delivery;
use crate::services::voice::group_call_socket::serve_call;
use crate::services::websocket_upgrades::accept_upgrade;

pub fn router() -> Router {
    Router::new().route("/agents/calls", get(join_call))
}

async fn join_call(req: Request) -> Response {
    if let Some(refused) = refused_delivery(req.headers()) {
        return refused;
    }
    match accept_upgrade(req).await {
        Ok(upgrade) => upgrade
            .max_message_size(MAX_FRAME_BYTES)
            .max_frame_size(MAX_FRAME_BYTES)
            .on_upgrade(serve_call),
        Err(refusal) => refusal,
    }
}
