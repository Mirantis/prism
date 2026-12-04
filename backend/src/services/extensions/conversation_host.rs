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

/// The owner's web conversation `thread_id`, where a command runs.
pub fn web_conversation(thread_id: &str) -> TaskNotificationTarget {
    TaskNotificationTarget {
        thread_id: thread_id.to_string(),
        agent_id: crate::config::CONFIG.agent_id().unwrap_or_default(),
        user_id: crate::config::CONFIG.owner_user_id(),
        origin_channel: Some(ChannelName::Websocket.as_str().to_string()),
        origin_channel_id: None,
    }
}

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
    deliver_report(target, &id, &render_extension_report(extension_id, text))
        .await
        .map_err(|err| error(ErrorCode::Internal, format!("{err:#}")))
}

/// Stores a rendered report in the target's conversation under `id`, and the agent
/// answers it. The one path every extension report takes.
pub async fn deliver_report(
    target: &TaskNotificationTarget,
    id: &str,
    report: &str,
) -> anyhow::Result<()> {
    #[cfg(test)]
    if let Some(reports) = testing::REPORTS.lock().as_mut() {
        reports.push((target.thread_id.clone(), report.to_string()));
        return Ok(());
    }
    TASK_NOTIFICATION_SERVICE.deliver(target, id, report).await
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
        )
        .await
        .map_err(|err| error(ErrorCode::Internal, format!("{err:#}")))?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    use parking_lot::Mutex;

    /// While set, each report is recorded here as `(thread id, text)` instead of
    /// starting a turn.
    pub(crate) static REPORTS: Mutex<Option<Vec<(String, String)>>> = Mutex::new(None);
}
