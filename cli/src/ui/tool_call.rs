//! A tool call as the person reads it: one row with a verb, what it acted on and
//! a one-line result, and on Ctrl+O the command and its output as text.

use serde_json::Value;

use crate::term::style::Style;
use crate::term::text::{self, Line, Span, js_len, js_slice_to, str_width};
use crate::term::theme;

/// A stored tool call: `{ tool, input, output, success, truncated }`.
pub struct ToolCall {
    pub tool: String,
    input: Value,
    output: Value,
    pub success: bool,
    truncated: Option<(String, String)>,
}

/// The kept and total characters of output the runtime cut.
fn truncation(call: &Value) -> Option<(String, String)> {
    let t = call.get("truncated").filter(|t| t.is_object())?;
    let field = |k: &str| t.get(k).map(plain_string).unwrap_or_default();
    Some((field("keptChars"), field("totalChars")))
}

/// `value` as text: a string as it is, anything else as compact JSON.
fn plain_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Number(n) => n
            .as_f64()
            .map(crate::util::js_number)
            .unwrap_or_else(|| n.to_string()),
        other => other.to_string(),
    }
}

/// A JSON object stored as its text, as the runtime stores a call's input and a
/// shell call's output, read back as the object. Other text stays text.
fn unwrap_json(value: Option<&Value>) -> Value {
    let raw = value.cloned().unwrap_or(Value::Null);
    match &raw {
        Value::String(s) if s.trim_start().starts_with('{') => {
            serde_json::from_str(s).unwrap_or(raw)
        }
        _ => raw,
    }
}

impl ToolCall {
    pub fn parse(call: &Value) -> Option<ToolCall> {
        let o = call.as_object()?;
        let tool = o.get("tool").map(plain_string)?;
        let input = unwrap_json(Some(o.get("input")?));
        let output = unwrap_json(o.get("output"));
        let success = match o.get("success") {
            Some(Value::Bool(b)) => *b,
            Some(Value::Null) | None => false,
            Some(Value::Number(n)) => n.as_f64() != Some(0.0),
            Some(Value::String(s)) => !s.is_empty(),
            Some(_) => true,
        };
        let exit_ok = output
            .get("exitCode")
            .and_then(Value::as_f64)
            .is_none_or(|code| code == 0.0);
        Some(ToolCall {
            tool,
            input,
            output,
            success: success && exit_ok,
            truncated: truncation(call),
        })
    }

    fn arg(&self, keys: &[&str]) -> Option<String> {
        keys.iter()
            .find_map(|k| self.input.get(*k).filter(|v| !v.is_null()))
            .map(plain_string)
    }

    /// The first string the input holds, for a tool this file does not name.
    fn first_string(&self) -> Option<String> {
        match &self.input {
            Value::Object(o) => o.values().find_map(|v| v.as_str().map(str::to_string)),
            Value::String(s) => Some(s.clone()),
            _ => None,
        }
    }

    /// The verb and what the call acted on: `Ran` and the command.
    pub fn headline(&self) -> (String, String) {
        let pick = |verb: &str, keys: &[&str]| {
            (
                verb.to_string(),
                self.arg(keys)
                    .or_else(|| self.first_string())
                    .unwrap_or_default(),
            )
        };
        let (verb, what) = match self.tool.as_str() {
            "shell_exec" | "shell_spawn" => pick("Ran", &["command"]),
            "shell_read_file" => pick("Read", &["path", "file"]),
            "shell_write_file" => pick("Wrote", &["path", "file"]),
            "shell_edit_file" => pick("Edited", &["path", "file"]),
            "shell_kill" => pick("Stopped", &["id", "pid"]),
            "monitor" => pick("Watching", &["command"]),
            "ask_questions" => ("Asked".to_string(), "questions".to_string()),
            "ui_reference" => ("Read".to_string(), "the UI reference".to_string()),
            "list_scheduled_tasks" => ("Listed".to_string(), "scheduled tasks".to_string()),
            "update_scheduled_task" => pick("Updated task", &["name", "id"]),
            "create_goal" => pick("Set goal", &["objective"]),
            "get_goal" => ("Checked".to_string(), "the goal".to_string()),
            "web_fetch" => {
                let (verb, url) = pick("Fetched", &["url"]);
                let bare = url
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .to_string();
                (verb, bare)
            }
            "web_search" => pick("Searched", &["query"]),
            "memory_search" => pick("Recalled", &["query"]),
            "memory_write" => pick("Remembered", &["key", "content"]),
            "memory_delete" => pick("Forgot", &["key", "id"]),
            "schedule_task" => pick("Scheduled", &["name", "instruction"]),
            "delete_scheduled_task" => pick("Deleted task", &["name", "id"]),
            "send_message" => pick("Sent", &["target", "to", "message"]),
            "share_file" => pick("Shared", &["path", "filename"]),
            "coding_agent" => pick("Delegated", &["task", "prompt"]),
            "skill" => pick("Used skill", &["name", "skill"]),
            "show_ui" => ("Showed".to_string(), "a UI".to_string()),
            "update_settings" => pick("Updated settings", &[]),
            "load_tools" => pick("Loaded tools", &["names", "query"]),
            name if name.starts_with("computer") => {
                pick("Computer", &["action", "instruction", "url"])
            }
            name => match name.split_once("__") {
                // A plugin or MCP tool, `<server>__<tool>`.
                Some((server, tool)) => {
                    let tool = tool.rsplit("__").next().unwrap_or(tool);
                    (
                        format!("{server} · {tool}"),
                        self.first_string().unwrap_or_default(),
                    )
                }
                None => (name.to_string(), self.first_string().unwrap_or_default()),
            },
        };
        let first = what.lines().next().unwrap_or("").trim().to_string();
        let more = what.trim().lines().count() > 1;
        (verb, if more { format!("{first} …") } else { first })
    }

    fn stdout(&self) -> Option<String> {
        self.output.get("stdout").map(plain_string)
    }

    fn stderr(&self) -> String {
        self.output
            .get("stderr")
            .map(plain_string)
            .unwrap_or_default()
    }

    fn exit_code(&self) -> Option<String> {
        self.output.get("exitCode").map(plain_string)
    }

    /// One line on how the call ended: `exit 0 · 17 lines`, or its output's first line.
    pub fn result(&self) -> String {
        // These tools answer the model, not the person; what they did shows elsewhere.
        if self.success
            && matches!(
                self.tool.as_str(),
                "show_ui" | "ui_reference" | "ask_questions"
            )
        {
            return String::new();
        }
        let mut parts = Vec::new();
        if let Some(code) = self.exit_code() {
            parts.push(format!("exit {code}"));
            let lines = self.stdout().map_or(0, |s| s.lines().count());
            parts.push(count(lines, "line"));
        } else {
            let text = match &self.output {
                Value::String(s) => s.clone(),
                Value::Object(o) => o
                    .values()
                    .find_map(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
            match lines.len() {
                0 => {}
                // A bare id, such as a stored memory's, tells the person nothing.
                1 if uuid::Uuid::parse_str(lines[0].trim()).is_ok() => {}
                1 => parts.push(lines[0].trim().to_string()),
                n => parts.push(count(n, "line")),
            }
        }
        if let Some((kept, total)) = &self.truncated {
            parts.push(format!("cut to {kept} of {total} chars"));
        }
        parts.join(" · ")
    }

    /// The call in full at `width`: the command or the input, the whole output and
    /// how it ended. Each row wraps under its own lead, so the terminal never wraps one.
    pub fn detail(&self, width: usize) -> Vec<Line> {
        let gutter = || Span::new("│ ", theme::faint());
        let mut out = Vec::new();
        if self.tool == "shell_exec"
            && let Some(command) = self.arg(&["command"])
        {
            for (i, line) in command.lines().enumerate() {
                let lead = if i == 0 { "$ " } else { "  " };
                out.extend(hang(
                    Span::new(lead, theme::accent().bold()),
                    Span::plain("  "),
                    vec![Span::new(line.to_string(), Style::new().bold())],
                    width,
                ));
            }
        } else if let Value::Object(o) = &self.input {
            for (key, value) in o {
                let text = plain_string(value);
                let first = text.lines().next().unwrap_or("").to_string();
                let more = if text.lines().count() > 1 { " …" } else { "" };
                out.extend(hang(
                    Span::new(format!("{key}: "), theme::dim()),
                    Span::plain("  "),
                    vec![Span::plain(format!("{}{more}", cap(&first, 400)))],
                    width,
                ));
            }
        }
        let body: Vec<(String, Style)> = if self.exit_code().is_some() {
            let stdout = self.stdout().unwrap_or_default();
            // Output that holds a unified diff gets its lines coloured.
            let diff = stdout.lines().any(|l| l.starts_with("@@ "));
            let mut lines: Vec<(String, Style)> = stdout
                .lines()
                .map(|l| {
                    let style = match l.as_bytes().first() {
                        _ if !diff => Style::new(),
                        _ if l.starts_with("+++") || l.starts_with("---") => Style::new().bold(),
                        Some(b'+') => theme::ok(),
                        Some(b'-') => theme::err(),
                        _ if l.starts_with("@@") => theme::info(),
                        _ => Style::new(),
                    };
                    (l.to_string(), style)
                })
                .collect();
            lines.extend(self.stderr().lines().map(|l| (l.to_string(), theme::err())));
            lines
        } else {
            let text = match &self.output {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => serde_json::to_string_pretty(other).unwrap_or_default(),
            };
            text.lines()
                .map(|l| (l.to_string(), Style::new()))
                .collect()
        };
        // The runtime stores a call's output already capped, so all of it is shown.
        for (text, style) in &body {
            out.extend(hang(
                gutter(),
                gutter(),
                vec![Span::new(cap(text, 2000), *style)],
                width,
            ));
        }
        let result = self.result();
        if !result.is_empty() {
            let style = if self.success {
                theme::ok()
            } else {
                theme::err()
            };
            let (head, tail) = result.split_once(" · ").unwrap_or((&result, ""));
            let mut spans = vec![Span::new(head.to_string(), style)];
            if !tail.is_empty() {
                spans.push(Span::new(format!(" · {tail}"), theme::dim()));
            }
            out.extend(hang(
                Span::new("⎿ ", theme::faint()),
                Span::plain("  "),
                spans,
                width,
            ));
        }
        out
    }
}

/// `spans` wrapped to `width` after `lead`, each later row after `rest`.
fn hang(lead: Span, rest: Span, spans: Vec<Span>, width: usize) -> Vec<Line> {
    text::hang(&Line::from_spans(spans), vec![lead], vec![rest], width)
}

/// `n unit`, with an s when `n` is not one.
pub fn count(n: usize, unit: &str) -> String {
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

fn cap(s: &str, max: usize) -> String {
    if js_len(s) <= max {
        return s.to_string();
    }
    format!("{}…", js_slice_to(s, max))
}

/// `text` cut with an ellipsis to fit `width` columns, its tabs expanded to the
/// 8-column stops the terminal would move them to.
pub fn fit(text: &str, width: usize) -> String {
    let expanded;
    let text = if text.contains('\t') {
        expanded = text::expand_tabs(&Line::plain(text))
            .spans
            .into_iter()
            .map(|s| s.text)
            .collect::<String>();
        expanded.as_str()
    } else {
        text
    };
    if str_width(text) <= width {
        return text.to_string();
    }
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in text.chars() {
        let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        used += w;
        out.push(ch);
    }
    out.push('…');
    out
}

/// The row of one call: `✓ Ran  python3 fib.py`, and under it `⎿ exit 0 · 17 lines`.
pub fn call_rows(call: &ToolCall, width: usize) -> Vec<Line> {
    let (mark, mark_style) = if call.success {
        ("✓", theme::ok())
    } else {
        ("✗", theme::err())
    };
    let (verb, what) = call.headline();
    let room = width.saturating_sub(str_width(&verb) + 4);
    let mut first = Line::from_spans(vec![
        Span::new(mark, mark_style),
        Span::new(format!(" {verb}"), Style::new().bold()),
    ]);
    if !what.is_empty() {
        first.push(Span::plain("  "));
        first.push(Span::new(fit(&what, room), theme::dim()));
    }
    let mut out = vec![first];
    let result = call.result();
    if !result.is_empty() {
        out.push(Line::from_spans(vec![
            Span::plain("  "),
            Span::new("⎿ ", theme::faint()),
            Span::new(fit(&result, width.saturating_sub(4)), theme::dim()),
        ]));
    }
    out
}

/// The calls a message holds, in order, when its `toolCalls` is a list of calls.
pub fn parse_calls(tool_calls: &Value) -> Vec<ToolCall> {
    tool_calls
        .as_array()
        .map(|a| a.iter().filter_map(ToolCall::parse).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shell(command: &str, stdout: &str, code: i64) -> Value {
        json!({
            "tool": "shell_exec",
            "input": { "command": command },
            "output": json!({ "stdout": stdout, "stderr": "", "exitCode": code }).to_string(),
            "success": true,
        })
    }

    #[test]
    fn a_shell_call_reads_as_the_command_and_its_exit() {
        let v = shell("python3 fib.py", "0\n1\n1\n", 0);
        let call = ToolCall::parse(&v).unwrap();
        assert_eq!(call.headline(), ("Ran".into(), "python3 fib.py".into()));
        assert_eq!(call.result(), "exit 0 · 3 lines");
        assert!(call.success);
    }

    #[test]
    fn a_nonzero_exit_is_a_failure() {
        let v = shell("false", "", 1);
        assert!(!ToolCall::parse(&v).unwrap().success);
    }

    #[test]
    fn a_multiline_command_shows_its_first_line() {
        let v = shell("cat <<'EOF'\nx\nEOF", "x", 0);
        assert_eq!(ToolCall::parse(&v).unwrap().headline().1, "cat <<'EOF' …");
    }

    #[test]
    fn a_question_card_call_hides_its_message_to_the_model() {
        let output = json!({ "message": "The questions are posted. End this turn now and write nothing else. The answers arrive as the user's next message." });
        let v = json!({"tool":"ask_questions","input":{"intro":"Two decisions."},"output":output.to_string(),"success":true});
        let call = ToolCall::parse(&v).unwrap();
        assert_eq!(call.headline(), ("Asked".into(), "questions".into()));
        assert_eq!(call.result(), "");
    }

    #[test]
    fn a_plugin_tool_names_its_server_and_tool() {
        let v = json!({"tool":"linear__create_issue","input":{"title":"Rate feed"},"output":"PAY-12","success":true});
        let call = ToolCall::parse(&v).unwrap();
        assert_eq!(
            call.headline(),
            ("linear · create_issue".into(), "Rate feed".into())
        );
        assert_eq!(call.result(), "PAY-12");
    }

    #[test]
    fn the_detail_shows_the_command_and_all_of_the_output() {
        let stdout: String = (1..=30).map(|n| format!("line {n}\n")).collect();
        let v = shell("seq 30", &stdout, 0);
        let text: Vec<String> = ToolCall::parse(&v)
            .unwrap()
            .detail(60)
            .iter()
            .map(Line::text)
            .collect();
        assert_eq!(text[0], "$ seq 30");
        assert_eq!(text[1], "│ line 1");
        assert_eq!(text[15], "│ line 15");
        assert_eq!(text.len(), 32, "{text:?}");
        assert_eq!(text[text.len() - 2], "│ line 30");
        assert_eq!(text[text.len() - 1], "⎿ exit 0 · 30 lines");
    }

    #[test]
    fn a_long_output_line_wraps_under_its_gutter() {
        let v = shell("cat log", &"word ".repeat(30), 0);
        let rows = ToolCall::parse(&v).unwrap().detail(40);
        assert!(rows.iter().all(|l| l.width() <= 40));
        let text: Vec<String> = rows.iter().map(Line::text).collect();
        assert!(
            text[1].starts_with("│ word") && text[2].starts_with("│ word"),
            "{text:?}"
        );
    }

    #[test]
    fn fits_text_with_an_ellipsis() {
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("abc", 4), "abc");
        assert_eq!(fit("abc", 0), "");
        assert_eq!(fit("a\tb", 20), "a       b");
        assert_eq!(fit("a\tbcdef", 6), "a    …");
    }
}
