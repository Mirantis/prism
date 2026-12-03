//! The theme the session draws in: the one the settings choose, or the preview of
//! the picker or the editor while one is open, kept in step with the terminal's
//! background and with the files in `~/.prism/themes/`.

use serde_json::Value;

use super::App;
use crate::config::write_settings;
use crate::term::input::KeyEvent;
use crate::term::terminal;
use crate::theming::choice::{Choice, ThemeSettings};
use crate::theming::custom::{self, new_slug, parse_color, themes_dir};
use crate::theming::terminal_colors::{self, Reply};
use crate::ui::theme_editor::{EditorAction, ThemeEditor};
use crate::ui::theme_picker::{PickerAction, ThemePicker};

impl App {
    /// Draw with the theme of the editor, the picker or the settings, and set the
    /// terminal's colours for it.
    pub(super) fn apply_theme(&mut self) {
        let picked = self.theme_picker.as_ref().and_then(|p| {
            p.highlighted()
                .map(|choice| (choice, p.light.clone(), p.dark.clone()))
        });
        let (theme, notices) = match (&self.theme_editor, picked) {
            (Some(editor), _) => (self.themes.draft(&editor.draft()), Vec::new()),
            (None, Some((choice, light, dark))) => self.themes.theme_for(&choice, &light, &dark),
            (None, None) => self.themes.current(),
        };
        for notice in notices {
            self.append_system(&notice);
        }
        let colors = self.themes.show(theme);
        self.write_terminal_colors(&colors);
    }

    /// Colour sequences are written to the terminal only when it is one, and not while
    /// another program has it.
    pub(super) fn write_terminal_colors(&self, bytes: &str) {
        if self.term_colors && !self.suspended && !bytes.is_empty() {
            terminal::write(bytes);
            terminal_colors::mark_painted(self.themes.painted());
        }
    }

    /// The theme on screen follows the terminal's lightness.
    fn shows_auto(&self) -> bool {
        if self.theme_editor.is_some() {
            return false;
        }
        let choice = match &self.theme_picker {
            Some(p) => p
                .highlighted()
                .unwrap_or_else(|| self.themes.settings.theme.clone()),
            None => self.themes.settings.theme.clone(),
        };
        choice == Choice::Auto
    }

    pub(super) fn on_terminal_reply(&mut self, reply: Reply) {
        // Only Auto follows the terminal, so only Auto asks it again on focus.
        if reply == Reply::FocusIn && !self.shows_auto() {
            return;
        }
        let effect = self.themes.on_reply(reply);
        self.write_terminal_colors(&effect.write);
        if effect.refresh {
            self.apply_theme();
        }
    }

    pub(super) fn on_themes_changed(&mut self) {
        for notice in self.themes.set_customs(custom::load(&themes_dir())) {
            self.append_system(&notice);
        }
        if let Some(picker) = &mut self.theme_picker {
            picker.set_customs(&self.themes.customs);
        }
        self.apply_theme();
    }

    pub(super) fn open_theme_picker(&mut self) {
        if self.theme_picker.is_none() {
            self.theme_picker = Some(ThemePicker::open(
                &self.themes.settings,
                &self.themes.customs,
            ));
        }
    }

    pub(super) fn on_theme_picker_key(&mut self, ev: &KeyEvent) {
        let Some(picker) = &mut self.theme_picker else {
            return;
        };
        match picker.handle_key(ev) {
            PickerAction::None => return,
            PickerAction::Preview => {}
            PickerAction::Confirm => {
                let settings = picker.settings();
                self.theme_picker = None;
                self.save_theme_settings(settings);
            }
            PickerAction::Cancel => self.theme_picker = None,
            PickerAction::NewTheme => {
                let base = if self.themes.terminal_light() {
                    "light"
                } else {
                    "dark"
                };
                self.theme_editor = Some(ThemeEditor::new(base));
            }
            PickerAction::Edit(slug) => {
                let Some(theme) = self.themes.customs.iter().find(|c| c.slug == slug) else {
                    return;
                };
                self.theme_editor = Some(ThemeEditor::edit(theme));
            }
        }
        self.apply_theme();
    }

    pub(super) fn on_theme_editor_key(&mut self, ev: &KeyEvent) {
        let Some(editor) = &mut self.theme_editor else {
            return;
        };
        match editor.handle_key(ev) {
            EditorAction::None => return,
            EditorAction::Preview => {}
            EditorAction::Cancel => self.theme_editor = None,
            EditorAction::Save => self.save_custom_theme(),
        }
        self.apply_theme();
    }

    /// Write the editor's theme to its file and choose it.
    fn save_custom_theme(&mut self) {
        let Some(editor) = &mut self.theme_editor else {
            return;
        };
        let mut draft = editor.draft();
        if draft.name.is_empty() {
            editor.error = Some("Name the theme first.".into());
            return;
        }
        if let Some((token, value)) = draft
            .overrides
            .iter()
            .find(|(_, v)| parse_color(v).is_none())
        {
            editor.error = Some(format!("{token}: {value} is not a colour."));
            return;
        }
        let dir = themes_dir();
        if editor.slug.is_none() {
            draft.slug = new_slug(&draft.name, |s| dir.join(format!("{s}.json")).exists());
        }
        if let Err(e) = custom::save(&dir, &draft) {
            editor.error = Some(format!("The theme was not saved: {e}"));
            return;
        }
        self.theme_editor = None;
        self.on_themes_changed();
        let mut settings = match self.theme_picker.take() {
            Some(picker) => picker.settings(),
            None => self.themes.settings.clone(),
        };
        settings.theme = Choice::Custom(draft.slug.clone());
        self.append_system(&format!("Saved ~/.prism/themes/{}.json.", draft.slug));
        self.save_theme_settings(settings);
    }

    /// Use `settings` from now on, and write them to `settings.json`: the chosen theme,
    /// and Auto's light and dark themes only where they changed, so a change that
    /// another session made to those is kept.
    fn save_theme_settings(&mut self, settings: ThemeSettings) {
        let current = &self.themes.settings;
        let mut values = vec![("theme", Value::String(settings.theme.key()))];
        if settings.light != current.light {
            values.push(("lightTheme", Value::String(settings.light.key())));
        }
        if settings.dark != current.dark {
            values.push(("darkTheme", Value::String(settings.dark.key())));
        }
        if let Err(e) = write_settings(&values) {
            self.append_system(&format!(
                "The theme applies to this session, but it was not saved: {e}"
            ));
        }
        self.themes.settings = settings;
    }
}
