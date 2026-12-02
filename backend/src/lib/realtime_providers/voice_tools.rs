//! The agent's tools in a voice session: each call runs on a task of its own in the
//! session's spend context, and a finished response can wait for the calls still running.

use std::collections::HashMap;
use std::sync::Arc;

use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use parking_lot::Mutex;

use crate::lib::realtime_providers::voice_session::RealtimeFunctionTool;
use crate::lib::spend_context::with_spend_context;
use crate::services::meeting::realtime_usage::RealtimeSpend;
use crate::services::voice::realtime_tools::PreparedTools;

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
}

impl VoiceTools {
    pub fn new(tools: PreparedTools, spend: RealtimeSpend) -> Arc<Self> {
        let declared = tools.declarations();
        Arc::new(Self {
            tools,
            spend,
            declared: Mutex::new(declared),
            runs: Mutex::new(Runs::default()),
        })
    }

    /// The declarations the session opens with.
    pub fn declared(&self) -> Arc<Vec<RealtimeFunctionTool>> {
        self.declared.lock().clone()
    }

    /// Run one call on a task of its own, then hand its outcome to `answer`. The session's
    /// spend context covers the model calls a tool makes, such as a coding-agent task.
    pub fn start(
        self: &Arc<Self>,
        name: String,
        arguments_json: String,
        answer: impl FnOnce(CallOutcome) + Send + 'static,
    ) {
        let this = self.clone();
        let run: Shared<BoxFuture<'static, ()>> = async move {
            let output = with_spend_context(
                this.spend.context(),
                this.tools.execute(&name, &arguments_json),
            )
            .await;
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

    /// Call `finished` once every call started so far has ended.
    pub fn after_running(&self, finished: Arc<dyn Fn() + Send + Sync>) {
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
