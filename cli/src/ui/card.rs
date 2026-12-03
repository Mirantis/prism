//! The frame of a card that takes the composer's place: an accent bar down its left
//! edge, and the card tint behind it, or the selected tint behind a selected row.
//! A span with a background of its own keeps it.

use crate::term::text::{Line, Span};
use crate::term::theme::{self, theme};

/// `body`, each line marked selected or not, framed to `width` columns.
pub fn card(body: Vec<(Line, bool)>, width: usize) -> Vec<Line> {
    let t = theme();
    body.into_iter()
        .map(|(l, selected)| {
            let mut line =
                Line::from_spans(vec![Span::new("▌", theme::accent()), Span::plain(" ")]);
            line.append(l);
            let pad = width.saturating_sub(line.width());
            line.push(Span::plain(" ".repeat(pad)));
            let bg = if selected { t.selected } else { t.card };
            if let Some(bg) = bg {
                for span in &mut line.spans {
                    span.style.bg.get_or_insert(bg);
                }
            }
            line
        })
        .collect()
}
