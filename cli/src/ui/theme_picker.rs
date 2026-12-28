//! The `/theme` picker, in the composer's place: the themes on the left and a sample
//! beside them. Moving the highlight makes that theme the active one, so the whole
//! screen shows it; Esc brings back the theme the picker opened on, and only Enter
//! saves.

use crate::markdown::render_markdown;
use crate::term::input::KeyEvent;
use crate::term::style::Style;
use crate::term::text::{Line, Span};
use crate::term::theme::{self, theme};
use crate::theming::builtin::{Builtin, builtins};
use crate::theming::choice::{Choice, ThemeSettings};
use crate::theming::custom::CustomTheme;
use crate::ui::card::card;
use crate::ui::tool_call::fit;

/// The diff and the lines in each state colour the sample shows.
const SAMPLE: &str = "Renamed `greet` in **src/main.rs**.\n\n```diff\n@@ -1,3 +1,3 @@\n fn greet(name: &str) {\n-    println!(\"Hello, {name}\");\n+    println!(\"Hi, {name}!\");\n }\n```";

/// The most themes the list shows at once.
const VISIBLE: usize = 12;
/// The list's width beside the sample: room for Auto and the names of its pair.
const LIST_WIDTH: usize = 64;
/// The narrowest card that has room for the sample beside the list.
const SIDE_BY_SIDE: usize = 106;

enum Row {
    Auto,
    Builtin(&'static Builtin),
    Custom { slug: String, name: String },
    New,
}

impl Row {
    fn choice(&self) -> Option<Choice> {
        match self {
            Row::Auto => Some(Choice::Auto),
            Row::Builtin(b) => Some(Choice::Builtin(b.slug)),
            Row::Custom { slug, .. } => Some(Choice::Custom(slug.clone())),
            Row::New => None,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum PickerAction {
    None,
    /// The highlight or Auto's pair changed: show the highlighted theme.
    Preview,
    Confirm,
    Cancel,
    NewTheme,
    Edit(String),
}

pub struct ThemePicker {
    rows: Vec<Row>,
    cursor: usize,
    /// The settings the picker opened on, which Esc brings back.
    pub opened: ThemeSettings,
    /// Auto's light and dark theme, as the picker has them.
    pub light: Choice,
    pub dark: Choice,
}

fn rows(customs: &[CustomTheme]) -> Vec<Row> {
    let mut rows = vec![Row::Auto];
    rows.extend(builtins().iter().map(Row::Builtin));
    rows.extend(customs.iter().map(|c| Row::Custom {
        slug: c.slug.clone(),
        name: c.name.clone(),
    }));
    rows.push(Row::New);
    rows
}

impl ThemePicker {
    /// The picker on `settings`, the active theme highlighted.
    pub fn open(settings: &ThemeSettings, customs: &[CustomTheme]) -> ThemePicker {
        let mut picker = ThemePicker {
            rows: rows(customs),
            cursor: 0,
            opened: settings.clone(),
            light: settings.light.clone(),
            dark: settings.dark.clone(),
        };
        picker.highlight(&settings.theme);
        picker
    }

    fn highlight(&mut self, choice: &Choice) {
        if let Some(at) = self
            .rows
            .iter()
            .position(|r| r.choice().as_ref() == Some(choice))
        {
            self.cursor = at;
        }
    }

    /// List the custom themes again, the highlight staying on its theme.
    pub fn set_customs(&mut self, customs: &[CustomTheme]) {
        let highlighted = self.highlighted();
        self.rows = rows(customs);
        self.cursor = self.cursor.min(self.rows.len() - 1);
        if let Some(choice) = highlighted {
            self.highlight(&choice);
        }
    }

    /// The highlighted theme, or `None` on "New custom theme…".
    pub fn highlighted(&self) -> Option<Choice> {
        self.rows[self.cursor].choice()
    }

    /// The settings with the highlighted theme chosen.
    pub fn settings(&self) -> ThemeSettings {
        ThemeSettings {
            theme: self
                .highlighted()
                .unwrap_or_else(|| self.opened.theme.clone()),
            light: self.light.clone(),
            dark: self.dark.clone(),
        }
    }

    pub fn handle_key(&mut self, ev: &KeyEvent) -> PickerAction {
        let k = ev.key;
        if k.escape {
            return PickerAction::Cancel;
        }
        if k.ret {
            return match self.highlighted() {
                Some(_) => PickerAction::Confirm,
                None => PickerAction::NewTheme,
            };
        }
        let last = self.rows.len() - 1;
        let moved = if k.up || k.page_up {
            let step = if k.page_up { VISIBLE } else { 1 };
            self.cursor.saturating_sub(step)
        } else if k.down || k.page_down {
            let step = if k.page_down { VISIBLE } else { 1 };
            (self.cursor + step).min(last)
        } else if k.home {
            0
        } else if k.end {
            last
        } else {
            self.cursor
        };
        if moved != self.cursor {
            self.cursor = moved;
            return PickerAction::Preview;
        }
        if k.ctrl || k.meta {
            return PickerAction::None;
        }
        match (ev.input.as_str(), &self.rows[self.cursor]) {
            ("e", Row::Custom { slug, .. }) => PickerAction::Edit(slug.clone()),
            ("l", row) if !matches!(row, Row::Auto | Row::New) => {
                self.light = row.choice().unwrap_or(Choice::Auto);
                PickerAction::Preview
            }
            ("d", row) if !matches!(row, Row::Auto | Row::New) => {
                self.dark = row.choice().unwrap_or(Choice::Auto);
                PickerAction::Preview
            }
            _ => PickerAction::None,
        }
    }

    pub fn hints(&self) -> Vec<(&'static str, &'static str)> {
        let mut hints = vec![("↑↓", "preview"), ("enter", "use"), ("esc", "keep")];
        match &self.rows[self.cursor] {
            Row::Custom { .. } => hints.push(("e", "edit")),
            Row::Auto | Row::New => return hints,
            Row::Builtin(_) => {}
        }
        hints.push(("l/d", "Auto's light/dark"));
        hints
    }

    /// The picker at `width` columns and at most `height` rows, with `label` naming a
    /// theme. A list under the title shows the sample below it only when both fit.
    pub fn view(
        &self,
        width: usize,
        height: usize,
        label: &dyn Fn(&Choice) -> String,
    ) -> Vec<Line> {
        let inner = width.saturating_sub(4);
        let beside = inner >= SIDE_BY_SIDE;
        let list_width = if beside { LIST_WIDTH } else { inner };
        let below_title = height.saturating_sub(1).max(1);
        let list = self.list_lines(list_width, VISIBLE.min(below_title), label);
        let sample_width = if beside {
            inner - LIST_WIDTH - 2
        } else {
            inner
        };
        let sample = sample_lines(sample_width);
        let mut body = vec![(Line::styled("Theme", theme::accent().bold()), false)];
        if beside {
            for i in 0..list.len().max(sample.len()).min(below_title) {
                let mut line = list.get(i).cloned().unwrap_or_default();
                line.pad_to(LIST_WIDTH + 2);
                if let Some(s) = sample.get(i) {
                    line.append(s.clone());
                }
                body.push((line, false));
            }
        } else {
            let sample_fits = list.len() + 1 + sample.len() <= below_title;
            body.extend(list.into_iter().map(|l| (l, false)));
            if sample_fits {
                body.push((Line::new(), false));
                body.extend(sample.into_iter().map(|l| (l, false)));
            }
        }
        card(body, width)
    }

    /// The `visible` rows of the list around the highlight.
    fn list_lines(
        &self,
        width: usize,
        visible: usize,
        label: &dyn Fn(&Choice) -> String,
    ) -> Vec<Line> {
        let start = self
            .cursor
            .saturating_sub(visible - 1)
            .min(self.rows.len().saturating_sub(visible));
        let selected_bg = theme().selected;
        self.rows
            .iter()
            .enumerate()
            .skip(start)
            .take(visible)
            .map(|(i, row)| {
                let on = i == self.cursor;
                let active = row.choice().as_ref() == Some(&self.opened.theme);
                let mut line = Line::from_spans(vec![
                    Span::new(if on { "› " } else { "  " }, theme::accent()),
                    Span::new(if active { "✔ " } else { "  " }, theme::ok()),
                ]);
                let name_style = if on {
                    Style::new().bold()
                } else {
                    Style::new()
                };
                let (name, detail) = match row {
                    Row::Auto => (
                        label(&Choice::Auto),
                        format!(
                            " · light {} · dark {}",
                            label(&self.light),
                            label(&self.dark)
                        ),
                    ),
                    Row::Builtin(b) => (b.name.to_string(), String::new()),
                    Row::Custom { name, .. } => (name.clone(), " · custom".into()),
                    Row::New => ("New custom theme…".into(), String::new()),
                };
                let room = width.saturating_sub(line.width());
                let name = fit(&name, room);
                let detail = fit(&detail, room.saturating_sub(name.chars().count()));
                line.push(Span::new(name, name_style));
                line.push(Span::new(detail, theme::dim()));
                if on && let Some(bg) = selected_bg {
                    line.pad_to(width);
                    for span in &mut line.spans {
                        span.style.bg = Some(bg);
                    }
                }
                line
            })
            .collect()
    }
}

/// The sample in the active theme: a diff, inline code, and a line in each state colour.
fn sample_lines(width: usize) -> Vec<Line> {
    let mut lines = render_markdown(SAMPLE, width);
    lines.push(Line::new());
    for (mark, text, style) in [
        ("✓ ", "12 tests passed", theme::ok()),
        ("! ", "1 warning", theme::warn()),
        ("✗ ", "build failed", theme::err()),
    ] {
        lines.push(Line::from_spans(vec![
            Span::new(mark, style),
            Span::new(text, theme::dim()),
        ]));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::input::key_event;

    fn key(seq: &str) -> KeyEvent {
        key_event(seq).unwrap()
    }

    fn picker() -> ThemePicker {
        let customs = vec![CustomTheme {
            slug: "dusk".into(),
            name: "Dusk".into(),
            base: crate::theming::builtin::dark(),
            overrides: Vec::new(),
        }];
        ThemePicker::open(&ThemeSettings::default(), &customs)
    }

    #[test]
    fn opens_on_the_active_theme_and_moves_with_a_preview() {
        let mut p = picker();
        assert_eq!(p.highlighted(), Some(Choice::Auto));
        assert_eq!(p.handle_key(&key("\x1b[B")), PickerAction::Preview);
        assert_eq!(p.highlighted(), Some(Choice::Builtin("terminal")));
        assert_eq!(p.handle_key(&key("\x1b[A")), PickerAction::Preview);
        assert_eq!(p.handle_key(&key("\x1b[A")), PickerAction::None);
    }

    #[test]
    fn the_last_rows_are_the_custom_themes_then_a_new_one() {
        let mut p = picker();
        p.handle_key(&key("\x1b[F"));
        assert_eq!(p.highlighted(), None);
        assert_eq!(p.handle_key(&key("\r")), PickerAction::NewTheme);
        p.handle_key(&key("\x1b[A"));
        assert_eq!(p.highlighted(), Some(Choice::Custom("dusk".into())));
        assert_eq!(p.handle_key(&key("e")), PickerAction::Edit("dusk".into()));
    }

    #[test]
    fn sets_autos_pair_and_saves_it_with_the_choice() {
        let mut p = picker();
        p.highlight(&Choice::Builtin("solarized-light"));
        assert_eq!(p.handle_key(&key("l")), PickerAction::Preview);
        p.highlight(&Choice::Builtin("tokyo-night"));
        p.handle_key(&key("d"));
        p.highlight(&Choice::Auto);
        assert_eq!(p.handle_key(&key("l")), PickerAction::None);
        assert_eq!(
            p.settings(),
            ThemeSettings {
                theme: Choice::Auto,
                light: Choice::Builtin("solarized-light"),
                dark: Choice::Builtin("tokyo-night"),
            }
        );
    }

    #[test]
    fn shows_the_sample_beside_a_wide_list_and_under_a_narrow_one() {
        let p = picker();
        let label = |c: &Choice| c.key();
        let wide = p.view(120, 40, &label);
        assert!(wide[1].text().contains("auto · light light · dark dark"));
        assert!(wide[1].text().contains("Renamed"));
        let narrow = p.view(60, 40, &label);
        assert!(!narrow[1].text().contains("Renamed"));
        assert!(narrow.iter().any(|l| l.text().contains("build failed")));
    }

    #[test]
    fn a_short_terminal_keeps_the_highlight_on_screen() {
        let mut p = picker();
        let label = |c: &Choice| c.key();
        // 80×24 leaves 21 rows above the spinner row, the rule and the status bar.
        let stacked = p.view(79, 21, &label);
        assert!(stacked.len() <= 21);
        assert!(stacked[1].text().contains("› "));
        assert!(!stacked.iter().any(|l| l.text().contains("build failed")));
        p.handle_key(&key("\x1b[F"));
        let tiny = p.view(79, 5, &label);
        assert_eq!(tiny.len(), 5);
        assert!(tiny[4].text().contains("New custom theme"));
        assert!(p.view(120, 8, &label).len() <= 8);
    }
}
