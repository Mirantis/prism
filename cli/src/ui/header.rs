//! The welcome card at the top of a session: the Prism mark beside the agent's
//! name and the folder.

use crate::term::style::Style;
use crate::term::text::{Line, Span};
use crate::term::theme;
use crate::ui::logo::{LOGO_COLS, LOGO_ROWS};
use crate::ui::tool_call::fit;

pub struct HeaderProps<'a> {
    pub agent_name: &'a str,
    pub folder: &'a str,
}

/// The card's lines at `width`, with `logo` (`LOGO_ROWS` lines) at the left and the
/// two lines of text centred beside it.
pub fn header(p: HeaderProps<'_>, logo: Vec<Line>, width: usize) -> Vec<Line> {
    let text_at = 1 + LOGO_COLS + 2;
    let room = width.saturating_sub(text_at + 1);
    let name = Line::from_spans(vec![Span::new(
        fit(p.agent_name, room),
        Style::new().bold(),
    )]);
    let folder = Line::from_spans(vec![Span::new(fit(p.folder, room), theme::dim())]);

    let first_text_row = (LOGO_ROWS - 2) / 2;
    let mut out = vec![Line::new()];
    for (i, logo_line) in logo.into_iter().enumerate() {
        let mut line = Line::from_spans(vec![Span::plain(" ")]);
        line.append(logo_line);
        line.pad_to(text_at);
        if i == first_text_row {
            line.append(name.clone());
        } else if i == first_text_row + 1 {
            line.append(folder.clone());
        }
        out.push(line);
    }
    out.push(Line::new());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::logo::glyph_lines;

    #[test]
    fn puts_the_agent_beside_the_mark() {
        let lines = header(
            HeaderProps {
                agent_name: "Atlas",
                folder: "~/dev/payments-api",
            },
            glyph_lines(2.2, true),
            96,
        );
        assert_eq!(lines.len(), LOGO_ROWS + 2);
        let text: Vec<String> = lines
            .iter()
            .map(|l| {
                l.text()
                    .chars()
                    .skip(1 + LOGO_COLS + 2)
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .filter(|t| !t.is_empty())
            .collect();
        assert_eq!(text, vec!["Atlas", "~/dev/payments-api"]);
    }
}
