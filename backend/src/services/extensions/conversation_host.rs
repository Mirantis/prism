//! The `conversation` import: an extension reports to the conversation its call runs
//! in, or shows a UI there. The report is the runtime's, never the person's words.

use serde_json::Value;

use super::host::{ErrorCode, ExtensionError};
use crate::prompts::task_notification_prompt::render_extension_report;
use crate::services::channel_adapter_interface::{ChannelName, ChatPlatform};
use crate::services::generated_ui::generated_ui_service::{
    GENERATED_UI_SERVICE, GeneratedUiCaller,
};
use crate::services::message_delivery_service::MESSAGE_DELIVERY_SERVICE;
use crate::services::task_notification_service::{
    TASK_NOTIFICATION_SERVICE, TaskNotificationTarget,
};

/// The longest report an extension may send.
pub const MAX_REPORT_CHARS: usize = 20_000;

fn error(code: ErrorCode, message: impl Into<String>) -> ExtensionError {
    ExtensionError {
        code,
        message: message.into(),
    }
}

/// Stores `text` in the conversation as the runtime's report from `extension_id`,
/// and the agent answers it.
pub async fn notify(
    target: &TaskNotificationTarget,
    extension_id: &str,
    text: &str,
) -> Result<(), ExtensionError> {
    if text.trim().is_empty() {
        return Err(error(ErrorCode::InvalidInput, "the report is empty"));
    }
    if text.chars().count() > MAX_REPORT_CHARS {
        return Err(error(
            ErrorCode::InvalidInput,
            format!("the report is longer than {MAX_REPORT_CHARS} characters"),
        ));
    }
    let id = format!("extension-report-{}", uuid::Uuid::new_v4());
    TASK_NOTIFICATION_SERVICE
        .deliver(target, &id, &render_extension_report(extension_id, text))
        .await
        .map_err(|err| error(ErrorCode::Internal, format!("{err:#}")))
}

/// Posts the UI `spec` to the conversation, after the checks the agent's own
/// `show_ui` passes.
pub async fn show_ui(target: &TaskNotificationTarget, spec: &str) -> Result<(), ExtensionError> {
    let input: Value = serde_json::from_str(spec).map_err(|err| {
        error(
            ErrorCode::InvalidInput,
            format!("the spec is not JSON: {err}"),
        )
    })?;
    let origin_channel = target
        .origin_channel
        .as_deref()
        .and_then(ChatPlatform::parse)
        .map_or(ChannelName::Websocket, ChannelName::from);
    let caller = GeneratedUiCaller {
        agent_id: target.agent_id.clone(),
        user_id: target.user_id.clone(),
        thread_id: target.thread_id.clone(),
        origin_channel,
    };
    let checked = GENERATED_UI_SERVICE
        .check(&caller, &input)
        .await
        .map_err(|invalid| error(ErrorCode::InvalidInput, invalid.to_string()))?;
    let context = MESSAGE_DELIVERY_SERVICE
        .thread_context(
            &target.thread_id,
            target.origin_channel.as_deref(),
            target.origin_channel_id.as_deref(),
        )
        .await
        .map_err(|err| error(ErrorCode::Internal, format!("{err:#}")))?;
    GENERATED_UI_SERVICE
        .publish(
            &target.agent_id,
            &target.user_id,
            &target.thread_id,
            Some(context.context),
            checked,
            None,
        )
        .await
        .map_err(|err| error(ErrorCode::Internal, format!("{err:#}")))?;
    Ok(())
}
