//! The sequences the session writes to the terminal about colours, and the replies it reads.
//!
//! A named theme sets the terminal's default background and foreground (OSC 11 and
//! OSC 10) while it is active, and Prism resets them (OSC 111 and OSC 110) when
//! it ends or hands the terminal to another program. The session asks for appearance
//! reports (DEC mode 2031) and focus reports (DEC mode 1004), so Auto follows a
//! terminal that turns light or dark.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::images::graphics::parse_background;
use crate::term::theme::{Canvas, Rgb};

/// Turn appearance and focus reports on, and ask whether the terminal makes appearance reports.
pub const REPORTS_ON: &str = "\x1b[?2031h\x1b[?1004h\x1b[?2031$p";
const REPORTS_OFF: &str = "\x1b[?2031l\x1b[?1004l";
pub const QUERY_BACKGROUND: &str = "\x1b]11;?\x1b\\";
/// Ask whether the terminal is light or dark; it answers as an appearance report.
pub const QUERY_APPEARANCE: &str = "\x1b[?996n";
const RESET_COLORS: &str = "\x1b]111\x1b\\\x1b]110\x1b\\";

/// Whether the terminal shows a theme's colours and makes reports, for the exit path
/// that has no session to ask. Each flag is set where its bytes are written.
static PAINTED: AtomicBool = AtomicBool::new(false);
static REPORTING: AtomicBool = AtomicBool::new(false);

/// The sequence that takes the terminal from the colours `from` to `to`, where
/// `None` is the terminal's own.
pub fn repaint(from: Option<Canvas>, to: Option<Canvas>) -> String {
    match to {
        _ if from == to => String::new(),
        Some(c) => format!(
            "\x1b]11;{}\x1b\\\x1b]10;{}\x1b\\",
            css(c.background),
            css(c.foreground)
        ),
        None => RESET_COLORS.into(),
    }
}

/// Record whether the terminal now shows a theme's colours, once the bytes that set
/// or reset them are written.
pub fn mark_painted(painted: bool) {
    PAINTED.store(painted, Ordering::Relaxed);
}

pub fn reports_on() -> &'static str {
    REPORTING.store(true, Ordering::Relaxed);
    REPORTS_ON
}

pub fn reports_off() -> &'static str {
    REPORTING.store(false, Ordering::Relaxed);
    REPORTS_OFF
}

/// The sequence that leaves the terminal as the session found it: its own colours,
/// and no reports. For an exit that skips the session's own clean-up.
pub fn restore() -> String {
    let mut out = String::new();
    if REPORTING.swap(false, Ordering::Relaxed) {
        out.push_str(REPORTS_OFF);
    }
    if PAINTED.swap(false, Ordering::Relaxed) {
        out.push_str(RESET_COLORS);
    }
    out
}

fn css(c: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// The terminal's background colour.
    Background(Rgb),
    /// The terminal turned light or dark.
    Appearance {
        light: bool,
    },
    /// Whether the terminal makes appearance reports.
    Reports(bool),
    FocusIn,
}

/// The colour reply an input event is, if it is one.
pub fn parse_reply(event: &str) -> Option<Reply> {
    if let Some(rgb) = event
        .starts_with("\x1b]11;")
        .then(|| parse_background(event))
        .flatten()
    {
        return Some(Reply::Background(rgb));
    }
    match event {
        "\x1b[?997;1n" => return Some(Reply::Appearance { light: false }),
        "\x1b[?997;2n" => return Some(Reply::Appearance { light: true }),
        "\x1b[I" => return Some(Reply::FocusIn),
        _ => {}
    }
    let mode = event.strip_prefix("\x1b[?2031;")?.strip_suffix("$y")?;
    // 1 and 2 are set and reset; 0 is an unknown mode, 3 and 4 permanently fixed.
    Some(Reply::Reports(matches!(mode, "1" | "2")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_replies() {
        assert_eq!(
            parse_reply("\x1b]11;rgb:ffff/fbfb/ebeb\x1b\\"),
            Some(Reply::Background((255, 251, 235)))
        );
        assert_eq!(
            parse_reply("\x1b[?997;2n"),
            Some(Reply::Appearance { light: true })
        );
        assert_eq!(parse_reply("\x1b[?2031;2$y"), Some(Reply::Reports(true)));
        assert_eq!(parse_reply("\x1b[?2031;0$y"), Some(Reply::Reports(false)));
        assert_eq!(parse_reply("\x1b[I"), Some(Reply::FocusIn));
        assert_eq!(parse_reply("\x1b[O"), None);
        assert_eq!(parse_reply("a"), None);
    }

    #[test]
    fn sets_and_resets_the_terminal_colours_only_on_a_change() {
        let canvas = Canvas {
            background: (0x28, 0x2a, 0x36),
            foreground: (0xf8, 0xf8, 0xf2),
        };
        assert_eq!(
            repaint(None, Some(canvas)),
            "\x1b]11;#282a36\x1b\\\x1b]10;#f8f8f2\x1b\\"
        );
        assert_eq!(repaint(Some(canvas), Some(canvas)), "");
        assert_eq!(repaint(Some(canvas), None), RESET_COLORS);
        assert_eq!(repaint(None, None), "");
    }
}
