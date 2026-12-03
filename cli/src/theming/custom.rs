//! Custom themes: one JSON file each in `~/.prism/themes/`, named for its slug.
//!
//! A file names a built-in `base` and the colours it overrides; every other colour
//! is the base's. An unknown token or a value that is not a colour is skipped, and
//! the rest of the theme applies.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use super::builtin;
use crate::config::home_dir;
use crate::term::style::Color;
use crate::term::theme::{Rgb, Theme};

/// The colours a custom theme can set, in the order the editor lists them.
pub const TOKENS: &[&str] = &[
    "accent", "other", "ok", "err", "warn", "info", "code", "dim", "faint", "band", "card",
    "selected",
];

/// The base when a file names none, or one Prism does not ship.
pub const DEFAULT_BASE: &str = "dark";

#[derive(Clone, Debug, PartialEq)]
pub struct CustomTheme {
    pub slug: String,
    pub name: String,
    /// The slug of a built-in theme.
    pub base: String,
    /// Each token the file sets, and its value as written.
    pub overrides: Vec<(String, String)>,
}

/// The custom themes that loaded, sorted by name, and the files that did not.
#[derive(Debug, Default)]
pub struct Loaded {
    pub themes: Vec<CustomTheme>,
    /// The file name and why it did not load.
    pub errors: Vec<(String, String)>,
}

pub fn themes_dir() -> PathBuf {
    home_dir().join(".prism").join("themes")
}

/// Every `*.json` file in `dir`. A missing folder holds no themes.
pub fn load(dir: &Path) -> Loaded {
    let mut loaded = Loaded::default();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return loaded;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    paths.sort();
    for path in paths {
        let file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let Some(slug) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|raw| parse(slug, &raw));
        match parsed {
            Ok(theme) => loaded.themes.push(theme),
            Err(error) => loaded.errors.push((file, error)),
        }
    }
    loaded
        .themes
        .sort_by_key(|t| (t.name.to_lowercase(), t.slug.clone()));
    loaded
}

/// The theme a file holds, or why it is not one: it is not JSON, or not a JSON object.
pub fn parse(slug: &str, raw: &str) -> Result<CustomTheme, String> {
    let value: Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let Value::Object(obj) = value else {
        return Err("it must hold a JSON object".into());
    };
    let text = |key: &str| {
        obj.get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let base = text("base")
        .filter(|b| builtin::find(b).is_some())
        .unwrap_or(DEFAULT_BASE);
    let overrides = obj
        .get("overrides")
        .and_then(Value::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    Ok(CustomTheme {
        slug: slug.to_string(),
        name: text("name").unwrap_or(slug).to_string(),
        base: base.to_string(),
        overrides,
    })
}

/// `#rrggbb`, `#rgb`, `ansi256(n)` or `ansi:<name>`, one of the 16 ANSI names such as `red` or `cyanBright`.
pub fn parse_color(value: &str) -> Option<Color> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        return parse_hex(hex).map(|(r, g, b)| Color::Rgb(r, g, b));
    }
    if let Some(n) = value
        .strip_prefix("ansi256(")
        .and_then(|v| v.strip_suffix(')'))
    {
        return n.trim().parse::<u8>().ok().map(Color::Palette);
    }
    let name = value.strip_prefix("ansi:")?;
    const NAMES: [&str; 8] = [
        "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
    ];
    let (base, bright) = match name.strip_suffix("Bright") {
        Some(base) => (base, 8),
        None => (name, 0),
    };
    let index = NAMES.iter().position(|n| *n == base)? as u8;
    Some(Color::Basic(index + bright))
}

fn parse_hex(hex: &str) -> Option<Rgb> {
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
    match hex.len() {
        6 => Some((digit(0, 2)?, digit(2, 2)?, digit(4, 2)?)),
        3 => {
            let short = |i: usize| digit(i, 1).map(|d| d * 17);
            Some((short(0)?, short(1)?, short(2)?))
        }
        _ => None,
    }
}

impl CustomTheme {
    /// The base theme with this theme's colours in place of its own.
    pub fn build(&self, background: Option<Rgb>, tints: bool) -> Theme {
        let base = builtin::find(&self.base).or_else(|| builtin::find(DEFAULT_BASE));
        let mut theme = base.map_or_else(
            || Theme::for_background(background, tints),
            |b| b.build(background, tints),
        );
        for (token, value) in &self.overrides {
            if let Some(color) = parse_color(value) {
                set_token(&mut theme, token, color);
            }
        }
        theme
    }

    pub fn to_json(&self) -> String {
        let mut overrides = Map::new();
        for (token, value) in &self.overrides {
            overrides.insert(token.clone(), Value::String(value.clone()));
        }
        let mut obj = Map::new();
        obj.insert("name".into(), Value::String(self.name.clone()));
        obj.insert("base".into(), Value::String(self.base.clone()));
        obj.insert("overrides".into(), Value::Object(overrides));
        let mut text = serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_default();
        text.push('\n');
        text
    }
}

/// Set one token of `theme`. An unknown token changes nothing.
pub fn set_token(theme: &mut Theme, token: &str, color: Color) {
    match token {
        "accent" => theme.accent = color,
        "other" => theme.other = color,
        "ok" => theme.ok = color,
        "err" => theme.err = color,
        "warn" => theme.warn = color,
        "info" => theme.info = color,
        "code" => theme.code = color,
        "dim" => theme.dim = color,
        "faint" => theme.faint = color,
        "band" => theme.band = Some(color),
        "card" => theme.card = Some(color),
        "selected" => theme.selected = Some(color),
        _ => {}
    }
}

/// The colour `theme` draws `token` in, if it draws one.
pub fn token_color(theme: &Theme, token: &str) -> Option<Color> {
    match token {
        "accent" => Some(theme.accent),
        "other" => Some(theme.other),
        "ok" => Some(theme.ok),
        "err" => Some(theme.err),
        "warn" => Some(theme.warn),
        "info" => Some(theme.info),
        "code" => Some(theme.code),
        "dim" => Some(theme.dim),
        "faint" => Some(theme.faint),
        "band" => theme.band,
        "card" => theme.card,
        "selected" => theme.selected,
        _ => None,
    }
}

/// Write `theme` to its file in `dir`, through a temporary file so a reader never sees half of it.
pub fn save(dir: &Path, theme: &CustomTheme) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.json", theme.slug));
    let temp = dir.join(format!(".{}.json.tmp", theme.slug));
    std::fs::write(&temp, theme.to_json())?;
    std::fs::rename(&temp, &path)
}

/// A file name for a new theme called `name`: its letters and digits, joined by
/// hyphens, with a number added while `taken` says the name is in use.
pub fn new_slug(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut base = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            base.push(c);
        } else if !base.is_empty() && !base.ends_with('-') {
            base.push('-');
        }
    }
    let base = match base.trim_end_matches('-') {
        "" => "theme".to_string(),
        b => b.to_string(),
    };
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|s| !taken(s))
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_colour_forms() {
        assert_eq!(parse_color("#bd93f9"), Some(Color::Rgb(0xbd, 0x93, 0xf9)));
        assert_eq!(parse_color("#fa0"), Some(Color::Rgb(0xff, 0xaa, 0x00)));
        assert_eq!(parse_color("ansi256(208)"), Some(Color::Palette(208)));
        assert_eq!(parse_color("ansi:red"), Some(Color::Basic(1)));
        assert_eq!(parse_color("ansi:cyanBright"), Some(Color::Basic(14)));
        for bad in ["bd93f9", "#bd93f", "ansi256(300)", "ansi:orange", "#ggg"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
    }

    #[test]
    fn overrides_apply_over_the_base_and_bad_ones_are_skipped() {
        let theme = parse(
            "dusk",
            r##"{"name":"Dusk","base":"dracula","overrides":{"accent":"#010203","err":"nope","sky":"#ffffff"}}"##,
        )
        .unwrap();
        let built = theme.build(None, true);
        let base = builtin::find("dracula").unwrap().build(None, true);
        assert_eq!(built.accent, Color::Rgb(1, 2, 3));
        assert_eq!(built.err, base.err);
        assert_eq!(built.canvas, base.canvas);
    }

    #[test]
    fn a_missing_or_unknown_base_is_dark() {
        let theme = parse("x", r#"{"base":"auto"}"#).unwrap();
        assert_eq!((theme.base.as_str(), theme.name.as_str()), ("dark", "x"));
        assert!(parse("x", "{oops").is_err());
        assert!(parse("x", "[]").is_err());
    }

    #[test]
    fn one_bad_file_hides_no_other_theme() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("good.json"), r#"{"name":"Good"}"#).unwrap();
        std::fs::write(dir.path().join("bad.json"), "{").unwrap();
        std::fs::write(dir.path().join("notes.txt"), "{").unwrap();
        let loaded = load(dir.path());
        assert_eq!(loaded.themes.len(), 1);
        assert_eq!(loaded.themes[0].name, "Good");
        assert_eq!(loaded.errors.len(), 1);
        assert_eq!(loaded.errors[0].0, "bad.json");
    }

    #[test]
    fn a_saved_theme_loads_back_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let theme = CustomTheme {
            slug: "dusk".into(),
            name: "Dusk".into(),
            base: "tokyo-night".into(),
            overrides: vec![("accent".into(), "#bd93f9".into())],
        };
        save(dir.path(), &theme).unwrap();
        assert_eq!(load(dir.path()).themes, vec![theme]);
    }

    #[test]
    fn a_new_slug_avoids_the_names_in_use() {
        assert_eq!(new_slug("My Dusk!", |_| false), "my-dusk");
        assert_eq!(new_slug("Dusk", |s| s == "dusk"), "dusk-2");
        assert_eq!(new_slug("!!", |_| false), "theme");
    }
}
