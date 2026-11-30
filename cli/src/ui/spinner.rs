//! The live row above the composer: what the agent is doing right now. While a
//! turn runs it names the tool of the current step, the step's number and the
//! time the turn has taken. The row keeps its line when idle, so the composer
//! does not jump at turn boundaries while someone types into it.

use std::time::Duration;

use crate::term::style::Style;
use crate::term::text::{Line, Span, str_width};
use crate::term::theme::{self, theme};
use crate::ui::tool_call::fit;

// The braille frames and the 80 ms interval are the `dots` spinner from
// cli-spinners (MIT). See `THIRD_PARTY_NOTICES`.
pub const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
pub const INTERVAL_MS: u64 = 80;

/// One spinner frame, for a panel that is busy.
pub fn spinner(frame: usize) -> crate::ui::layout::El {
    crate::ui::layout::styled(FRAMES[frame % FRAMES.len()], theme::accent())
}

/// What the live row shows.
pub enum Live<'a> {
    Idle,
    Working {
        tool: Option<&'a str>,
        step: Option<u32>,
        elapsed: Duration,
    },
    Queued {
        elapsed: Duration,
    },
    Compacting {
        elapsed: Duration,
    },
}

/// `1:12`, or `9s` under a minute.
pub fn clock(elapsed: Duration) -> String {
    let s = elapsed.as_secs();
    if s < 60 {
        return format!("{s}s");
    }
    if s < 3600 {
        return format!("{}:{:02}", s / 60, s % 60);
    }
    format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

/// `word` in bold with a short band of the accent moving across it, one cell a frame.
fn shimmer(word: &str, frame: usize) -> Vec<Span> {
    let chars: Vec<char> = word.chars().collect();
    let cycle = chars.len() + 8;
    let at = (frame / 2) % cycle;
    chars
        .iter()
        .enumerate()
        .map(|(i, ch)| {
            let near = (i as isize + 4 - at as isize).abs() <= 1;
            let style = if near {
                Style::new().fg(theme().accent).bold()
            } else {
                Style::new().bold()
            };
            Span::new(ch.to_string(), style)
        })
        .collect()
}

/// The live row at `width` columns; a long tool name is cut to the room left.
pub fn spinner_row(live: Live<'_>, frame: usize, width: usize) -> Line {
    let sep = || Span::new(" · ", theme::faint());
    let spinner = Span::new(FRAMES[frame % FRAMES.len()], theme::accent());
    let mut line = Line::from_spans(vec![Span::plain(" ")]);
    match live {
        Live::Idle => return Line::new(),
        Live::Working {
            tool,
            step,
            elapsed,
        } => {
            line.push(spinner);
            line.push(Span::plain(" "));
            for s in shimmer("Working", frame) {
                line.push(s);
            }
            let mut tail = Vec::new();
            if let Some(step) = step {
                tail.push(sep());
                tail.push(Span::new(format!("step {step}"), theme::dim()));
            }
            tail.push(sep());
            tail.push(Span::new(clock(elapsed), theme::dim()));
            if let Some(tool) = tool {
                let used = line.width() + tail.iter().map(|s| str_width(&s.text)).sum::<usize>();
                let room = width.saturating_sub(used + 3 + 1);
                line.push(sep());
                line.push(Span::new(fit(tool, room), theme::dim()));
            }
            for s in tail {
                line.push(s);
            }
        }
        Live::Queued { elapsed } => {
            line.push(Span::new("◌ ", theme::dim()));
            line.push(Span::new("Queued", Style::new().bold()));
            line.push(sep());
            line.push(Span::new("another conversation is running", theme::dim()));
            line.push(sep());
            line.push(Span::new(clock(elapsed), theme::dim()));
        }
        Live::Compacting { elapsed } => {
            line.push(spinner);
            line.push(Span::plain(" "));
            for s in shimmer("Compacting the conversation", frame) {
                line.push(s);
            }
            line.push(sep());
            line.push(Span::new(clock(elapsed), theme::dim()));
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_tool_the_step_and_the_time() {
        let line = spinner_row(
            Live::Working {
                tool: Some("shell_exec"),
                step: Some(5),
                elapsed: Duration::from_secs(72),
            },
            0,
            80,
        );
        assert_eq!(line.text(), " ⠋ Working · shell_exec · step 5 · 1:12");
    }

    #[test]
    fn a_turn_without_a_step_shows_its_time() {
        let line = spinner_row(
            Live::Working {
                tool: None,
                step: None,
                elapsed: Duration::from_secs(4),
            },
            0,
            80,
        );
        assert_eq!(line.text(), " ⠋ Working · 4s");
    }

    #[test]
    fn a_long_tool_name_is_cut_to_the_row() {
        let tool = "x".repeat(64);
        let line = spinner_row(
            Live::Working {
                tool: Some(&tool),
                step: Some(12),
                elapsed: Duration::from_secs(72),
            },
            0,
            60,
        );
        assert!(line.width() < 60, "{:?}", line.text());
        assert!(
            line.text().ends_with("x… · step 12 · 1:12"),
            "{:?}",
            line.text()
        );
    }

    #[test]
    fn writes_minutes_and_hours() {
        assert_eq!(clock(Duration::from_secs(9)), "9s");
        assert_eq!(clock(Duration::from_secs(75)), "1:15");
        assert_eq!(clock(Duration::from_secs(3_725)), "1:02:05");
    }
}
