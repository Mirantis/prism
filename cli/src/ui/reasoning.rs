//! The model's thinking on an agent message: one `✻ Thinking` row for its `reasoning`
//! blocks, and with Ctrl+O the text of each under it.

use super::render_cache::MarkdownCache;
use crate::protocol::TuiMessage;
use crate::term::text::{Line, Span};
use crate::term::theme::{self, theme};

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
/// text of each step in turn as Markdown in the dim colour, two columns in.
pub fn rows(
    message: &TuiMessage,
    expanded: bool,
    markdown: &MarkdownCache,
    width: usize,
) -> Vec<Line> {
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
    for (i, text) in texts.into_iter().enumerate() {
        if i > 0 {
            out.push(Line::new());
        }
        let key = format!("{}#reasoning-{i}", message.id);
        for line in markdown.lines(&key, text, width.saturating_sub(2)).iter() {
            let mut row = Line::plain("  ");
            for span in &line.spans {
                let mut style = span.style;
                style.fg = style.fg.or(Some(theme().dim));
                row.push(Span::new(span.text.clone(), style));
            }
            out.push(row);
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
        let lines = rows(&m, false, &MarkdownCache::default(), 40);
        assert_eq!(texts_of(&lines), ["✻ Thinking"]);
    }

    #[test]
    fn expanded_thinking_shows_each_step_in_turn_under_one_label() {
        let m = message(json!([
            {"type":"reasoning","text":"Check **CI** first."},
            {"type":"reasoning","text":"Then deploy."},
        ]));
        let markdown = MarkdownCache::default();
        assert_eq!(
            texts_of(&rows(&m, false, &markdown, 40)),
            ["✻ Thinking · 2 steps"]
        );
        assert_eq!(
            texts_of(&rows(&m, true, &markdown, 40)),
            [
                "✻ Thinking · 2 steps",
                "  Check CI first.",
                "",
                "  Then deploy."
            ]
        );
    }

    #[test]
    fn a_message_without_reasoning_has_no_rows() {
        let m = message(Value::Null);
        assert!(!has_thinking(&m));
        assert!(rows(&m, true, &MarkdownCache::default(), 40).is_empty());
    }
}
