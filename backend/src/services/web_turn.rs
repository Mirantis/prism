//! A chat turn the runtime starts in the owner's web conversation: a skill run on the
//! owner's behalf, or the request an extension command returns. The reply streams
//! over the chat socket the client is already on.

use std::sync::Arc;

use serde_json::json;

use crate::config::CONFIG;
use crate::lib::log_redaction::err_json;
use crate::log_error;
use crate::services::channel_adapter_interface::ChannelName;
use crate::services::conversation_engine_service::{
    CONVERSATION_ENGINE_SERVICE, ChannelLabelFor, ChatInput, ChatMetadata,
};
use crate::services::conversation_service::CONVERSATION_SERVICE;
use crate::services::task_notification_service::{
    TASK_NOTIFICATION_SERVICE, TaskNotificationTarget,
};
use crate::services::web_chat_label::web_chat_label;

/// The owner's web conversation `thread_id`, where a command runs.
pub fn web_conversation(thread_id: &str) -> TaskNotificationTarget {
    TaskNotificationTarget {
        thread_id: thread_id.to_string(),
        agent_id: CONFIG.agent_id().unwrap_or_default(),
        user_id: CONFIG.owner_user_id(),
        origin_channel: Some(ChannelName::Websocket.as_str().to_string()),
        origin_channel_id: None,
    }
}

/// The owner's thread a turn runs in: `requested` when the owner owns it, else the
/// latest thread, created when there is none. `None` when `requested` names a
/// thread the owner does not own.
pub async fn resolve_web_thread(
    agent_id: &str,
    requested: Option<&str>,
) -> anyhow::Result<Option<String>> {
    let Some(requested) = requested.filter(|id| !id.is_empty()) else {
        let thread = CONVERSATION_SERVICE
            .get_or_create_latest_thread(agent_id, &CONFIG.owner_user_id())
            .await?;
        return Ok(Some(thread.id));
    };
    CONVERSATION_SERVICE
        .get_owned_thread_id(&CONFIG.owner_user_id(), agent_id, requested)
        .await
}

/// Answers `notification`, the request an extension command returned, as the
/// runtime's report in the owner's thread: it authorizes nothing the owner did not.
/// Returns once it is stored; the turn runs on.
pub async fn start_extension_turn(thread_id: &str, notification: &str) -> anyhow::Result<()> {
    let id = format!("extension-command-{}", uuid::Uuid::new_v4());
    TASK_NOTIFICATION_SERVICE
        .deliver(&web_conversation(thread_id), &id, notification)
        .await
}

/// Starts the turn and returns at once; an engine error becomes a friendly step.
pub fn start_runtime_turn(
    agent_id: String,
    thread_id: String,
    message: String,
    what: &'static str,
) {
    let channel_label_for: ChannelLabelFor =
        Arc::new(|thread_id: String| Box::pin(async move { web_chat_label(&thread_id).await }));
    let input = ChatInput {
        user_id: CONFIG.owner_user_id(),
        agent_id,
        message,
        runtime_written: true,
        thread_id: Some(thread_id),
        metadata: Some(ChatMetadata {
            channel: Some(ChannelName::Websocket),
            ..ChatMetadata::default()
        }),
        channel_label_for: Some(channel_label_for),
        ..ChatInput::default()
    };
    tokio::spawn(async move {
        if let Err(err) = CONVERSATION_ENGINE_SERVICE.chat(input).await {
            log_error!(json!({ "err": err_json(&err) }), "[Web turn] {what} failed");
        }
    });
}
