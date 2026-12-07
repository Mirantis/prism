//! The popup under the composer: slash commands by group, or `/attach` path
//! suggestions. The typed part of each name is in the accent colour, and the
//! selected row is a tinted band marked `▸`.

use crate::term::style::Style;
use crate::term::text::{Line, Span, str_width};
use crate::term::theme::{self, theme};
use crate::ui::tool_call::fit;

pub struct PopupItem {
    pub name: String,
    pub description: String,
    /// What follows the name, shown at the right.
    pub args: String,
    /// The group heading the item sits under, for slash commands.
    pub group: Option<&'static str>,
    /// Enter on the item's exact name completes it, so the argument can be typed.
    /// Always false for extension commands and path suggestions.
    pub needs_args: bool,
}

impl PopupItem {
    /// Whether Enter on `draft`, with this item highlighted, completes the item
    /// into the composer instead of running the draft: the draft is only part
    /// of the name, or the command needs an argument.
    pub fn completes_on_enter(&self, draft: &str) -> bool {
        self.name != draft || self.needs_args
    }
}

const MAX_VISIBLE: usize = 8;

/// The first visible row of a list of `len` items windowed around `selected`.
pub fn window_start(selected: usize, len: usize, visible: usize) -> usize {
    selected
        .saturating_sub(visible / 2)
        .min(len.saturating_sub(visible))
}

/// The popup's lines at `width`, with `typed` the part of each name already typed.
pub fn command_popup(items: &[PopupItem], selected: usize, typed: &str, width: usize) -> Vec<Line> {
    if items.is_empty() {
        return Vec::new();
    }
    let t = theme();
    let start = window_start(selected, items.len(), MAX_VISIBLE);
    let name_w = items
        .iter()
        .map(|i| str_width(&i.name))
        .max()
        .unwrap_or(0)
        .min(24);
    let mut out = Vec::new();
    let mut last_group = None;
    for (i, item) in items.iter().enumerate().skip(start).take(MAX_VISIBLE) {
        if item.group.is_some() && item.group != last_group {
            out.push(Line::from_spans(vec![
                Span::plain("  "),
                Span::new(item.group.unwrap_or("").to_uppercase(), theme::faint()),
            ]));
            last_group = item.group;
        }
        let is_selected = i == selected;
        let mut line = Line::from_spans(vec![Span::new(
            if is_selected { " ▸ " } else { "   " },
            theme::accent().bold(),
        )]);
        // A name wider than the row (a deep path) is cut to it.
        let name = fit(&item.name, width.saturating_sub(line.width() + 2 + 1));
        let matched = name.starts_with(typed) && !typed.is_empty();
        let (head, tail) = if matched {
            name.split_at(typed.len())
        } else {
            ("", name.as_str())
        };
        let name_style = if is_selected {
            Style::new().bold()
        } else {
            Style::new()
        };
        line.push(Span::new(head.to_string(), theme::accent().bold()));
        line.push(Span::new(tail.to_string(), name_style));
        line.push(Span::plain(
            " ".repeat(name_w.saturating_sub(str_width(&name)) + 2),
        ));
        let room = width.saturating_sub(line.width() + 2);
        // The description keeps at least 24 columns; the arguments take what is left.
        let args = if item.args.is_empty() || room < 40 {
            String::new()
        } else {
            fit(&item.args, room - 24)
        };
        let description_room = room.saturating_sub(str_width(&args) + 2);
        let description_style = if is_selected {
            Style::new()
        } else {
            theme::dim()
        };
        line.push(Span::new(
            fit(&item.description, description_room),
            description_style,
        ));
        if !args.is_empty() {
            let pad = width.saturating_sub(line.width() + str_width(&args) + 2);
            line.push(Span::plain(" ".repeat(pad)));
            line.push(Span::new(args, theme::faint()));
        }
        if is_selected && let Some(bg) = t.selected {
            let pad = width.saturating_sub(line.width() + 1);
            line.push(Span::plain(" ".repeat(pad)));
            for span in &mut line.spans {
                span.style.bg = Some(bg);
            }
        }
        out.push(line);
    }
    let hidden = items.len().saturating_sub(start + MAX_VISIBLE);
    if hidden > 0 {
        out.push(Line::from_spans(vec![
            Span::plain("   "),
            Span::new(format!("↓ {hidden} more · type to narrow"), theme::faint()),
        ]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::COMMANDS;

    fn commands() -> Vec<PopupItem> {
        COMMANDS
            .iter()
            .map(|c| PopupItem {
                name: c.name.into(),
                description: c.description.into(),
                args: c.args.into(),
                group: Some(c.group.title()),
                needs_args: c.needs_args,
            })
            .collect()
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.text().trim_end().to_string())
            .collect()
    }

    #[test]
    fn heads_each_group_and_marks_the_selection() {
        let lines = texts(&command_popup(&commands(), 0, "/", 100));
        assert_eq!(lines[0], "  CONVERSATION");
        assert!(lines[1].starts_with(" ▸ /copy"), "{lines:?}");
        assert!(lines[5].starts_with("  AUTOMATION"), "{lines:?}");
        assert!(
            lines.iter().any(|l| l.starts_with("   /schedules")),
            "{lines:?}"
        );
        assert!(lines.last().unwrap().contains("more · type to narrow"));
    }

    #[test]
    fn windows_eight_items_around_a_selection_near_the_end() {
        let items = commands();
        let last = items.len() - 1;
        let lines = texts(&command_popup(&items, last, "/", 100));
        let rows: Vec<&String> = lines
            .iter()
            .filter(|l| l.starts_with("   /") || l.starts_with(" ▸ /"))
            .collect();
        assert_eq!(rows.len(), MAX_VISIBLE);
        assert!(rows.last().unwrap().starts_with(" ▸ /exit"), "{rows:?}");
    }

    #[test]
    fn a_path_wider_than_the_row_is_cut_to_it() {
        let item = PopupItem {
            name: format!("{}/report.pdf", "deep/".repeat(20)),
            description: String::new(),
            args: String::new(),
            group: None,
            needs_args: false,
        };
        let lines = command_popup(&[item], 0, "", 40);
        assert!(lines.iter().all(|l| l.width() <= 40), "{:?}", texts(&lines));
        assert!(lines[0].text().contains('…'), "{:?}", texts(&lines));
    }

    #[test]
    fn shows_the_arguments_at_the_right() {
        let items: Vec<PopupItem> = commands()
            .into_iter()
            .filter(|c| c.name.starts_with("/he"))
            .collect();
        let lines = texts(&command_popup(&items, 0, "/he", 100));
        assert!(
            lines[1].starts_with(" ▸ /heartbeat") && lines[1].ends_with("every Nm|Nh"),
            "{lines:?}"
        );
    }
}
