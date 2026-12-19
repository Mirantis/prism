//! The agent's tools in a voice session: each call runs on a task of its own in the
//! session's spend context, and a finished response can wait for the calls still running.
//! Stopping the session signals every call still running, as a Stop signals a chat turn's
//! tools: a tool that honours its abort signal ends its work, and its answer goes nowhere.

use std::collections::HashMap;
use std::sync::Arc;

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::lib::inference_gate::INFERENCE_GATE;
use crate::lib::realtime_providers::voice_session::RealtimeFunctionTool;
use crate::lib::spend_context::with_spend_context;
use crate::services::computer::agent_computer::ModelChannel;
use crate::services::meeting::realtime_usage::RealtimeSpend;
use crate::services::voice::realtime_tools::PreparedTools;

/// What a call answers while the computer is held for a secure sign-in.
pub(crate) const HELD_FOR_SIGN_IN: &str =
    "The computer is held for a secure sign-in, so no tool runs now. Try again after it.";

/// What a call answers: its output, and the declarations a `load_tools` call changed,
/// which the session declares before it hands the output back.
pub struct CallOutcome {
    pub output: String,
    pub changed_tools: Option<Arc<Vec<RealtimeFunctionTool>>>,
}

#[derive(Default)]
struct Runs {
    running: HashMap<u64, Shared<BoxFuture<'static, ()>>>,
    next: u64,
}

pub struct VoiceTools {
    tools: PreparedTools,
    spend: RealtimeSpend,
    /// The declarations the session has; a `load_tools` call replaces them.
    declared: Mutex<Arc<Vec<RealtimeFunctionTool>>>,
    runs: Mutex<Runs>,
    /// Cancelled when the session stops; each call's abort signal is a child of it.
    cancel: CancellationToken,
}

impl VoiceTools {
    pub fn new(tools: PreparedTools, spend: RealtimeSpend) -> Arc<Self> {
        let declared = tools.declarations();
        Arc::new(Self {
            tools,
            spend,
            declared: Mutex::new(declared),
            runs: Mutex::new(Runs::default()),
            cancel: CancellationToken::new(),
        })
    }

    /// Signal every call running now or started later to stop. The session calls this as
    /// it stops.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// The declarations the session opens with.
    pub fn declared(&self) -> Arc<Vec<RealtimeFunctionTool>> {
        self.declared.lock().clone()
    }

    /// Run one call on a task of its own, then hand its outcome to `answer`. The session's
    /// spend context covers the model calls a tool makes, such as a coding-agent task.
    /// An image the call returns goes to `channel`, the session itself. While a secure
    /// takeover of the computer holds the inference gate, the agent acts on nothing, so
    /// the call is refused instead of run.
    pub fn start(
        self: &Arc<Self>,
        name: String,
        arguments_json: String,
        channel: Option<Arc<dyn ModelChannel>>,
        answer: impl FnOnce(CallOutcome) + Send + 'static,
    ) {
        self.start_unless_held(INFERENCE_GATE.held(), name, arguments_json, channel, answer);
    }

    /// `start`, with the gate read by the caller.
    pub(crate) fn start_unless_held(
        self: &Arc<Self>,
        held: bool,
        name: String,
        arguments_json: String,
        channel: Option<Arc<dyn ModelChannel>>,
        answer: impl FnOnce(CallOutcome) + Send + 'static,
    ) {
        let this = self.clone();
        let abort = self.cancel.child_token();
        let run: Shared<BoxFuture<'static, ()>> = async move {
            if held {
                answer(CallOutcome {
                    output: HELD_FOR_SIGN_IN.to_string(),
                    changed_tools: None,
                });
                return;
            }
            let output = with_spend_context(
                this.spend.context(),
                this.tools.execute(&name, &arguments_json, channel, abort),
            )
            .await
            .output;
            answer(CallOutcome {
                output,
                changed_tools: this.take_changed_declarations(),
            });
        }
        .boxed()
        .shared();
        let id = {
            let mut runs = self.runs.lock();
            runs.next += 1;
            let id = runs.next;
            runs.running.insert(id, run.clone());
            id
        };
        let this = self.clone();
        tokio::spawn(async move {
            run.await;
            this.runs.lock().running.remove(&id);
        });
    }

    /// Whether a call is still running.
    pub fn running(&self) -> bool {
        !self.runs.lock().running.is_empty()
    }

    /// Call `finished` once every call started so far has ended.
    pub fn after_running(&self, finished: Box<dyn FnOnce() + Send>) {
        let running: Vec<Shared<BoxFuture<'static, ()>>> =
            self.runs.lock().running.values().cloned().collect();
        tokio::spawn(async move {
            futures::future::join_all(running).await;
            finished();
        });
    }

    fn take_changed_declarations(&self) -> Option<Arc<Vec<RealtimeFunctionTool>>> {
        let declarations = self.tools.declarations();
        let mut declared = self.declared.lock();
        if Arc::ptr_eq(&declarations, &declared) {
            return None;
        }
        *declared = declarations.clone();
        Some(declarations)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use tokio::sync::{Notify, mpsc};

    use super::*;
    use crate::ai::{Tool, ToolSet, execute_fn, zod_schema};
    use crate::lib::task_tool::{Invoker, create_task_tool};
    use crate::services::agent_workspace_service::SubagentInfo;
    use crate::services::conversation_search_service::SearchScope;
    use crate::services::meeting::realtime_usage::RealtimePurpose;
    use crate::services::voice::realtime_tools::{RealtimeToolsOptions, prepare_realtime_tools};
    use crate::types::InvokeResponse;

    fn tool(execute: crate::ai::tool::ToolExecuteFunction) -> Tool {
        Tool {
            description: Some("A tool".into()),
            input_schema: zod_schema(json!({ "type": "object", "properties": {} })),
            execute: Some(execute),
            ..Default::default()
        }
    }

    /// A command that runs until its abort signal fires, and a leave that ignores its
    /// signal and returns once `leave` lets it.
    fn session_tools(leave: Arc<Notify>, extra: ToolSet) -> Arc<VoiceTools> {
        let mut tools = extra;
        tools.insert(
            "shell_exec".into(),
            tool(execute_fn(|_input, options| async move {
                options.abort_signal.expect("a signal").cancelled().await;
                Ok(json!("stopped"))
            })),
        );
        tools.insert(
            "leave_call".into(),
            tool(execute_fn(move |_input, _options| {
                let leave = leave.clone();
                async move {
                    leave.notified().await;
                    Ok(json!("left"))
                }
            })),
        );
        VoiceTools::new(
            prepare_realtime_tools(&tools, RealtimeToolsOptions::default()),
            RealtimeSpend::new(RealtimePurpose::Call, None),
        )
    }

    fn call(tools: &Arc<VoiceTools>, name: &str, answers: &mpsc::UnboundedSender<String>) {
        let (answers, called) = (answers.clone(), name.to_string());
        tools.start(name.into(), "{}".into(), None, move |outcome| {
            let _ = answers.send(format!("{called}: {}", outcome.output));
        });
    }

    #[tokio::test]
    async fn stopping_signals_every_running_call_and_lets_one_that_ignores_it_finish() {
        let leave = Arc::new(Notify::new());
        let tools = session_tools(leave.clone(), ToolSet::new());
        let (answers, mut answered) = mpsc::unbounded_channel();
        call(&tools, "shell_exec", &answers);
        call(&tools, "shell_exec", &answers);
        call(&tools, "leave_call", &answers);
        tokio::task::yield_now().await;
        assert!(answered.try_recv().is_err());

        tools.cancel();
        let mut stopped = vec![
            answered.recv().await.unwrap(),
            answered.recv().await.unwrap(),
        ];
        stopped.sort();
        assert_eq!(stopped, vec!["shell_exec: stopped", "shell_exec: stopped"]);
        assert!(tools.running());

        leave.notify_one();
        assert_eq!(answered.recv().await.unwrap(), "leave_call: left");
        let (done, finished) = tokio::sync::oneshot::channel();
        tools.after_running(Box::new(move || {
            let _ = done.send(());
        }));
        finished.await.unwrap();
        assert!(!tools.running());

        // A call the model makes after the stop is signalled from its start.
        call(&tools, "shell_exec", &answers);
        assert_eq!(answered.recv().await.unwrap(), "shell_exec: stopped");
    }

    #[tokio::test]
    async fn stopping_stops_a_subagent_a_call_is_waiting_for() {
        let invoker: Invoker = Arc::new(|request| {
            Box::pin(async move {
                request.abort_signal.expect("a signal").cancelled().await;
                Ok(InvokeResponse {
                    response: "Stopped.".into(),
                    ..Default::default()
                })
            })
        });
        let subagent = SubagentInfo {
            id: "subagent-1".into(),
            name: "Research Bot".into(),
            description: "Researches.".into(),
        };
        let mut extra = ToolSet::new();
        extra.insert(
            "Task".into(),
            create_task_tool(
                vec![subagent],
                "user-1".into(),
                SearchScope::Current,
                invoker,
            ),
        );
        let tools = session_tools(Arc::new(Notify::new()), extra);
        let (answers, mut answered) = mpsc::unbounded_channel();
        let input = json!({ "description": "d", "prompt": "p", "subagent_type": "Research Bot" });
        let sender = answers.clone();
        tools.start("Task".into(), input.to_string(), None, move |outcome| {
            let _ = sender.send(outcome.output);
        });
        tokio::task::yield_now().await;
        assert!(answered.try_recv().is_err());

        tools.cancel();
        let output: Value = serde_json::from_str(&answered.recv().await.unwrap()).unwrap();
        assert_eq!(output["response"], "Stopped.");
    }
}
