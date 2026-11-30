//! The welcome card at the top of a session: the Prism mark beside the agent's
//! name, the version, the model and the folder.

use crate::term::style::Style;
use crate::term::text::{Line, Span, str_width};
use crate::term::theme;
use crate::ui::logo::{LOGO_COLS, LOGO_ROWS};
use crate::ui::tool_call::fit;

pub struct HeaderProps<'a> {
    pub agent_name: &'a str,
    pub version: &'a str,
    /// The model, when the runtime names one.
    pub model: Option<&'a str>,
    pub folder: &'a str,
}

/// The card's lines at `width`, with `logo` (`LOGO_ROWS` lines) at the left and the
/// two lines of text centred beside it.
pub fn header(p: HeaderProps<'_>, logo: Vec<Line>, width: usize) -> Vec<Line> {
    let text_at = 1 + LOGO_COLS + 2;
    let room = width.saturating_sub(text_at + 1);
    let version = format!("prism {}", p.version);
    let name_room = room.saturating_sub(str_width(&version) + 2);
    let mut name = Line::from_spans(vec![Span::new(
        fit(p.agent_name, name_room),
        Style::new().bold(),
    )]);
    let pad = room.saturating_sub(name.width() + str_width(&version));
    name.push(Span::plain(" ".repeat(pad.max(2))));
    name.push(Span::new(version, theme::faint()));

    let mut where_ = Line::new();
    if let Some(model) = p.model {
        where_.push(Span::new(model.to_string(), theme::dim()));
        where_.push(Span::new(" · ", theme::faint()));
    }
    let used = where_.width();
    where_.push(Span::new(
        fit(p.folder, room.saturating_sub(used)),
        theme::dim(),
    ));

    let first_text_row = (LOGO_ROWS - 2) / 2;
    let mut out = vec![Line::new()];
    for (i, logo_line) in logo.into_iter().enumerate() {
        let mut line = Line::from_spans(vec![Span::plain(" ")]);
        line.append(logo_line);
        line.pad_to(text_at);
        if i == first_text_row {
            line.append(name.clone());
        } else if i == first_text_row + 1 {
            line.append(where_.clone());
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
                version: "2026.12.1",
                model: Some("Opus 5.5"),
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
        assert_eq!(text.len(), 2, "{text:?}");
        assert!(
            text[0].starts_with("Atlas") && text[0].ends_with("prism 2026.12.1"),
            "{text:?}"
        );
        assert_eq!(text[1], "Opus 5.5 · ~/dev/payments-api");
    }
}
