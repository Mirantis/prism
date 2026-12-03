//! The theme settings: the theme, and the light and dark theme Auto picks between.
//! `settings.json` holds each as its slug, `auto`, or `custom:<slug>`.

use super::builtin;
use crate::config::PrismConfig;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// A light or dark theme, after the terminal's background.
    Auto,
    Builtin(&'static str),
    /// The file `~/.prism/themes/<slug>.json`.
    Custom(String),
}

impl Choice {
    pub fn parse(value: &str) -> Option<Choice> {
        if value == "auto" {
            return Some(Choice::Auto);
        }
        if let Some(slug) = value.strip_prefix("custom:") {
            return (!slug.is_empty()).then(|| Choice::Custom(slug.to_string()));
        }
        builtin::find(value).map(|b| Choice::Builtin(b.slug))
    }

    /// The value `settings.json` holds.
    pub fn key(&self) -> String {
        match self {
            Choice::Auto => "auto".into(),
            Choice::Builtin(slug) => (*slug).into(),
            Choice::Custom(slug) => format!("custom:{slug}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeSettings {
    pub theme: Choice,
    pub light: Choice,
    pub dark: Choice,
}

impl Default for ThemeSettings {
    fn default() -> Self {
        ThemeSettings {
            theme: Choice::Auto,
            light: Choice::Builtin("light"),
            dark: Choice::Builtin("dark"),
        }
    }
}

impl ThemeSettings {
    /// The settings `cfg` names, and a notice for each value that names no theme.
    pub fn from_config(cfg: &PrismConfig) -> (ThemeSettings, Vec<String>) {
        let defaults = ThemeSettings::default();
        let mut notices = Vec::new();
        let mut pick = |key: &str, value: &Option<String>, fallback: Choice, auto: bool| {
            let Some(value) = value else { return fallback };
            match Choice::parse(value) {
                Some(Choice::Auto) if !auto => {}
                Some(choice) => return choice,
                None => {}
            }
            notices.push(format!(
                "settings.json: \"{key}\" names no theme (\"{value}\"), so Prism uses {}.",
                fallback.key()
            ));
            fallback
        };
        let settings = ThemeSettings {
            theme: pick("theme", &cfg.theme, defaults.theme, true),
            light: pick("lightTheme", &cfg.light_theme, defaults.light, false),
            dark: pick("darkTheme", &cfg.dark_theme, defaults.dark, false),
        };
        (settings, notices)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_each_kind_of_value() {
        assert_eq!(Choice::parse("auto"), Some(Choice::Auto));
        assert_eq!(
            Choice::parse("tokyo-night"),
            Some(Choice::Builtin("tokyo-night"))
        );
        assert_eq!(
            Choice::parse("custom:dusk"),
            Some(Choice::Custom("dusk".into()))
        );
        assert_eq!(Choice::parse("custom:"), None);
        assert_eq!(Choice::parse("neon"), None);
        assert_eq!(Choice::Custom("dusk".into()).key(), "custom:dusk");
    }

    #[test]
    fn an_unknown_value_falls_back_with_a_notice() {
        let cfg = PrismConfig {
            theme: Some("neon".into()),
            dark_theme: Some("auto".into()),
            light_theme: Some("solarized-light".into()),
            ..PrismConfig::default()
        };
        let (settings, notices) = ThemeSettings::from_config(&cfg);
        assert_eq!(settings.theme, Choice::Auto);
        assert_eq!(settings.dark, Choice::Builtin("dark"));
        assert_eq!(settings.light, Choice::Builtin("solarized-light"));
        assert_eq!(notices.len(), 2);
    }
}
