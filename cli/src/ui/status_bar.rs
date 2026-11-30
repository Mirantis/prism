//! The footer under the composer: on the left the keys that matter now, on the
//! right the model, the share of its context window in use, what the agent runs
//! on its own (scheduled tasks, a goal) and an available update. A
//! connection error takes the right side until it clears.

use std::sync::LazyLock;

use regex::Regex;

use crate::term::style::{Color, Style};
use crate::term::text::{Line, Span, str_width};
use crate::term::theme::{self, theme};
use crate::util::js_number;

/// A Claude model id as a short name: `claude-opus-4-7` reads "Opus 4.7". Any
/// other id shows as it is.
pub fn prettify_model_id(id: &str) -> String {
    static MODEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"claude-(opus|sonnet|haiku)-(\d+)(?:-(\d{1,2})(-|$))?").unwrap()
    });
    let Some(caps) = MODEL.captures(id) else {
        return id.to_string();
    };
    let family = &caps[1];
    let titled = format!("{}{}", family[..1].to_uppercase(), &family[1..]);
    match caps.get(3) {
        Some(minor) => format!("{titled} {}.{}", &caps[2], minor.as_str()),
        None => format!("{titled} {}", &caps[2]),
    }
}

/// Green while there is room, yellow past 80% used, red past 90%.
pub fn context_color(used_percent: f64) -> Color {
    if used_percent > 90.0 {
        return theme().err;
    }
    if used_percent > 80.0 {
        return theme().warn;
    }
    theme().ok
}

/// The cells of the context gauge.
const GAUGE_CELLS: usize = 8;

pub struct StatusBarProps<'a> {
    /// The model's short name, once the runtime names one.
    pub model: Option<String>,
    pub error: Option<Option<&'a str>>,
    pub context_used_percent: Option<f64>,
    pub update_available_version: Option<&'a str>,
    /// The scheduled tasks that are on.
    pub schedules: usize,
    /// The conversation's active goal, as its progress.
    pub goal: Option<String>,
}

fn sep() -> Span {
    Span::new(" · ", theme::faint())
}

/// A separator before the next item, when an item came before it.
fn push_sep(spans: &mut Vec<Span>) {
    if !spans.is_empty() {
        spans.push(sep());
    }
}

fn status(p: &StatusBarProps<'_>, cells: usize) -> Vec<Span> {
    if let Some(detail) = p.error {
        let text = match detail {
            Some(d) => format!("○ {d}"),
            None => "○ disconnected".into(),
        };
        return vec![Span::new(text, theme::warn())];
    }
    let mut spans = Vec::new();
    if let Some(model) = &p.model {
        spans.push(Span::new(model.clone(), theme::dim()));
    }
    if let Some(percent) = p.context_used_percent {
        let filled = ((percent / 100.0) * cells as f64)
            .round()
            .clamp(0.0, cells as f64) as usize;
        push_sep(&mut spans);
        spans.push(Span::new(
            "▰".repeat(filled),
            Style::new().fg(context_color(percent)),
        ));
        spans.push(Span::new("▱".repeat(cells - filled), theme::faint()));
        spans.push(Span::new(format!(" {}%", js_number(percent)), theme::dim()));
    }
    if p.schedules > 0 {
        push_sep(&mut spans);
        spans.push(Span::new(format!("◷ {}", p.schedules), theme::dim()));
    }
    if let Some(goal) = &p.goal {
        push_sep(&mut spans);
        spans.push(Span::new("◎", theme::accent()));
        spans.push(Span::new(format!(" {goal}"), theme::dim()));
    }
    if let Some(version) = p.update_available_version {
        push_sep(&mut spans);
        spans.push(Span::new(format!("↑ {version}"), theme::info()));
        spans.push(Span::new(" /update", theme::dim()));
    }
    spans
}

/// The hints as `key action · key action`.
fn hint_spans(hints: &[(&str, &str)]) -> Vec<Span> {
    let mut spans = Vec::new();
    for (i, (key, action)) in hints.iter().enumerate() {
        if i > 0 {
            spans.push(sep());
        }
        spans.push(Span::new(key.to_string(), Style::new().bold()));
        spans.push(Span::new(format!(" {action}"), theme::dim()));
    }
    spans
}

fn width_of(spans: &[Span]) -> usize {
    spans.iter().map(|s| str_width(&s.text)).sum()
}

/// The footer at `width`. Hints drop from the end, and the gauge shrinks, until both sides fit.
pub fn status_bar(p: StatusBarProps<'_>, hints: &[(&str, &str)], width: usize) -> Line {
    let mut shown = hints.len();
    let mut cells = GAUGE_CELLS;
    loop {
        let left = hint_spans(&hints[..shown]);
        let right = status(&p, cells);
        let need = 2 + width_of(&left) + 2 + width_of(&right) + 1;
        if need <= width || (shown <= 1 && cells == 4) {
            let mut line = Line::from_spans(vec![Span::plain("  ")]);
            for s in left {
                line.push(s);
            }
            let pad = width
                .saturating_sub(line.width() + width_of(&right) + 1)
                .max(2);
            line.push(Span::plain(" ".repeat(pad)));
            for s in right {
                line.push(s);
            }
            return line;
        }
        if cells > 4 {
            cells = 4;
        } else {
            shown -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props() -> StatusBarProps<'static> {
        StatusBarProps {
            model: Some("Opus 4.7".into()),
            error: None,
            context_used_percent: Some(25.0),
            update_available_version: None,
            schedules: 2,
            goal: None,
        }
    }

    #[test]
    fn shortens_claude_ids() {
        assert_eq!(
            prettify_model_id("us.anthropic.claude-opus-4-7"),
            "Opus 4.7"
        );
        assert_eq!(prettify_model_id("us.anthropic.claude-opus-5"), "Opus 5");
        assert_eq!(
            prettify_model_id("us.anthropic.claude-sonnet-4-5-20250929-v1:0"),
            "Sonnet 4.5"
        );
        assert_eq!(prettify_model_id("claude-opus-5-20251001-v1:0"), "Opus 5");
        assert_eq!(prettify_model_id("gpt-5"), "gpt-5");
    }

    #[test]
    fn colours_the_context_reading() {
        assert_eq!(context_color(50.0), theme().ok);
        assert_eq!(context_color(85.0), theme().warn);
        assert_eq!(context_color(95.0), theme().err);
    }

    #[test]
    fn puts_the_hints_left_and_the_status_right() {
        let line = status_bar(props(), &[("?", "shortcuts")], 80);
        assert_eq!(line.width(), 79);
        let text = line.text();
        assert!(text.starts_with("  ? shortcuts "), "{text:?}");
        assert!(text.ends_with("Opus 4.7 · ▰▰▱▱▱▱▱▱ 25% · ◷ 2"), "{text:?}");
    }

    #[test]
    fn a_narrow_footer_drops_hints_and_shrinks_the_gauge() {
        let line = status_bar(props(), &[("esc", "stop"), ("ctrl+o", "tool details")], 50);
        let text = line.text();
        assert!(
            text.contains("esc stop") && !text.contains("ctrl+o"),
            "{text:?}"
        );
        assert!(text.contains("▰▱▱▱ 25%"), "{text:?}");
    }

    #[test]
    fn a_connection_error_takes_the_status() {
        let mut p = props();
        p.error = Some(Some("reconnecting…"));
        assert!(status_bar(p, &[], 60).text().ends_with("○ reconnecting…"));
    }
}
