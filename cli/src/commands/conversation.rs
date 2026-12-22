//! `/clear` and `/context`: a new conversation, and what fills this one's context.

use std::path::PathBuf;

use super::CommandContext;
use crate::api::ApiClient;
use crate::event::AppEvent;
use crate::protocol::ThreadMode;

/// The answer to `/clear` on an agent that keeps one conversation.
pub const ONE_CONVERSATION: &str =
    "This agent keeps one conversation, so it cannot start a new one. /compact frees up context.";

pub async fn clear(c: &CommandContext) -> String {
    let api = &c.ctx.api;
    match api.thread_mode().await {
        None => return "The runtime did not answer. Try /clear again.".into(),
        Some(ThreadMode::Single) => return ONE_CONVERSATION.into(),
        Some(ThreadMode::Multi) => {}
    }
    match new_conversation(api).await {
        Some(thread_id) => {
            c.ctx.send(AppEvent::Cleared(thread_id));
            String::new()
        }
        None => "The runtime could not start a new conversation. Try /clear again.".into(),
    }
}

/// Start a conversation rooted in this process's working directory, or in the
/// agent's workspace when the runtime is on another machine. `None` when the runtime
/// could not.
pub async fn new_conversation(api: &ApiClient) -> Option<String> {
    let cwd = api.on_this_machine().await?.then(|| {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .display()
            .to_string()
    });
    api.create_thread(cwd.as_deref()).await
}

pub async fn context(c: &CommandContext) -> String {
    let Some(thread_id) = &c.thread_id else {
        return "No active conversation yet.".into();
    };
    match c.ctx.api.thread_context(thread_id).await {
        Ok(breakdown) => {
            c.ctx.send(AppEvent::ContextReport {
                thread_id: thread_id.clone(),
                breakdown,
            });
            String::new()
        }
        Err(e) => e.detail_or_message(),
    }
}
