//! The session's theme: the settings, the custom themes, and the terminal's replies
//! about its background. `ThemeSession` chooses the theme to draw with, makes it the
//! active one, and returns the bytes to write to the terminal.

use std::collections::HashSet;

use super::builtin;
use super::choice::{Choice, ThemeSettings};
use super::custom::{CustomTheme, Loaded};
use super::terminal_colors::{
    QUERY_APPEARANCE, QUERY_BACKGROUND, Reply, repaint, reports_off, reports_on,
};
use crate::term::theme::{self, Canvas, Rgb, Theme, is_light, tints};

pub struct ThemeSession {
    pub settings: ThemeSettings,
    pub customs: Vec<CustomTheme>,
    /// The terminal's own background, as it last answered.
    background: Option<Rgb>,
    /// Light or dark as the terminal last reported it, until it names its background again.
    reported_light: Option<bool>,
    /// The terminal makes appearance reports, so regaining focus asks it nothing.
    appearance_reports: bool,
    /// The colours the terminal shows for the active theme, or `None` for its own.
    canvas: Option<Canvas>,
    /// The custom themes reported as unusable, each reported once until it loads again.
    missing: HashSet<String>,
    /// The files reported as not loading, with why.
    bad_files: HashSet<(String, String)>,
}

enum Found<'a> {
    Builtin(&'static builtin::Builtin),
    Custom(&'a CustomTheme),
}

/// What a reply from the terminal asks of the session.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReplyEffect {
    /// Draw the theme again: the terminal's background or lightness changed.
    pub refresh: bool,
    /// Bytes for the terminal.
    pub write: String,
}

impl ThemeSession {
    pub fn new(settings: ThemeSettings, background: Option<Rgb>) -> ThemeSession {
        ThemeSession {
            settings,
            customs: Vec::new(),
            background,
            reported_light: None,
            appearance_reports: false,
            canvas: None,
            missing: HashSet::new(),
            bad_files: HashSet::new(),
        }
    }

    /// The terminal's own background is light. A terminal that never said is dark.
    pub fn terminal_light(&self) -> bool {
        self.reported_light
            .or(self.background.map(is_light))
            .unwrap_or(false)
    }

    /// The theme `choice` names, if it names one that exists.
    fn find(&self, choice: &Choice) -> Option<Found<'_>> {
        match choice {
            Choice::Auto => None,
            Choice::Builtin(slug) => builtin::find(slug).map(Found::Builtin),
            Choice::Custom(slug) => self
                .customs
                .iter()
                .find(|c| c.slug == *slug)
                .map(Found::Custom),
        }
    }

    fn build(&self, choice: &Choice) -> Option<Theme> {
        Some(match self.find(choice)? {
            Found::Builtin(b) => b.build(self.background, tints()),
            Found::Custom(c) => c.build(self.background, tints()),
        })
    }

    /// The name the picker gives `choice`.
    pub fn label(&self, choice: &Choice) -> String {
        match (choice, self.find(choice)) {
            (Choice::Auto, _) => "Auto (match terminal)".into(),
            (_, Some(Found::Builtin(b))) => b.name.into(),
            (_, Some(Found::Custom(c))) => c.name.clone(),
            (_, None) => choice.key(),
        }
    }

    /// The theme `choice` draws in, Auto picking `light` or `dark`, and a notice for a
    /// custom theme it could not use. That one falls back to Auto, then to the Prism
    /// colours for the terminal's lightness.
    pub fn theme_for(
        &mut self,
        choice: &Choice,
        light: &Choice,
        dark: &Choice,
    ) -> (Theme, Vec<String>) {
        let paired = if self.terminal_light() { light } else { dark };
        let concrete = if *choice == Choice::Auto {
            paired
        } else {
            choice
        };
        let mut tries = vec![concrete];
        if *choice != Choice::Auto {
            tries.push(paired);
        }
        let mut notices = Vec::new();
        for (i, candidate) in tries.iter().enumerate() {
            if let Some(theme) = self.build(candidate) {
                if let Choice::Custom(slug) = candidate {
                    self.missing.remove(slug);
                }
                return (theme, notices);
            }
            let Choice::Custom(slug) = candidate else {
                continue;
            };
            let fallback = if i == 0 && tries.len() > 1 {
                "Auto".to_string()
            } else {
                self.label(&Choice::Builtin(if self.terminal_light() {
                    "light"
                } else {
                    "dark"
                }))
            };
            if self.missing.insert(slug.clone()) {
                notices.push(format!(
                    "The theme ~/.prism/themes/{slug}.json is missing or does not load, so Prism uses {fallback}."
                ));
            }
        }
        (
            Theme::standard(self.terminal_light(), self.background, tints()),
            notices,
        )
    }

    /// The theme `custom` draws in, saved or not.
    pub fn draft(&self, custom: &CustomTheme) -> Theme {
        custom.build(self.background, tints())
    }

    /// The theme the settings choose.
    pub fn current(&mut self) -> (Theme, Vec<String>) {
        let ThemeSettings { theme, light, dark } = self.settings.clone();
        self.theme_for(&theme, &light, &dark)
    }

    /// Draw with `theme` from the next frame on. Returns the bytes that set the
    /// terminal's colours for it.
    pub fn show(&mut self, theme: Theme) -> String {
        let write = repaint(self.canvas, theme.canvas);
        self.canvas = theme.canvas;
        if *theme::theme() != theme {
            theme::set(theme);
        }
        write
    }

    /// Take the custom themes that loaded. Returns a notice for each file that did not
    /// load and was not reported yet.
    pub fn set_customs(&mut self, loaded: Loaded) -> Vec<String> {
        self.customs = loaded.themes;
        let bad: HashSet<(String, String)> = loaded.errors.into_iter().collect();
        let mut notices: Vec<String> = bad
            .difference(&self.bad_files)
            .map(|(file, error)| {
                format!("~/.prism/themes/{file} is not a theme Prism can load: {error}")
            })
            .collect();
        notices.sort();
        self.bad_files = bad;
        notices
    }

    pub fn on_reply(&mut self, reply: Reply) -> ReplyEffect {
        match reply {
            Reply::Background(rgb) => {
                self.background = Some(rgb);
                self.reported_light = None;
                ReplyEffect {
                    refresh: true,
                    write: String::new(),
                }
            }
            Reply::Appearance { light } => {
                self.reported_light = Some(light);
                // Behind a theme's own background the terminal would answer with that one.
                let write = if self.canvas.is_none() {
                    QUERY_BACKGROUND.into()
                } else {
                    String::new()
                };
                ReplyEffect {
                    refresh: true,
                    write,
                }
            }
            Reply::Reports(on) => {
                self.appearance_reports = on;
                ReplyEffect::default()
            }
            // A terminal without appearance reports is asked again when it regains focus,
            // with its own colours back so its answer is its own background. Only a
            // terminal that answered before is asked, since the reply puts the theme back.
            Reply::FocusIn if !self.appearance_reports && self.background.is_some() => {
                let mut write = repaint(self.canvas, None);
                self.canvas = None;
                write.push_str(QUERY_BACKGROUND);
                ReplyEffect {
                    refresh: false,
                    write,
                }
            }
            Reply::FocusIn => ReplyEffect::default(),
        }
    }

    /// The terminal shows the active theme's colours, not its own.
    pub fn painted(&self) -> bool {
        self.canvas.is_some()
    }

    /// The bytes that hand the terminal to another program: its own colours, no reports.
    pub fn suspend(&self) -> String {
        let mut out = reports_off().to_string();
        out.push_str(&repaint(self.canvas, None));
        out
    }

    /// The bytes that take the terminal back from another program. A terminal that makes
    /// appearance reports is asked for its appearance, since it may have turned light
    /// or dark while the reports were off.
    pub fn resume(&self) -> String {
        let mut out = reports_on().to_string();
        if self.appearance_reports {
            out.push_str(QUERY_APPEARANCE);
        }
        out.push_str(&repaint(None, self.canvas));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::style::Color;

    fn custom(slug: &str, base: &str) -> CustomTheme {
        CustomTheme {
            slug: slug.into(),
            name: slug.into(),
            base: builtin::find(base).unwrap(),
            overrides: vec![("accent".into(), "#010203".into())],
        }
    }

    #[test]
    fn auto_picks_the_pair_by_the_terminal_background() {
        let settings = ThemeSettings {
            light: Choice::Builtin("solarized-light"),
            dark: Choice::Builtin("tokyo-night"),
            ..ThemeSettings::default()
        };
        let mut session = ThemeSession::new(settings, Some((250, 250, 250)));
        assert_eq!(
            session.current().0.canvas.unwrap().background,
            (0xfd, 0xf6, 0xe3)
        );
        session.on_reply(Reply::Appearance { light: false });
        assert_eq!(
            session.current().0.canvas.unwrap().background,
            (0x1a, 0x1b, 0x26)
        );
        session.on_reply(Reply::Background((255, 255, 255)));
        assert!(session.current().0.light);
    }

    #[test]
    fn a_terminal_that_never_answers_gets_the_dark_theme() {
        let mut session = ThemeSession::new(ThemeSettings::default(), None);
        assert!(!session.current().0.light);
    }

    #[test]
    fn a_missing_custom_theme_falls_back_to_auto_and_says_so_once() {
        let settings = ThemeSettings {
            theme: Choice::Custom("dusk".into()),
            ..ThemeSettings::default()
        };
        let mut session = ThemeSession::new(settings, None);
        let (theme, notices) = session.current();
        assert_eq!(theme, Theme::for_background(None, tints()));
        assert_eq!(notices.len(), 1);
        assert!(notices[0].contains("so Prism uses Auto"));
        assert!(session.current().1.is_empty());
        session.set_customs(Loaded {
            themes: vec![custom("dusk", "dark")],
            errors: Vec::new(),
        });
        assert_eq!(session.current().0.accent, Color::Rgb(1, 2, 3));
    }

    #[test]
    fn a_bad_file_is_reported_once() {
        let mut session = ThemeSession::new(ThemeSettings::default(), None);
        let bad = || Loaded {
            themes: Vec::new(),
            errors: vec![("x.json".into(), "EOF".into())],
        };
        assert_eq!(session.set_customs(bad()).len(), 1);
        assert!(session.set_customs(bad()).is_empty());
    }

    #[test]
    fn regaining_focus_asks_only_a_terminal_without_appearance_reports() {
        let mut session = ThemeSession::new(ThemeSettings::default(), Some((0, 0, 0)));
        assert!(
            session
                .on_reply(Reply::FocusIn)
                .write
                .ends_with(QUERY_BACKGROUND)
        );
        session.on_reply(Reply::Reports(true));
        assert_eq!(session.on_reply(Reply::FocusIn), ReplyEffect::default());
    }

    #[test]
    fn regaining_focus_keeps_the_theme_on_a_terminal_that_never_named_its_background() {
        let mut session = ThemeSession::new(ThemeSettings::default(), None);
        let tokyo = builtin::find("tokyo-night").unwrap().build(None, true);
        // Not `show`, which sets the process-wide theme that parallel tests draw with.
        session.canvas = tokyo.canvas;
        assert_eq!(session.on_reply(Reply::FocusIn), ReplyEffect::default());
        assert!(session.painted());
    }

    #[test]
    fn taking_the_terminal_back_asks_for_its_appearance_only_if_it_reports_one() {
        let mut session = ThemeSession::new(ThemeSettings::default(), None);
        assert!(!session.resume().contains(QUERY_APPEARANCE));
        session.on_reply(Reply::Reports(true));
        assert!(session.resume().contains(QUERY_APPEARANCE));
    }

    #[test]
    fn an_appearance_report_behind_a_theme_background_asks_nothing() {
        let mut session = ThemeSession::new(ThemeSettings::default(), None);
        let dracula = builtin::find("dracula").unwrap().build(None, true);
        session.canvas = dracula.canvas;
        let effect = session.on_reply(Reply::Appearance { light: true });
        assert!(effect.refresh);
        assert!(effect.write.is_empty());
        assert!(session.terminal_light());
    }
}
