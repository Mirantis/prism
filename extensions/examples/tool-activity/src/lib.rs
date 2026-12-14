//! A web UI page with the tool calls the agent makes. The tool policy records
//! each call before it runs and refreshes the page, so an open page follows the
//! agent as it works. The page's Reset button clears the record.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use prism_extension::tool_policy::{Decision, PromptSource, ToolCall};
use prism_extension::{Error, ErrorCode, Extension, PageSpec, log, pages, store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const PAGE: &str = "activity";

const PAGES: &[PageSpec] = &[PageSpec {
    name: PAGE,
    title: "Tool activity",
    refresh_seconds: None,
}];

/// One store key per call, so two calls checked at the same time never write
/// the same key. The key holds the time in nanoseconds, so the keys sort in the
/// order of the calls.
const CALL_PREFIX: &str = "call:";

/// The most calls the store keeps. A new call removes the oldest past it.
const MAX_CALLS: usize = 500;

/// The calls the page lists, newest first.
const RECENT_CALLS: usize = 10;

/// The tools the chart shows, the most called first.
const CHART_TOOLS: usize = 8;

/// The element id of the page's Reset button.
const RESET: &str = "reset";

const EMPTY_TEXT: &str = "No tool calls yet. This page updates as the agent works.";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Call {
    tool: String,
    /// Who asked for the turn: `Person`, `Agent` or `Task`.
    source: String,
    /// Seconds since the Unix epoch.
    at: u64,
}

struct ToolActivity;

impl Extension for ToolActivity {
    fn check_tool_call(call: ToolCall) -> Decision {
        record(&call);
        Decision::Pass
    }

    fn render_page(page: String) -> Result<String, Error> {
        if page != PAGE {
            return Err(unknown_page(&page));
        }
        Ok(page_ui(&load()).to_string())
    }

    fn press_page(page: String, element_id: String) -> Result<(), Error> {
        if page != PAGE {
            return Err(unknown_page(&page));
        }
        if element_id != RESET {
            return Err(Error::new(
                ErrorCode::InvalidInput,
                format!("unknown button: {element_id}"),
            ));
        }
        for key in store::keys(CALL_PREFIX) {
            store::delete(&key);
        }
        Ok(())
    }
}

fn unknown_page(page: &str) -> Error {
    Error::new(ErrorCode::InvalidInput, format!("unknown page: {page}"))
}

/// Stores `call`, removes the oldest calls past [`MAX_CALLS`], and refreshes
/// the page. A failure is logged: the call itself goes ahead.
fn record(call: &ToolCall) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let entry = Call {
        tool: call.tool.clone(),
        source: source_label(call.source).into(),
        at: now.as_secs(),
    };
    let key = format!("{CALL_PREFIX}{:020}:{}", now.as_nanos(), call.tool);
    let value = serde_json::to_vec(&entry).expect("a call serializes");
    if let Err(err) = store::set(&key, &value) {
        log::warn(&format!("the call was not recorded: {err}"));
        return;
    }
    let keys = store::keys(CALL_PREFIX);
    for old in &keys[..keys.len().saturating_sub(MAX_CALLS)] {
        store::delete(old);
    }
    if let Err(err) = pages::refresh(PAGE) {
        log::warn(&format!("the page was not refreshed: {}", err.message));
    }
}

fn source_label(source: PromptSource) -> &'static str {
    match source {
        PromptSource::Person => "Person",
        PromptSource::Agent => "Agent",
        PromptSource::Task => "Task",
    }
}

/// The stored calls, oldest first.
fn load() -> Vec<Call> {
    store::keys(CALL_PREFIX)
        .iter()
        .filter_map(|key| store::get(key))
        .filter_map(|value| serde_json::from_slice(&value).ok())
        .collect()
}

/// `HH:MM:SS UTC` of `at`, seconds since the Unix epoch.
fn time_of_day(at: u64) -> String {
    let seconds = at % 86_400;
    format!(
        "{:02}:{:02}:{:02} UTC",
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60
    )
}

/// The tools by their number of calls, the most called first, then by name.
fn counts(calls: &[Call]) -> Vec<(&str, usize)> {
    let mut by_tool: BTreeMap<&str, usize> = BTreeMap::new();
    for call in calls {
        *by_tool.entry(call.tool.as_str()).or_default() += 1;
    }
    let mut counts: Vec<(&str, usize)> = by_tool.into_iter().collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    counts
}

/// The page: a summary, a chart of the calls per tool, the latest calls and
/// the Reset button. Without calls, one line that says so.
fn page_ui(calls: &[Call]) -> Value {
    let Some(last) = calls.last() else {
        return json!({
            "root": "page",
            "elements": {
                "page": { "type": "Card", "children": ["empty"] },
                "empty": { "type": "Text", "props": { "text": EMPTY_TEXT } },
            },
        });
    };
    let counts = counts(calls);
    let charted = &counts[..counts.len().min(CHART_TOOLS)];
    let rows: Vec<[String; 3]> = calls
        .iter()
        .rev()
        .take(RECENT_CALLS)
        .map(|call| [time_of_day(call.at), call.tool.clone(), call.source.clone()])
        .collect();
    json!({
        "root": "page",
        "elements": {
            "page": {
                "type": "Card",
                "children": ["summary", "chart", "recent-heading", "recent", "actions"],
            },
            "summary": {
                "type": "Fields",
                "props": {
                    "fields": [
                        { "label": "Tool calls", "value": calls.len().to_string() },
                        { "label": "Tools used", "value": counts.len().to_string() },
                        { "label": "Last call", "value": time_of_day(last.at) },
                    ],
                },
            },
            "chart": {
                "type": "Chart",
                "props": {
                    "kind": "bar",
                    "title": "Calls per tool",
                    "categories": charted.iter().map(|(tool, _)| *tool).collect::<Vec<_>>(),
                    "series": [{
                        "name": "Calls",
                        "values": charted.iter().map(|(_, count)| *count).collect::<Vec<_>>(),
                    }],
                },
            },
            "recent-heading": { "type": "Heading", "props": { "text": "Latest calls" } },
            "recent": {
                "type": "Table",
                "props": { "columns": ["Time", "Tool", "Asked by"], "rows": rows },
            },
            "actions": { "type": "Actions", "children": [RESET] },
            RESET: { "type": "Button", "props": { "label": "Reset", "style": "danger" } },
        },
    })
}

prism_extension::export!(
    ToolActivity,
    name = "Tool activity",
    tool_policy = true,
    pages = PAGES,
);

#[cfg(test)]
mod tests {
    use super::*;

    fn call(tool: &str, at: u64) -> Call {
        Call {
            tool: tool.into(),
            source: "Person".into(),
            at,
        }
    }

    #[test]
    fn says_so_when_there_are_no_calls() {
        let ui = page_ui(&[]);
        assert_eq!(ui["elements"]["empty"]["props"]["text"], EMPTY_TEXT);
    }

    #[test]
    fn charts_the_tools_by_their_calls_and_lists_the_newest_call_first() {
        let calls = [
            call("web_fetch", 3_600),
            call("shell_exec", 3_601),
            call("shell_exec", 3_662),
        ];
        let ui = page_ui(&calls);
        let chart = &ui["elements"]["chart"]["props"];
        assert_eq!(chart["categories"], json!(["shell_exec", "web_fetch"]));
        assert_eq!(chart["series"][0]["values"], json!([2, 1]));
        let rows = &ui["elements"]["recent"]["props"]["rows"];
        assert_eq!(rows[0], json!(["01:01:02 UTC", "shell_exec", "Person"]));
        assert_eq!(rows.as_array().unwrap().len(), 3);
        assert_eq!(
            ui["elements"]["summary"]["props"]["fields"][0]["value"],
            "3"
        );
    }

    #[test]
    fn lists_only_the_latest_calls() {
        let calls: Vec<Call> = (0..15).map(|at| call("skill", at)).collect();
        let ui = page_ui(&calls);
        let rows = ui["elements"]["recent"]["props"]["rows"]
            .as_array()
            .unwrap();
        assert_eq!(rows.len(), RECENT_CALLS);
        assert_eq!(rows[0][0], "00:00:14 UTC");
    }
}
