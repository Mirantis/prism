//! Tools for a call that runs in an app on the agent's computer: connecting its voice to
//! the call, and taking it out.
//!
//! The call is the app's. The agent joins it with the computer tools and uses the app's own
//! controls for mute, chat, screen sharing and hanging up, so these two tools only connect
//! and disconnect the voice, the same way in every app.
//!
//! Registered only where a call can run: a voice provider and the computer's desktop. Both
//! are fixed at startup, so the tools block stays the same from request to request.

use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::ai::{Tool, ToolSet, execute_fn, tool, zod_schema};
use crate::lib::realtime_providers::get_realtime_provider::get_realtime_provider;
use crate::services::call::call_service::{CALL_SERVICE, JoinCallInput, JoinCallResult};
use crate::services::computer::supported::has_computer;
use crate::tools::meeting::empty_input_schema;
use crate::types::PromptSource;

pub const JOIN_CALL_TOOL_NAME: &str = "join_call";
pub const LEAVE_CALL_TOOL_NAME: &str = "leave_call";

/// Chat turns declare both tools. A call keeps the one that disconnects its voice.
pub const CALL_TOOL_NAMES: [&str; 2] = [JOIN_CALL_TOOL_NAME, LEAVE_CALL_TOOL_NAME];

const JOIN_CALL_DESCRIPTION: &str = "Take part by voice in the call that runs on your computer: you hear the call and speak in it in real time. Get into the call first with the computer tools, in whatever app it runs in: open the link in your browser or start the installed app, turn the camera off, and press join. Then call this at once, also while you wait in a lobby: your voice listens and waits until it hears people. It reports whether the call app is using your microphone (`micCaptured`); when it is not, nobody hears you, so unmute in the app or choose \"Built-in Audio Analog Stereo\" as its microphone. One call at a time.";
const LEAVE_CALL_DESCRIPTION: &str = "Take your voice out of the call on your computer. This does not hang up: leave the call in the app with the computer tools first.";

const STOPPED: &str = "Stopped before your voice joined the call.";

/// `work`'s output, or `None` once `abort` fires, which drops `work`.
async fn unless_stopped<T>(
    work: impl Future<Output = T>,
    abort: Option<CancellationToken>,
) -> Option<T> {
    let Some(abort) = abort else {
        return Some(work.await);
    };
    tokio::select! {
        output = work => Some(output),
        _ = abort.cancelled() => None,
    }
}

/// Whether this host can carry a call: a voice provider and a computer with its desktop.
pub fn is_call_supported() -> bool {
    get_realtime_provider().is_configured() && has_computer()
}

/// Agent messages and task notices also start chat turns. Keep the tool definitions
/// stable for the prompt cache and check the turn's source at execution.
pub(crate) fn guard_chat_calls(tools: &mut ToolSet, source: PromptSource) {
    if source == PromptSource::Person {
        return;
    }
    for name in CALL_TOOL_NAMES {
        if let Some(tool) = tools.get_mut(name) {
            tool.execute = Some(execute_fn(|_, _| async {
                Ok(json!({
                    "success": false,
                    "message": "A person must ask in chat to connect or disconnect your voice."
                }))
            }));
        }
    }
}

pub struct CallToolsInput {
    pub user_id: String,
    pub agent_id: String,
}

pub fn get_call_tools(input: CallToolsInput) -> ToolSet {
    let mut tools = ToolSet::new();
    let (user_id, agent_id) = (input.user_id, input.agent_id);
    tools.insert(
        JOIN_CALL_TOOL_NAME.to_string(),
        tool(Tool {
            description: Some(JOIN_CALL_DESCRIPTION.to_string()),
            input_schema: zod_schema(empty_input_schema()),
            execute: Some(execute_fn(move |_input, options| {
                let input = JoinCallInput {
                    user_id: user_id.clone(),
                    agent_id: agent_id.clone(),
                };
                async move {
                    // A Stop signals the tool rather than dropping it, and a dropped join
                    // ends the call it was starting.
                    let joined = unless_stopped(CALL_SERVICE.join(input), options.abort_signal)
                        .await
                        .unwrap_or_else(|| JoinCallResult {
                            success: false,
                            mic_captured: false,
                            app: None,
                            message: STOPPED.to_string(),
                        });
                    Ok(serde_json::to_value(joined)?)
                }
            })),
            ..Default::default()
        }),
    );
    tools.insert(
        LEAVE_CALL_TOOL_NAME.to_string(),
        tool(Tool {
            description: Some(LEAVE_CALL_DESCRIPTION.to_string()),
            input_schema: zod_schema(empty_input_schema()),
            execute: Some(execute_fn(|_input, _options| async {
                Ok(json!({ "success": true, "message": CALL_SERVICE.leave().await }))
            })),
            ..Default::default()
        }),
    );
    tools
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[tokio::test]
    async fn only_a_persons_chat_turn_can_connect_or_disconnect_the_voice() {
        for source in [
            PromptSource::Agent,
            PromptSource::Task,
            PromptSource::Person,
        ] {
            let mut tools = get_call_tools(CallToolsInput {
                user_id: "user-1".into(),
                agent_id: "agent-1".into(),
            });
            for tool in tools.values_mut() {
                tool.execute = Some(execute_fn(|_, _| async { Ok(json!({"success": true})) }));
            }
            guard_chat_calls(&mut tools, source);
            for name in CALL_TOOL_NAMES {
                let execute = tools[name].execute.as_ref().unwrap();
                let result = execute(json!({}), Default::default()).await.unwrap();
                assert_eq!(
                    result["success"],
                    source == PromptSource::Person,
                    "{source:?} {name}"
                );
            }
        }
    }

    struct Dropped(Arc<AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn drops_a_join_the_turns_stop_signals() {
        let dropped = Arc::new(AtomicBool::new(false));
        let held = Dropped(dropped.clone());
        let abort = CancellationToken::new();
        let waiting = tokio::spawn(unless_stopped(
            async move {
                let _held = held;
                std::future::pending::<()>().await
            },
            Some(abort.clone()),
        ));
        tokio::task::yield_now().await;
        assert!(!dropped.load(Ordering::SeqCst));
        abort.cancel();
        assert_eq!(waiting.await.unwrap(), None);
        assert!(dropped.load(Ordering::SeqCst));
        assert_eq!(unless_stopped(async { 7 }, None).await, Some(7));
    }
}
