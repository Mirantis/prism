//! The agent's screen on a group's call whose call server can show it: one tool starts and
//! stops the sharing, and the call server is told after each call of it.

use std::sync::Arc;

use futures::FutureExt;
use futures::future::BoxFuture;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::ai::{Tool, ToolSet, execute_fn, tool, zod_schema};
use crate::services::computer::computer_service::COMPUTER_SERVICE;
use crate::services::extensions::tool_hooks::{ToolHookRun, with_tool_hooks};
use crate::services::voice::realtime_tools::{
    PreparedTools, RealtimeToolsOptions, prepare_realtime_tools,
};
use crate::services::voice::voice_chat_tools::VOICE_CHAT_TRUNCATION_GUIDANCE;

pub const COMPUTER_SHARE_NAME: &str = "computer_share";

const DESCRIPTION: &str = "Share your computer's screen on this call, or stop sharing it. Everyone on the call can see it while you share it and use the computer tools. The computer opens if it is not open yet.";

type Open = Arc<dyn Fn() -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync>;
type Tell = Arc<dyn Fn(bool) + Send + Sync>;

#[derive(Deserialize)]
struct ComputerShareInput {
    sharing: bool,
}

/// `computer` with the tool that shares its screen. `tell` gives the call server the state after
/// each call, a repeated one included, so an agent asked to share again is shown again.
pub fn with_screen_share(
    computer: PreparedTools,
    hook_run: ToolHookRun,
    tell: Tell,
) -> PreparedTools {
    // The call shows the runtime's own computer, so that is the one to open.
    let open: Open = Arc::new(|| {
        async {
            COMPUTER_SERVICE.open_local().await?;
            Ok(())
        }
        .boxed()
    });
    let mut tools = ToolSet::new();
    tools.insert(
        COMPUTER_SHARE_NAME.to_string(),
        computer_share_tool(open, tell),
    );
    let share = prepare_realtime_tools(
        &with_tool_hooks(tools, hook_run),
        RealtimeToolsOptions {
            label: "Screen".to_string(),
            truncation_guidance: VOICE_CHAT_TRUNCATION_GUIDANCE.to_string(),
            ..Default::default()
        },
    );
    join(computer, share)
}

/// The tools of the computer and the one that shares its screen, which runs outside the
/// computer's own calls, so a Stop of the computer task does not refuse it.
fn join(computer: PreparedTools, share: PreparedTools) -> PreparedTools {
    let declarations = Arc::new(
        computer
            .declarations()
            .iter()
            .chain(share.declarations().iter())
            .cloned()
            .collect::<Vec<_>>(),
    );
    PreparedTools {
        declarations: Arc::new(move || declarations.clone()),
        count: computer.count + share.count,
        catalog: computer.catalog.clone(),
        execute: Arc::new(move |name, arguments_json, channel| {
            let tools = if name == COMPUTER_SHARE_NAME {
                share.clone()
            } else {
                computer.clone()
            };
            async move { tools.execute(&name, &arguments_json, channel).await }.boxed()
        }),
    }
}

fn computer_share_tool(open: Open, tell: Tell) -> Tool {
    // One call at a time: a stop asked for while the computer opens comes after the start.
    let turn = Arc::new(tokio::sync::Mutex::new(()));
    tool(Tool {
        description: Some(DESCRIPTION.to_string()),
        input_schema: zod_schema(json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "properties": {
                "sharing": {
                    "description": "true to share your screen, false to stop.",
                    "type": "boolean"
                }
            },
            "required": ["sharing"],
            "additionalProperties": false
        })),
        execute: Some(execute_fn(move |input: Value, _| {
            let (open, tell, turn) = (open.clone(), tell.clone(), turn.clone());
            async move {
                let ComputerShareInput { sharing } = serde_json::from_value(input)?;
                let _turn = turn.lock().await;
                if sharing {
                    open().await?;
                }
                tell(sharing);
                let message = if sharing {
                    "Everyone on this call can see your screen now."
                } else {
                    "Your screen is no longer shared."
                };
                Ok(json!({ "success": true, "message": message }))
            }
        })),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use parking_lot::Mutex;

    use super::*;
    use crate::services::voice::realtime_tools::ToolRun;
    use crate::services::voice::voice_chat_tools::prepare_voice_chat_tools;

    /// A call's tools with the share tool beside one computer tool, and what the call server
    /// was told.
    fn shared(open: Open) -> (PreparedTools, Arc<Mutex<Vec<bool>>>) {
        let told = Arc::new(Mutex::new(Vec::new()));
        let record = told.clone();
        let prepare = |name: &str, tool: Tool| {
            let mut tools = ToolSet::new();
            tools.insert(name.to_string(), tool);
            prepare_realtime_tools(&tools, RealtimeToolsOptions::default())
        };
        let computer = Tool {
            input_schema: zod_schema(json!({ "type": "object", "properties": {} })),
            execute: Some(execute_fn(|_, _| async { Ok(json!("the picture")) })),
            ..Default::default()
        };
        let share = computer_share_tool(open, Arc::new(move |sharing| record.lock().push(sharing)));
        let computer = join(
            prepare("computer_screen", computer),
            prepare(COMPUTER_SHARE_NAME, share),
        );
        let base = prepare_realtime_tools(&ToolSet::new(), RealtimeToolsOptions::default());
        let tools = prepare_voice_chat_tools(base, Some(computer), None);
        (tools, told)
    }

    async fn run(tools: &PreparedTools, name: &str, input: &str) -> ToolRun {
        tools.execute(name, input, None).await
    }

    fn opens() -> Open {
        Arc::new(|| async { Ok(()) }.boxed())
    }

    #[tokio::test]
    async fn stands_beside_the_computer_tools() {
        let (tools, told) = shared(opens());
        let names: Vec<String> = tools
            .declarations()
            .iter()
            .map(|tool| tool.name.clone())
            .collect();
        assert_eq!(names, ["computer_screen", "computer_share"]);
        assert_eq!(tools.count, 2);
        let screen = run(&tools, "computer_screen", "{}").await;
        assert!(screen.output.contains("the picture"), "{}", screen.output);
        assert!(told.lock().is_empty());
    }

    #[tokio::test]
    async fn tells_the_call_server_after_each_call() {
        let (tools, told) = shared(opens());
        for sharing in [true, true, false, false] {
            let input = json!({ "sharing": sharing }).to_string();
            assert!(run(&tools, "computer_share", &input).await.success);
        }
        assert_eq!(*told.lock(), [true, true, false, false]);
    }

    #[tokio::test]
    async fn opens_the_computer_before_it_shares() {
        let opened = Arc::new(Mutex::new(0));
        let count = opened.clone();
        let (tools, told) = shared(Arc::new(move || {
            *count.lock() += 1;
            async { Ok(()) }.boxed()
        }));
        run(&tools, "computer_share", r#"{"sharing":false}"#).await;
        assert_eq!(*opened.lock(), 0);
        run(&tools, "computer_share", r#"{"sharing":true}"#).await;
        assert_eq!(*opened.lock(), 1);
        assert_eq!(*told.lock(), [false, true]);
    }

    #[tokio::test]
    async fn shares_nothing_when_the_computer_does_not_open() {
        let (tools, told) = shared(Arc::new(|| {
            async { Err(anyhow::anyhow!("no display")) }.boxed()
        }));
        let run = run(&tools, "computer_share", r#"{"sharing":true}"#).await;
        assert!(!run.success);
        assert!(run.output.contains("no display"), "{}", run.output);
        assert!(told.lock().is_empty());
    }

    #[tokio::test]
    async fn stops_after_a_start_that_still_opens_the_computer() {
        let ready = Arc::new(tokio::sync::Notify::new());
        let wait = ready.clone();
        let (tools, told) = shared(Arc::new(move || {
            let wait = wait.clone();
            async move {
                wait.notified().await;
                Ok(())
            }
            .boxed()
        }));
        let start = run(&tools, "computer_share", r#"{"sharing":true}"#);
        let stop = async {
            tokio::task::yield_now().await;
            ready.notify_one();
            run(&tools, "computer_share", r#"{"sharing":false}"#).await
        };
        tokio::join!(start, stop);
        assert_eq!(*told.lock(), [true, false]);
    }

    #[tokio::test]
    async fn refuses_a_call_that_names_no_state() {
        let (tools, told) = shared(opens());
        assert!(!run(&tools, "computer_share", "{}").await.success);
        assert!(told.lock().is_empty());
    }
}
