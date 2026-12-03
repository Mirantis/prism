//! The colours every screen draws with, and the theme the session uses now.
//!
//! A screen reads the active theme on every frame, so setting another one recolours
//! the next frame. The revision counts the themes set, so a cache of drawn lines
//! keyed on it lays them out again after a change. The tints behind your messages,
//! cards and the selected row are mixed a few percent from the background, so they
//! suit any theme. A terminal with fewer than 256 colours gets no tints: the glyphs
//! mark every row.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, RwLock};

use crate::term::style::{Color, Style, color_level};

pub type Rgb = (u8, u8, u8);

/// The six stops of `web/public/prism-logo.svg`, from the top right to the bottom left.
pub const SPECTRUM: [u32; 6] = [0xE04150, 0xFFA545, 0xE98F46, 0xE03256, 0xB62C7F, 0x5C6CC3];
/// Where each stop sits on the gradient, as the SVG places it.
pub const SPECTRUM_OFFSETS: [f64; 6] = [0.0, 0.225962, 0.456731, 0.658969, 0.816946, 1.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub light: bool,
    /// The agent's glyph, the prompt, the heartbeat.
    pub accent: Color,
    /// Another person or another agent.
    pub other: Color,
    pub ok: Color,
    pub err: Color,
    pub warn: Color,
    /// Hunk headers, files, the bars of a chart.
    pub info: Color,
    /// Inline code.
    pub code: Color,
    /// Secondary text.
    pub dim: Color,
    /// Rules and the quietest hints.
    pub faint: Color,
    /// Behind your messages.
    pub band: Option<Color>,
    /// Behind a question card or a generated UI.
    pub card: Option<Color>,
    /// Behind the selected row of a list.
    pub selected: Option<Color>,
    /// Behind an added and a removed diff line.
    pub added: Option<Color>,
    pub removed: Option<Color>,
    /// The terminal's default background and foreground while the theme is active,
    /// for a theme that brings its own.
    pub canvas: Option<Canvas>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Canvas {
    pub background: Rgb,
    pub foreground: Rgb,
}

/// The text colours of a theme, as `#rrggbb` values.
pub struct Hues {
    pub accent: Rgb,
    pub other: Rgb,
    pub ok: Rgb,
    pub err: Rgb,
    pub warn: Rgb,
    pub info: Rgb,
    pub code: Rgb,
    pub dim: Rgb,
    pub faint: Rgb,
}

pub const DARK_BG: Rgb = (0x15, 0x14, 0x1b);
pub const LIGHT_BG: Rgb = (0xfb, 0xfa, 0xf8);

pub fn rgb(c: Rgb) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// `a` moved `t` of the way to `b`.
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let ch = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    (ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

pub const fn hex(v: u32) -> Rgb {
    ((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Relative luminance, 0 to 1.
fn luminance(c: Rgb) -> f64 {
    (0.2126 * c.0 as f64 + 0.7152 * c.1 as f64 + 0.0722 * c.2 as f64) / 255.0
}

/// A background light enough to take the light colours.
pub fn is_light(background: Rgb) -> bool {
    luminance(background) > 0.5
}

/// The background the tints of a theme drawn on the terminal's own are mixed from:
/// the terminal's, when it has the theme's lightness.
pub fn standard_bg(light: bool, background: Option<Rgb>) -> Rgb {
    background
        .filter(|b| is_light(*b) == light)
        .unwrap_or(if light { LIGHT_BG } else { DARK_BG })
}

impl Theme {
    /// The colours `hues` on `bg`, with the tints mixed from `bg`.
    pub fn from_hues(light: bool, bg: Rgb, h: &Hues, tints: bool, canvas: Option<Canvas>) -> Theme {
        let toward = if light {
            (0x20, 0x1c, 0x30)
        } else {
            (0xff, 0xff, 0xff)
        };
        let tint = |t: f64| tints.then(|| rgb(mix(bg, toward, t)));
        let over = |c: Rgb, t: f64| tints.then(|| rgb(mix(bg, c, t)));
        let (band, card, selected, removed) = if light {
            (0.06, 0.035, 0.1, 0.14)
        } else {
            (0.075, 0.045, 0.12, 0.16)
        };
        Theme {
            light,
            accent: rgb(h.accent),
            other: rgb(h.other),
            ok: rgb(h.ok),
            err: rgb(h.err),
            warn: rgb(h.warn),
            info: rgb(h.info),
            code: rgb(h.code),
            dim: rgb(h.dim),
            faint: rgb(h.faint),
            band: tint(band),
            card: tint(card),
            selected: tint(selected),
            added: over(h.ok, 0.16),
            removed: over(h.err, removed),
            canvas,
        }
    }

    /// The Prism colours, light or dark, with the tints mixed from the terminal's
    /// background when it has that lightness.
    pub fn standard(light: bool, background: Option<Rgb>, tints: bool) -> Theme {
        let hues = if light { &LIGHT } else { &DARK };
        Theme::from_hues(light, standard_bg(light, background), hues, tints, None)
    }

    /// The Prism colours for a terminal with `background`, or the dark ones when it did not say.
    pub fn for_background(background: Option<Rgb>, tints: bool) -> Theme {
        Theme::standard(background.is_some_and(is_light), background, tints)
    }
}

const DARK: Hues = Hues {
    accent: hex(0xef5a78),
    other: hex(0xffb267),
    ok: hex(0x58c98e),
    err: hex(0xf2685a),
    warn: hex(0xe8b43a),
    info: hex(0x8a98e6),
    code: hex(0xf4a77a),
    dim: hex(0x9893a8),
    faint: hex(0x5e5a6e),
};

const LIGHT: Hues = Hues {
    accent: hex(0xc42346),
    other: hex(0xa85a00),
    ok: hex(0x1d8a52),
    err: hex(0xc8372a),
    warn: hex(0x946400),
    info: hex(0x4352a8),
    code: hex(0xa4501a),
    dim: hex(0x66627a),
    faint: hex(0xa5a1b3),
};

/// The terminal draws 256 colours or more, so the tints show.
pub fn tints() -> bool {
    color_level() >= 2
}

static DEFAULT: LazyLock<Arc<Theme>> =
    LazyLock::new(|| Arc::new(Theme::for_background(None, tints())));
static ACTIVE: RwLock<Option<Arc<Theme>>> = RwLock::new(None);
static REVISION: AtomicU64 = AtomicU64::new(0);

/// Draw with `theme` from the next frame on.
pub fn set(theme: Theme) {
    *ACTIVE.write().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(theme));
    REVISION.fetch_add(1, Ordering::Relaxed);
}

pub fn theme() -> Arc<Theme> {
    let active = ACTIVE.read().unwrap_or_else(|e| e.into_inner());
    active.clone().unwrap_or_else(|| DEFAULT.clone())
}

/// How many themes have been set: a cached drawing keyed on it is in the colours of now.
pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

/// The colour of the logo's gradient at `t`, 0 at the top right to 1 at the bottom left.
pub fn spectrum_at(t: f64) -> Rgb {
    let t = t.clamp(0.0, 1.0);
    for i in 1..SPECTRUM.len() {
        let (t0, t1) = (SPECTRUM_OFFSETS[i - 1], SPECTRUM_OFFSETS[i]);
        if t <= t1 {
            let f = if t1 > t0 { (t - t0) / (t1 - t0) } else { 0.0 };
            return mix(hex(SPECTRUM[i - 1]), hex(SPECTRUM[i]), f);
        }
    }
    hex(SPECTRUM[SPECTRUM.len() - 1])
}

// Shorthands for the styles the screens repeat.

pub fn dim() -> Style {
    Style::new().fg(theme().dim)
}

pub fn faint() -> Style {
    Style::new().fg(theme().faint)
}

pub fn accent() -> Style {
    Style::new().fg(theme().accent)
}

pub fn ok() -> Style {
    Style::new().fg(theme().ok)
}

pub fn err() -> Style {
    Style::new().fg(theme().err)
}

pub fn warn() -> Style {
    Style::new().fg(theme().warn)
}

pub fn info() -> Style {
    Style::new().fg(theme().info)
}

pub fn other() -> Style {
    Style::new().fg(theme().other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_light_background_takes_the_light_set() {
        assert!(Theme::for_background(Some((250, 250, 248)), true).light);
        assert!(!Theme::for_background(Some((20, 20, 28)), true).light);
        assert!(!Theme::for_background(None, true).light);
    }

    #[test]
    fn tints_are_mixed_from_the_background() {
        let theme = Theme::for_background(Some((0, 0, 0)), true);
        assert_eq!(theme.band, Some(Color::Rgb(19, 19, 19)));
    }

    #[test]
    fn a_background_of_the_other_lightness_does_not_tint() {
        let theme = Theme::standard(true, Some((0, 0, 0)), true);
        assert_eq!(
            theme.band,
            Some(rgb(mix(LIGHT_BG, (0x20, 0x1c, 0x30), 0.06)))
        );
    }

    #[test]
    fn fewer_than_256_colours_draw_no_tints() {
        let theme = Theme::for_background(Some((0, 0, 0)), false);
        assert_eq!((theme.band, theme.card, theme.selected), (None, None, None));
    }

    #[test]
    fn the_spectrum_runs_through_the_logo_stops() {
        assert_eq!(spectrum_at(0.0), (0xE0, 0x41, 0x50));
        assert_eq!(spectrum_at(1.0), (0x5C, 0x6C, 0xC3));
        assert_eq!(spectrum_at(SPECTRUM_OFFSETS[3]), (0xE0, 0x32, 0x56));
    }
}
