//! The themes Prism ships, in the order the picker lists them.
//!
//! The ANSI themes and Terminal name only the terminal's 16 colours, so they follow
//! the palette the terminal has. A named theme sets the terminal's background and
//! foreground to its own while it is active, so its colours sit on the background
//! they were made for.

use super::palettes::{self, Palette};
use crate::term::style::Color;
use crate::term::theme::{Canvas, Hues, Rgb, Theme, hex, is_light, mix, standard_bg};

enum Kind {
    /// The Prism colours.
    Standard,
    /// The Prism colours with blue and orange in place of green and red.
    Colorblind,
    /// The terminal's bright colours on a dark background, or its normal ones on a light one.
    Ansi,
    /// The terminal's own colours, whatever its background.
    Terminal,
    Palette(&'static Palette),
    /// A dark palette's colours, darkened to read on a light background.
    LightOf(&'static Palette),
}

pub struct Builtin {
    pub slug: &'static str,
    pub name: &'static str,
    light: bool,
    kind: Kind,
}

/// Two built-in themes are the same theme when their slugs are.
impl PartialEq for Builtin {
    fn eq(&self, other: &Builtin) -> bool {
        self.slug == other.slug
    }
}

impl std::fmt::Debug for Builtin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.slug)
    }
}

const fn theme(slug: &'static str, name: &'static str, light: bool, kind: Kind) -> Builtin {
    Builtin {
        slug,
        name,
        light,
        kind,
    }
}

pub const BUILTINS: &[Builtin] = &[
    theme(
        "terminal",
        "Terminal (native shell colours)",
        false,
        Kind::Terminal,
    ),
    theme("dark", "Dark mode", false, Kind::Standard),
    theme("light", "Light mode", true, Kind::Standard),
    theme(
        "dark-colorblind",
        "Dark mode (colour-blind friendly)",
        false,
        Kind::Colorblind,
    ),
    theme(
        "light-colorblind",
        "Light mode (colour-blind friendly)",
        true,
        Kind::Colorblind,
    ),
    theme(
        "dark-ansi",
        "Dark mode (ANSI colours only)",
        false,
        Kind::Ansi,
    ),
    theme(
        "light-ansi",
        "Light mode (ANSI colours only)",
        true,
        Kind::Ansi,
    ),
    theme(
        "tokyo-night",
        "Tokyo Night",
        false,
        Kind::Palette(&palettes::TOKYO_NIGHT),
    ),
    theme(
        "tokyo-night-day",
        "Tokyo Night Day",
        true,
        Kind::Palette(&palettes::TOKYO_NIGHT_DAY),
    ),
    theme(
        "solarized-dark",
        "Solarized Dark",
        false,
        Kind::Palette(&palettes::SOLARIZED_DARK),
    ),
    theme(
        "solarized-light",
        "Solarized Light",
        true,
        Kind::Palette(&palettes::SOLARIZED_LIGHT),
    ),
    theme(
        "apprentice",
        "Apprentice",
        false,
        Kind::Palette(&palettes::APPRENTICE),
    ),
    theme(
        "apprentice-light",
        "Apprentice Light",
        true,
        Kind::LightOf(&palettes::APPRENTICE),
    ),
    theme(
        "catppuccin-mocha",
        "Catppuccin Mocha",
        false,
        Kind::Palette(&palettes::CATPPUCCIN_MOCHA),
    ),
    theme(
        "catppuccin-latte",
        "Catppuccin Latte",
        true,
        Kind::Palette(&palettes::CATPPUCCIN_LATTE),
    ),
    theme(
        "tomorrow-night",
        "Tomorrow Night",
        false,
        Kind::Palette(&palettes::TOMORROW_NIGHT),
    ),
    theme(
        "tomorrow",
        "Tomorrow",
        true,
        Kind::Palette(&palettes::TOMORROW),
    ),
    theme(
        "seoul256-dark",
        "seoul256 Dark",
        false,
        Kind::Palette(&palettes::SEOUL256_DARK),
    ),
    theme(
        "seoul256-light",
        "seoul256 Light",
        true,
        Kind::Palette(&palettes::SEOUL256_LIGHT),
    ),
    theme(
        "posterpole",
        "Posterpole",
        false,
        Kind::Palette(&palettes::POSTERPOLE),
    ),
    theme(
        "posterpole-light",
        "Posterpole Light",
        true,
        Kind::LightOf(&palettes::POSTERPOLE),
    ),
    theme(
        "dracula",
        "Dracula",
        false,
        Kind::Palette(&palettes::DRACULA),
    ),
    theme(
        "alucard",
        "Alucard (Dracula light)",
        true,
        Kind::Palette(&palettes::ALUCARD),
    ),
];

/// Dark mode, the Prism colours on a dark background.
pub const DARK: &Builtin = &BUILTINS[1];

pub fn find(slug: &str) -> Option<&'static Builtin> {
    BUILTINS.iter().find(|b| b.slug == slug)
}

const DARK_COLORBLIND: Hues = Hues {
    accent: hex(0xef5a78),
    other: hex(0xcc79a7),
    ok: hex(0x56b4e9),
    err: hex(0xe69f00),
    warn: hex(0xf0e442),
    info: hex(0x8a98e6),
    code: hex(0x9ad0f5),
    dim: hex(0x9893a8),
    faint: hex(0x5e5a6e),
};

const LIGHT_COLORBLIND: Hues = Hues {
    accent: hex(0xc42346),
    other: hex(0xa0507a),
    ok: hex(0x0072b2),
    err: hex(0xd55e00),
    warn: hex(0x946400),
    info: hex(0x4352a8),
    code: hex(0x3a7ca5),
    dim: hex(0x66627a),
    faint: hex(0xa5a1b3),
};

impl Builtin {
    /// The theme in a terminal with `background`, with tints when the terminal draws them.
    pub fn build(&self, background: Option<Rgb>, tints: bool) -> Theme {
        match self.kind {
            Kind::Standard => Theme::standard(self.light, background, tints),
            Kind::Colorblind => {
                let hues = if self.light {
                    &LIGHT_COLORBLIND
                } else {
                    &DARK_COLORBLIND
                };
                let bg = standard_bg(self.light, background);
                Theme::from_hues(self.light, bg, hues, tints, None)
            }
            Kind::Ansi => ansi(self.light),
            Kind::Terminal => terminal(background.is_some_and(is_light)),
            Kind::Palette(p) => from_palette(hex(p.bg), hex(p.fg), &p.ansi.map(hex), tints),
            Kind::LightOf(p) => {
                let bg = mix(hex(p.bg), (0xff, 0xff, 0xff), 0.94);
                let ansi = p.ansi.map(|c| readable_on(hex(c), bg));
                from_palette(bg, hex(p.bg), &ansi, tints)
            }
        }
    }
}

/// A theme from a terminal palette: the normal colours for the text, the background
/// and foreground for the terminal, and the grey steps between them.
fn from_palette(bg: Rgb, fg: Rgb, ansi: &[Rgb; 16], tints: bool) -> Theme {
    let hues = Hues {
        accent: ansi[5],
        other: ansi[3],
        ok: ansi[2],
        err: ansi[1],
        warn: ansi[3],
        info: ansi[4],
        code: ansi[6],
        dim: mix(bg, fg, 0.7),
        faint: mix(bg, fg, 0.4),
    };
    let canvas = Canvas {
        background: bg,
        foreground: fg,
    };
    Theme::from_hues(is_light(bg), bg, &hues, tints, Some(canvas))
}

fn ansi(light: bool) -> Theme {
    let c = Color::Basic;
    let (accent, ok, err, warn, info, code, dim, faint) = if light {
        // ANSI 7 is near white, so faint takes ANSI 8 as dim does.
        (c(5), c(2), c(1), c(3), c(4), c(6), c(8), c(8))
    } else {
        (c(13), c(10), c(9), c(11), c(12), c(14), c(7), c(8))
    };
    Theme {
        light,
        accent,
        other: c(3),
        ok,
        err,
        warn,
        info,
        code,
        dim,
        faint,
        band: None,
        card: None,
        selected: None,
        added: None,
        removed: None,
        canvas: None,
    }
}

fn terminal(light: bool) -> Theme {
    Theme {
        light,
        accent: Color::Magenta,
        other: Color::Yellow,
        ok: Color::Green,
        err: Color::Red,
        warn: Color::Yellow,
        info: Color::Blue,
        code: Color::Cyan,
        dim: Color::Gray,
        faint: Color::Gray,
        band: None,
        card: None,
        selected: None,
        added: None,
        removed: None,
        canvas: None,
    }
}

/// The WCAG relative luminance.
fn relative_luminance(c: Rgb) -> f64 {
    let linear = |v: u8| {
        let s = v as f64 / 255.0;
        if s <= 0.03928 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.0) + 0.7152 * linear(c.1) + 0.0722 * linear(c.2)
}

fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (relative_luminance(a), relative_luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `c` darkened in steps until it reads on `bg` at the WCAG AA ratio for text.
fn readable_on(c: Rgb, bg: Rgb) -> Rgb {
    (0..=20)
        .map(|step| mix(c, (0, 0, 0), step as f64 / 20.0))
        .find(|d| contrast(*d, bg) >= 4.5)
        .unwrap_or((0, 0, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_slug_is_unique_and_none_is_auto() {
        let mut slugs: Vec<&str> = BUILTINS.iter().map(|b| b.slug).collect();
        slugs.sort();
        slugs.dedup();
        assert_eq!(slugs.len(), BUILTINS.len());
        assert!(find("auto").is_none());
    }

    #[test]
    fn a_named_theme_sets_the_terminal_to_its_own_background() {
        let theme = find("dracula").unwrap().build(Some((255, 255, 255)), true);
        assert_eq!(
            theme.canvas,
            Some(Canvas {
                background: (0x28, 0x2a, 0x36),
                foreground: (0xf8, 0xf8, 0xf2)
            })
        );
        assert_eq!(theme.err, Color::Rgb(0xff, 0x55, 0x55));
        assert!(!theme.light);
        assert!(find("alucard").unwrap().build(None, true).light);
    }

    #[test]
    fn a_light_variant_of_a_dark_palette_reads_on_its_background() {
        let theme = find("apprentice-light").unwrap().build(None, true);
        let canvas = theme.canvas.unwrap();
        assert!(theme.light);
        assert!(is_light(canvas.background));
        for color in [
            theme.accent,
            theme.ok,
            theme.err,
            theme.warn,
            theme.info,
            theme.code,
        ] {
            let Color::Rgb(r, g, b) = color else {
                panic!("an RGB colour")
            };
            assert!(contrast((r, g, b), canvas.background) >= 4.5);
        }
    }

    #[test]
    fn the_ansi_themes_and_terminal_name_only_the_terminal_colours() {
        for slug in ["dark-ansi", "light-ansi", "terminal"] {
            let theme = find(slug).unwrap().build(Some((0, 0, 0)), true);
            let colors = [
                theme.accent,
                theme.other,
                theme.ok,
                theme.err,
                theme.warn,
                theme.info,
                theme.code,
                theme.dim,
                theme.faint,
            ];
            assert!(
                colors.iter().all(|c| !matches!(c, Color::Rgb(..))),
                "{slug}"
            );
            assert_eq!(theme.band.or(theme.card).or(theme.selected), None, "{slug}");
            assert_eq!(theme.canvas, None, "{slug}");
        }
    }

    #[test]
    fn the_colorblind_themes_use_no_red_or_green_for_states() {
        let theme = find("dark-colorblind").unwrap().build(None, true);
        assert_eq!(theme.ok, Color::Rgb(0x56, 0xb4, 0xe9));
        assert_eq!(theme.err, Color::Rgb(0xe6, 0x9f, 0x00));
    }

    #[test]
    fn dark_is_dark_mode() {
        assert_eq!(DARK.slug, "dark");
    }

    #[test]
    fn dark_and_light_keep_the_prism_colours() {
        let bg = Some((0x10, 0x10, 0x10));
        assert_eq!(
            find("dark").unwrap().build(bg, true),
            Theme::for_background(bg, true)
        );
    }
}
