//! Tool assembly for voice chat, including optional desktop control.

use std::collections::HashSet;
use std::sync::Arc;

use futures::FutureExt;
use parking_lot::Mutex;

use crate::ai::json::js_stringify;
use crate::lib::realtime_providers::voice_session::RealtimeFunctionTool;
use crate::services::voice::realtime_tools::{PreparedTools, ToolRun};
use crate::support::now_iso;
use crate::tools::meeting::MEETING_TOOL_NAMES;
use crate::types::ToolCallRecord;

/// Takes each call the voice chat ran, as a chat turn records it.
pub type CallRecorder = Arc<dyn Fn(ToolCallRecord) + Send + Sync>;

/// What a truncated result tells the model in a voice chat. Speech is the only thing that
/// leaves this call, so there is nowhere to hand the rest of a large result.
pub const VOICE_CHAT_TRUNCATION_GUIDANCE: &str = concat!(
    "You cannot hand the rest over — speech is what leaves this call, not a result of this ",
    "size — so say the part that answers the question and offer to go into more of it out ",
    "loud. If the answer needs something from the omitted middle, search the saved output ",
    "with a pattern — never read it through, because everything you pull back stays in ",
    "this call's context for the rest of it, and this session's context is small."
);

/// The base declarations without the call-specific tools and those the computer declares.
fn base_names(
    base: &[RealtimeFunctionTool],
    meeting_names: &HashSet<String>,
    computer_names: &HashSet<String>,
) -> Vec<RealtimeFunctionTool> {
    base.iter()
        .filter(|d| !meeting_names.contains(&d.name) && !computer_names.contains(&d.name))
        .cloned()
        .collect()
}

/// Remove call-specific tools and route each declaration to its session's executor.
/// `record` gets every call the model made, a refused one included, so the calls it
/// stores pair one to one with the calls the session started.
pub fn prepare_voice_chat_tools(
    base: PreparedTools,
    computer: Option<PreparedTools>,
    record: Option<CallRecorder>,
) -> PreparedTools {
    let meeting_names: HashSet<String> = MEETING_TOOL_NAMES
        .iter()
        .map(|name| name.to_string())
        .collect();
    let computer_declarations: Arc<Vec<RealtimeFunctionTool>> = computer
        .as_ref()
        .map(|c| c.declarations())
        .unwrap_or_default();
    let computer_names: HashSet<String> = computer_declarations
        .iter()
        .map(|d| d.name.clone())
        .collect();

    let combine = {
        let meeting_names = meeting_names.clone();
        let computer_names = computer_names.clone();
        let computer = computer.clone();
        move |base: &[RealtimeFunctionTool]| -> Arc<Vec<RealtimeFunctionTool>> {
            let mut declarations = base_names(base, &meeting_names, &computer_names);
            if let Some(computer) = &computer {
                declarations.extend(computer.declarations().iter().cloned());
            }
            Arc::new(declarations)
        }
    };

    // Rebuilt only when a load changes the base set, so an unchanged set keeps its identity.
    let source = base.declarations();
    let initial = combine(&source);
    let cache = Arc::new(Mutex::new((source.clone(), initial)));

    // The base's count includes its deferred tools; the meeting and computer tools are never deferred.
    let kept = base_names(&source, &meeting_names, &computer_names).len();
    let count =
        base.count - (source.len() - kept) + computer.as_ref().map(|c| c.count).unwrap_or(0);

    let declarations = {
        let base = base.clone();
        let cache = cache.clone();
        Arc::new(move || {
            let current = base.declarations();
            let mut cached = cache.lock();
            if !Arc::ptr_eq(&current, &cached.0) {
                let rebuilt = combine(&current);
                *cached = (current, rebuilt);
            }
            cached.1.clone()
        })
    };

    let execute = {
        let base = base.clone();
        let computer = computer.clone();
        Arc::new(move |name: String, arguments_json: String, channel| {
            let record = record.clone();
            if meeting_names.contains(&name) {
                let refused = ToolRun::failed(format!("Unknown tool: {name}"));
                if let Some(record) = record {
                    record(call_record(&name, &arguments_json, &refused));
                }
                return async move { refused }.boxed();
            }
            let tools = match computer.clone() {
                Some(computer) if computer_names.contains(&name) => computer,
                _ => base.clone(),
            };
            async move {
                let run = tools.execute(&name, &arguments_json, channel).await;
                if let Some(record) = record {
                    record(call_record(&name, &arguments_json, &run));
                }
                run
            }
            .boxed()
        })
    };

    PreparedTools {
        declarations,
        count,
        execute,
        catalog: base.catalog.clone().filter(|catalog| !catalog.is_empty()),
    }
}

/// Tells `working` when the first of the calls in progress starts, and when the last of them
/// ends.
pub fn with_working(
    tools: PreparedTools,
    working: Arc<dyn Fn(bool) + Send + Sync>,
) -> PreparedTools {
    let running = Arc::new(Mutex::new(0usize));
    let execute = tools.execute.clone();
    PreparedTools {
        execute: Arc::new(move |name, arguments_json, channel| {
            let call = Running::start(running.clone(), working.clone());
            let run = execute(name, arguments_json, channel);
            async move {
                let _call = call;
                run.await
            }
            .boxed()
        }),
        ..tools
    }
}

/// A call in progress, until it is dropped: a call that is given up ends as well.
struct Running {
    count: Arc<Mutex<usize>>,
    working: Arc<dyn Fn(bool) + Send + Sync>,
}

impl Running {
    fn start(count: Arc<Mutex<usize>>, working: Arc<dyn Fn(bool) + Send + Sync>) -> Self {
        {
            // Told under the lock, so a start and an end are told in their order.
            let mut running = count.lock();
            *running += 1;
            if *running == 1 {
                working(true);
            }
        }
        Self { count, working }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let mut running = self.count.lock();
        *running -= 1;
        if *running == 0 {
            (self.working)(false);
        }
    }
}

/// A call as a chat turn stores it: its input as JSON text, and the text the model read.
fn call_record(name: &str, arguments_json: &str, run: &ToolRun) -> ToolCallRecord {
    let input = serde_json::from_str(arguments_json)
        .map(|input| js_stringify(&input))
        .unwrap_or_else(|_| "{}".to_string());
    ToolCallRecord {
        tool: name.to_string(),
        input,
        output: run.output.clone(),
        success: run.success,
        timestamp: now_iso(),
        // A failure's output is an error the runtime wrote, not a rendered result.
        rendered: run.success,
        truncated: run.truncation.clone(),
        not_run: false,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A prepared set that records which of its tools were run.
    fn set(names: &[&str]) -> (PreparedTools, Arc<Mutex<Vec<String>>>) {
        let declarations: Arc<Vec<RealtimeFunctionTool>> = Arc::new(
            names
                .iter()
                .map(|name| RealtimeFunctionTool {
                    name: name.to_string(),
                    description: name.to_string(),
                    parameters: json!({}),
                })
                .collect(),
        );
        let ran = Arc::new(Mutex::new(Vec::new()));
        let record = ran.clone();
        let prepared = PreparedTools {
            declarations: Arc::new(move || declarations.clone()),
            count: names.len(),
            execute: Arc::new(move |name: String, _arguments: String, _channel| {
                record.lock().push(name.clone());
                async move { ToolRun::succeeded(name) }.boxed()
            }),
            catalog: None,
        };
        (prepared, ran)
    }

    #[tokio::test]
    async fn says_when_the_first_tool_starts_and_when_the_last_one_ends() {
        let (first, second) = (
            Arc::new(tokio::sync::Notify::new()),
            Arc::new(tokio::sync::Notify::new()),
        );
        let (base, _) = set(&[]);
        let holds = [first.clone(), second.clone()];
        let base = PreparedTools {
            execute: Arc::new(move |name: String, _arguments: String, _channel| {
                let hold = holds[usize::from(name == "second")].clone();
                async move {
                    hold.notified().await;
                    ToolRun::succeeded(name)
                }
                .boxed()
            }),
            ..base
        };
        let told = Arc::new(Mutex::new(Vec::new()));
        let record = told.clone();
        let tools = with_working(base, Arc::new(move |working| record.lock().push(working)));
        let run = |name: &'static str| {
            let tools = tools.clone();
            tokio::spawn(async move { tools.execute(name, "{}", None).await })
        };
        let (a, b) = (run("first"), run("second"));
        tokio::task::yield_now().await;
        first.notify_one();
        a.await.unwrap();
        assert_eq!(*told.lock(), [true]);
        // A run that is given up ends as well.
        b.abort();
        assert!(b.await.unwrap_err().is_cancelled());
        assert_eq!(*told.lock(), [true, false]);
    }

    fn names(tools: &PreparedTools) -> Vec<String> {
        tools
            .declarations()
            .iter()
            .map(|d| d.name.clone())
            .collect()
    }

    const COMPUTER_NAMES: [&str; 4] = [
        "computer_browse",
        "computer_screen",
        "computer_click",
        "computer_instruct",
    ];

    fn with_meeting_tools(first: &str) -> Vec<&str> {
        std::iter::once(first)
            .chain(MEETING_TOOL_NAMES.iter().copied())
            .collect()
    }

    #[tokio::test]
    async fn omits_call_specific_tools_and_refuses_to_execute_them() {
        let (base, ran) = set(&with_meeting_tools("memory_search"));
        let tools = prepare_voice_chat_tools(base, None, None);
        assert_eq!(names(&tools), vec!["memory_search"]);
        assert_eq!(tools.count, 1);
        let refused = tools.execute(MEETING_TOOL_NAMES[0], "{}", None).await;
        assert!(
            refused.output.contains("Unknown tool"),
            "{}",
            refused.output
        );
        assert!(!refused.success);
        assert!(ran.lock().is_empty());
    }

    #[tokio::test]
    async fn follows_the_base_declarations_when_a_load_adds_to_them() {
        let current = Arc::new(Mutex::new(Arc::new(vec![RealtimeFunctionTool {
            name: "memory_search".into(),
            description: String::new(),
            parameters: json!({}),
        }])));
        let source = current.clone();
        let base = PreparedTools {
            declarations: Arc::new(move || source.lock().clone()),
            count: 2,
            execute: Arc::new(|_name: String, _arguments: String, _channel| {
                async { ToolRun::default() }.boxed()
            }),
            catalog: None,
        };
        let (computer, _) = set(&["computer_screen"]);
        let tools = prepare_voice_chat_tools(base, Some(computer), None);
        let before = tools.declarations();
        assert!(Arc::ptr_eq(&tools.declarations(), &before));
        // The base counts its deferred tool, as the meeting path does.
        assert_eq!(tools.count, 3);

        {
            let mut declarations = current.lock();
            let mut next = declarations.as_ref().clone();
            next.push(RealtimeFunctionTool {
                name: "gh__create_issue".into(),
                description: String::new(),
                parameters: json!({}),
            });
            *declarations = Arc::new(next);
        }

        assert!(!Arc::ptr_eq(&tools.declarations(), &before));
        assert_eq!(
            names(&tools),
            vec!["memory_search", "gh__create_issue", "computer_screen"]
        );
    }

    #[tokio::test]
    async fn adds_the_computer_declarations_after_the_agents_own() {
        let (base, _) = set(&with_meeting_tools("memory_search"));
        let (computer, _) = set(&COMPUTER_NAMES);
        let tools = prepare_voice_chat_tools(base, Some(computer), None);
        let mut expected = vec!["memory_search".to_string()];
        expected.extend(COMPUTER_NAMES.iter().map(|n| n.to_string()));
        assert_eq!(names(&tools), expected);
    }

    #[tokio::test]
    async fn routes_each_computer_declaration_to_the_computer_executor() {
        let (base, base_ran) = set(&with_meeting_tools("memory_search"));
        let (computer, computer_ran) = set(&COMPUTER_NAMES);
        let tools = prepare_voice_chat_tools(base, Some(computer), None);
        tools.execute("memory_search", "{}", None).await;
        for name in COMPUTER_NAMES {
            tools.execute(name, "{}", None).await;
        }
        assert_eq!(*base_ran.lock(), vec!["memory_search"]);
        assert_eq!(*computer_ran.lock(), COMPUTER_NAMES.to_vec());
    }

    #[tokio::test]
    async fn keeps_unrelated_tools_whose_names_start_with_computer() {
        let (base, ran) = set(&["computer_inventory"]);
        let tools = prepare_voice_chat_tools(base, None, None);
        assert_eq!(names(&tools), vec!["computer_inventory"]);
        tools.execute("computer_inventory", "{}", None).await;
        assert_eq!(*ran.lock(), vec!["computer_inventory"]);
    }

    #[tokio::test]
    async fn declares_a_duplicate_name_once_and_uses_its_replacement_executor() {
        let (base, base_ran) = set(&["computer_browse"]);
        let (computer, computer_ran) = set(&["computer_browse"]);
        let tools = prepare_voice_chat_tools(base, Some(computer), None);
        assert_eq!(names(&tools), vec!["computer_browse"]);
        tools.execute("computer_browse", "{}", None).await;
        assert!(base_ran.lock().is_empty());
        assert_eq!(*computer_ran.lock(), vec!["computer_browse"]);
    }

    fn recorder() -> (CallRecorder, Arc<Mutex<Vec<ToolCallRecord>>>) {
        let records = Arc::new(Mutex::new(Vec::new()));
        let into = records.clone();
        (Arc::new(move |record| into.lock().push(record)), records)
    }

    #[tokio::test]
    async fn records_each_call_as_a_chat_turn_stores_it() {
        let (base, _) = set(&["memory_search"]);
        let (computer, _) = set(&["computer_screen"]);
        let (record, records) = recorder();
        let tools = prepare_voice_chat_tools(base, Some(computer), Some(record));
        tools
            .execute("memory_search", r#"{ "query": "release" }"#, None)
            .await;
        tools.execute("computer_screen", "", None).await;
        let records = records.lock();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].tool, "memory_search");
        assert_eq!(records[0].input, r#"{"query":"release"}"#);
        assert_eq!(records[0].output, "memory_search");
        assert!(records[0].success && records[0].rendered);
        assert_eq!(records[1].tool, "computer_screen");
        assert_eq!(records[1].input, "{}");
    }

    #[tokio::test]
    async fn records_a_failure_with_its_error_and_no_rendered_mark() {
        let base = PreparedTools {
            declarations: Arc::new(|| Arc::new(Vec::new())),
            count: 1,
            execute: Arc::new(|_name: String, _arguments: String, _channel| {
                async { ToolRun::failed("no such page") }.boxed()
            }),
            catalog: None,
        };
        let (record, records) = recorder();
        let tools = prepare_voice_chat_tools(base, None, Some(record));
        tools.execute("web_fetch", "{}", None).await;
        let records = records.lock();
        assert_eq!(records[0].output, r#"{"error":"no such page"}"#);
        assert!(!records[0].success && !records[0].rendered);
    }

    #[tokio::test]
    async fn records_a_tool_load_and_a_refused_call() {
        let (base, _) = set(&with_meeting_tools("load_tools"));
        let (record, records) = recorder();
        let tools = prepare_voice_chat_tools(base, None, Some(record));
        tools.execute("load_tools", "{}", None).await;
        tools.execute(MEETING_TOOL_NAMES[0], "{}", None).await;
        let records = records.lock();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].tool, "load_tools");
        assert!(!records[1].success);
    }
}
