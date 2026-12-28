//! The custom theme editor, opened from the theme picker: a name, a built-in base,
//! and a colour for each token. Every change shows at once in the whole screen;
//! Enter saves the file and Esc goes back to the picker.

use crate::term::input::KeyEvent;
use crate::term::style::Style;
use crate::term::text::{Line, Span};
use crate::term::theme::{self, Theme};
use crate::theming::builtin::{builtins, find};
use crate::theming::custom::{CustomTheme, TOKENS, default_base, parse_color, token_color};
use crate::ui::card::card;
use crate::ui::text_input::{Edit, TextInput};
use crate::ui::tool_call::fit;

/// The rows above the tokens: the name and the base.
const NAME: usize = 0;
const BASE: usize = 1;
const FIRST_TOKEN: usize = 2;
/// The width of a row's label.
const LABEL: usize = 10;

#[derive(Debug, PartialEq, Eq)]
pub enum EditorAction {
    None,
    /// The colours changed: show the draft.
    Preview,
    Save,
    Cancel,
}

pub struct ThemeEditor {
    /// The file of the theme being edited; `None` for a new one.
    pub slug: Option<String>,
    name: TextInput,
    base: usize,
    values: Vec<TextInput>,
    row: usize,
    /// Why the last save did not happen.
    pub error: Option<String>,
}

impl ThemeEditor {
    /// A new theme on the built-in `base`.
    pub fn new(base: &str) -> ThemeEditor {
        ThemeEditor {
            slug: None,
            name: TextInput::new(""),
            base: base_index(base),
            values: TOKENS.iter().map(|_| TextInput::new("")).collect(),
            row: NAME,
            error: None,
        }
    }

    pub fn edit(theme: &CustomTheme) -> ThemeEditor {
        let value = |token: &str| {
            theme
                .overrides
                .iter()
                .rev()
                .find(|(t, _)| t == token)
                .map_or("", |(_, v)| v.as_str())
        };
        ThemeEditor {
            slug: Some(theme.slug.clone()),
            name: TextInput::new(&theme.name),
            base: base_index(theme.base.slug),
            values: TOKENS.iter().map(|t| TextInput::new(value(t))).collect(),
            row: FIRST_TOKEN,
            error: None,
        }
    }

    /// The theme as the editor has it. A token left empty takes the base's colour.
    pub fn draft(&self) -> CustomTheme {
        CustomTheme {
            slug: self.slug.clone().unwrap_or_default(),
            name: self.name.value.trim().to_string(),
            base: &builtins()[self.base],
            overrides: TOKENS
                .iter()
                .zip(&self.values)
                .filter(|(_, v)| !v.value.trim().is_empty())
                .map(|(t, v)| (t.to_string(), v.value.trim().to_string()))
                .collect(),
        }
    }

    pub fn handle_key(&mut self, ev: &KeyEvent) -> EditorAction {
        let k = ev.key;
        if k.escape {
            return EditorAction::Cancel;
        }
        if k.ret {
            return EditorAction::Save;
        }
        let last = FIRST_TOKEN + TOKENS.len() - 1;
        if k.up || (k.tab && k.shift) {
            self.row = self.row.saturating_sub(1);
            return EditorAction::None;
        }
        if k.down || k.tab {
            self.row = (self.row + 1).min(last);
            return EditorAction::None;
        }
        if self.row == BASE {
            let n = builtins().len();
            if k.left {
                self.base = (self.base + n - 1) % n;
            } else if k.right {
                self.base = (self.base + 1) % n;
            } else {
                return EditorAction::None;
            }
            return EditorAction::Preview;
        }
        let field = match self.row {
            NAME => &mut self.name,
            row => &mut self.values[row - FIRST_TOKEN],
        };
        match field.handle(ev, true, None) {
            Edit::Changed if self.row >= FIRST_TOKEN => EditorAction::Preview,
            _ => EditorAction::None,
        }
    }

    pub fn hints(&self) -> Vec<(&'static str, &'static str)> {
        let change = if self.row == BASE {
            ("←→", "base")
        } else {
            ("type", "a colour")
        };
        vec![("↑↓", "move"), change, ("enter", "save"), ("esc", "back")]
    }

    /// The editor at `width` columns, each token's swatch in `shown`, the draft's colours.
    pub fn view(&self, width: usize, shown: &Theme) -> Vec<Line> {
        let inner = width.saturating_sub(4);
        let title = match &self.slug {
            Some(_) => format!("Edit {}", self.name.value.trim()),
            None => "New custom theme".to_string(),
        };
        let mut body = vec![(
            Line::styled(fit(&title, inner), theme::accent().bold()),
            false,
        )];
        let label = |text: &str, on: bool| {
            let style = if on {
                Style::new().bold()
            } else {
                theme::dim()
            };
            Span::new(format!("{text:<LABEL$}"), style)
        };
        let mut name = Line::from_spans(vec![label("name", self.row == NAME)]);
        if self.name.value.is_empty() && self.row != NAME {
            name.push(Span::new("unnamed", theme::faint()));
        } else {
            name.append(self.name.line(self.row == NAME, true));
        }
        body.push((name, self.row == NAME));
        let base = Line::from_spans(vec![
            label("base", self.row == BASE),
            Span::new(format!("‹ {} ›", builtins()[self.base].name), Style::new()),
        ]);
        body.push((base, self.row == BASE));
        for (i, (token, value)) in TOKENS.iter().zip(&self.values).enumerate() {
            let on = self.row == FIRST_TOKEN + i;
            let mut line = Line::from_spans(vec![label(token, on)]);
            let swatch = token_color(shown, token).map_or(Style::new(), |c| Style::new().fg(c));
            line.push(Span::new("██ ", swatch));
            let typed = value.value.trim();
            if typed.is_empty() && !on {
                line.push(Span::new("from base", theme::faint()));
            } else {
                line.append(value.line(on, true));
                if !typed.is_empty() && parse_color(typed).is_none() {
                    line.push(Span::new(
                        "  not a colour: #rrggbb, ansi256(n), ansi:<name>",
                        theme::err(),
                    ));
                }
            }
            body.push((line, on));
        }
        if let Some(error) = &self.error {
            body.push((Line::styled(fit(error, inner), theme::err()), false));
        }
        card(body, width)
    }
}

fn base_index(slug: &str) -> usize {
    let slug = find(slug).map_or(default_base().slug, |b| b.slug);
    builtins().iter().position(|b| b.slug == slug).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::input::key_event;

    fn key(seq: &str) -> KeyEvent {
        key_event(seq).unwrap()
    }

    #[test]
    fn types_a_name_picks_a_base_and_sets_a_colour() {
        let mut e = ThemeEditor::new("dark");
        e.handle_key(&key("Dusk"));
        e.handle_key(&key("\x1b[B"));
        assert_eq!(e.handle_key(&key("\x1b[C")), EditorAction::Preview);
        e.handle_key(&key("\x1b[B"));
        assert_eq!(e.handle_key(&key("#bd93f9")), EditorAction::Preview);
        let draft = e.draft();
        assert_eq!(draft.name, "Dusk");
        assert_eq!(draft.base.slug, "light");
        assert_eq!(
            draft.overrides,
            vec![("accent".to_string(), "#bd93f9".to_string())]
        );
        assert_eq!(e.handle_key(&key("\r")), EditorAction::Save);
    }

    #[test]
    fn editing_keeps_the_file_and_its_colours() {
        let theme = CustomTheme {
            slug: "dusk".into(),
            name: "Dusk".into(),
            base: find("tokyo-night").unwrap(),
            overrides: vec![("err".into(), "#ff5555".into())],
        };
        let e = ThemeEditor::edit(&theme);
        assert_eq!(e.draft(), theme);
    }

    #[test]
    fn marks_a_value_that_is_not_a_colour() {
        let mut e = ThemeEditor::new("dark");
        e.handle_key(&key("\x1b[B"));
        e.handle_key(&key("\x1b[B"));
        e.handle_key(&key("blue"));
        let shown = Theme::for_background(None, true);
        assert!(
            e.view(80, &shown)
                .iter()
                .any(|l| l.text().contains("not a colour"))
        );
    }
}
