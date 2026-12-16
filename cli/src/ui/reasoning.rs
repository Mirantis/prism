//! The model's thinking on an agent message: one `✻ Thinking` row for its `reasoning`
//! blocks, and with Ctrl+O the text of each under it.

use crate::protocol::TuiMessage;
use crate::term::text::{Line, Span, hang};
use crate::term::theme;

/// The text of each `reasoning` block of the message, in order.
pub fn texts(message: &TuiMessage) -> Vec<&str> {
    message
        .blocks
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| block["type"] == "reasoning")
        .filter_map(|block| block["text"].as_str())
        .filter(|text| !text.trim().is_empty())
        .collect()
}

/// Whether the message holds thinking that Ctrl+O shows.
pub fn has_thinking(message: &TuiMessage) -> bool {
    !texts(message).is_empty()
}

/// The rows of the message's thinking at `width`: one label, and when `expanded` the
/// text of each step in turn, verbatim in the dim colour, two columns in.
pub fn rows(message: &TuiMessage, expanded: bool, width: usize) -> Vec<Line> {
    let texts = texts(message);
    if texts.is_empty() {
        return Vec::new();
    }
    let label = match texts.len() {
        1 => "✻ Thinking".to_string(),
        steps => format!("✻ Thinking · {steps} steps"),
    };
    let mut out = vec![Line::styled(label, theme::faint().italic())];
    if !expanded {
        return out;
    }
    let indent = || vec![Span::plain("  ")];
    for (i, text) in texts.into_iter().enumerate() {
        if i > 0 {
            out.push(Line::new());
        }
        for line in text.trim().lines() {
            let line = Line::styled(line, theme::dim());
            out.extend(hang(&line, indent(), indent(), width));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn message(blocks: Value) -> TuiMessage {
        crate::protocol::coerce_message(
            &json!({"id":"m1","role":"AGENT","content":"Done.","blocks":blocks}),
        )
        .unwrap()
    }

    fn texts_of(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.text().trim_end().to_string())
            .collect()
    }

    #[test]
    fn the_thinking_of_a_message_is_one_label() {
        let m = message(json!([
            {"type":"question_card","id":"q"},
            {"type":"reasoning","text":"Check CI first."},
            {"type":"reasoning","text":"   "},
        ]));
        assert!(has_thinking(&m));
        let lines = rows(&m, false, 40);
        assert_eq!(texts_of(&lines), ["✻ Thinking"]);
    }

    #[test]
    fn expanded_thinking_shows_each_step_in_turn_under_one_label() {
        let m = message(json!([
            {"type":"reasoning","text":"Check CI first."},
            {"type":"reasoning","text":"Then deploy."},
        ]));
        assert_eq!(texts_of(&rows(&m, false, 40)), ["✻ Thinking · 2 steps"]);
        assert_eq!(
            texts_of(&rows(&m, true, 40)),
            [
                "✻ Thinking · 2 steps",
                "  Check CI first.",
                "",
                "  Then deploy."
            ]
        );
    }

    #[test]
    fn expanded_thinking_shows_its_text_verbatim_with_paragraph_breaks() {
        let m = message(json!([
            {"type":"reasoning","text":"13*17 = 221 … 221 = 13*17\n\nSo it is not prime."},
        ]));
        assert_eq!(
            texts_of(&rows(&m, true, 40)),
            [
                "✻ Thinking",
                "  13*17 = 221 … 221 = 13*17",
                "",
                "  So it is not prime."
            ]
        );
    }

    #[test]
    fn expanded_thinking_wraps_under_its_indent() {
        let m = message(json!([{"type":"reasoning","text":"one two three four"}]));
        assert_eq!(
            texts_of(&rows(&m, true, 12)),
            ["✻ Thinking", "  one two", "  three four"]
        );
    }

    #[test]
    fn a_message_without_reasoning_has_no_rows() {
        let m = message(Value::Null);
        assert!(!has_thinking(&m));
        assert!(rows(&m, true, 40).is_empty());
    }
}
