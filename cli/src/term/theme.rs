//! The colours every screen draws with, chosen once for the terminal's background.
//!
//! The start-up probe asks the terminal for its background (OSC 11). A light one
//! takes the light set. The tints behind your messages, cards and the selected
//! row are mixed a few percent from that background, so they suit any theme. A
//! terminal with fewer than 256 colours gets no tints: the glyphs mark every row.

use std::sync::OnceLock;

use crate::term::style::{Color, Style, color_level};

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
}

const DARK_BG: (u8, u8, u8) = (0x15, 0x14, 0x1b);
const LIGHT_BG: (u8, u8, u8) = (0xfb, 0xfa, 0xf8);

fn rgb(c: (u8, u8, u8)) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// `a` moved `t` of the way to `b`.
pub fn mix(a: (u8, u8, u8), b: (u8, u8, u8), t: f64) -> (u8, u8, u8) {
    let ch = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
    (ch(a.0, b.0), ch(a.1, b.1), ch(a.2, b.2))
}

fn hex(v: u32) -> (u8, u8, u8) {
    ((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

/// Relative luminance, 0 to 1.
fn luminance(c: (u8, u8, u8)) -> f64 {
    (0.2126 * c.0 as f64 + 0.7152 * c.1 as f64 + 0.0722 * c.2 as f64) / 255.0
}

impl Theme {
    /// The set for a terminal with `background`, or the dark set when it did not say.
    pub fn for_background(background: Option<(u8, u8, u8)>, tints: bool) -> Theme {
        let light = background.is_some_and(|b| luminance(b) > 0.5);
        let bg = background.unwrap_or(if light { LIGHT_BG } else { DARK_BG });
        let toward = if light {
            (0x20, 0x1c, 0x30)
        } else {
            (0xff, 0xff, 0xff)
        };
        let tint = |t: f64| tints.then(|| rgb(mix(bg, toward, t)));
        let over = |c: u32, t: f64| tints.then(|| rgb(mix(bg, hex(c), t)));
        if light {
            Theme {
                light,
                accent: Color::hex(0xc42346),
                other: Color::hex(0xa85a00),
                ok: Color::hex(0x1d8a52),
                err: Color::hex(0xc8372a),
                warn: Color::hex(0x946400),
                info: Color::hex(0x4352a8),
                code: Color::hex(0xa4501a),
                dim: Color::hex(0x66627a),
                faint: Color::hex(0xa5a1b3),
                band: tint(0.06),
                card: tint(0.035),
                selected: tint(0.1),
                added: over(0x1d8a52, 0.16),
                removed: over(0xc8372a, 0.14),
            }
        } else {
            Theme {
                light,
                accent: Color::hex(0xef5a78),
                other: Color::hex(0xffb267),
                ok: Color::hex(0x58c98e),
                err: Color::hex(0xf2685a),
                warn: Color::hex(0xe8b43a),
                info: Color::hex(0x8a98e6),
                code: Color::hex(0xf4a77a),
                dim: Color::hex(0x9893a8),
                faint: Color::hex(0x5e5a6e),
                band: tint(0.075),
                card: tint(0.045),
                selected: tint(0.12),
                added: over(0x58c98e, 0.16),
                removed: over(0xf2685a, 0.16),
            }
        }
    }
}

static THEME: OnceLock<Theme> = OnceLock::new();

/// Choose the theme for the terminal's background. Called once, after the start-up probe.
pub fn init(background: Option<(u8, u8, u8)>) {
    let _ = THEME.set(Theme::for_background(background, color_level() >= 2));
}

pub fn theme() -> &'static Theme {
    THEME.get_or_init(|| Theme::for_background(None, color_level() >= 2))
}

/// The colour of the logo's gradient at `t`, 0 at the top right to 1 at the bottom left.
pub fn spectrum_at(t: f64) -> (u8, u8, u8) {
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
