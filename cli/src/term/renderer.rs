//! Draws frames in place at the bottom of the terminal.
//!
//! The frame stays in the normal screen, under the shell's own history, as Ink's
//! frame does. A frame of the same height rewrites only the lines that changed, so
//! a spinner tick or a keystroke rewrites a line or two, not the whole
//! conversation. A frame that grew or shrank rewrites the screen from its first
//! changed line. A change above the visible rows clears the screen and the
//! scrollback and writes the frame again, because those rows are in the scrollback
//! where no cursor reaches.
//!
//! The cursor rests at the start of the frame's last line, so a frame that fills
//! the screen does not scroll it by one row. A narrower terminal that cuts that line,
//! or rewraps it and keeps the cursor on its cell, leaves the cursor on its first row.
//!
//! A narrower terminal rewraps the frame's lines, so the frame takes more rows than
//! it has lines. `reflow` estimates those rows and erases them.

use super::{
    ansi::drop_controls,
    text::{Line, str_width},
};

#[derive(Default)]
pub struct Renderer {
    /// The encoded lines of the frame on screen.
    previous: Vec<String>,
    /// The display width of each line of the frame on screen.
    widths: Vec<usize>,
    /// The terminal's rows when the frame on screen was written.
    rows: usize,
    /// Lines of the previous frame were written to the terminal.
    drawn: bool,
}

/// Clear the screen and the scrollback, and put the cursor at the top.
const CLEAR_ALL: &str = "\x1b[3J\x1b[H\x1b[J";

impl Renderer {
    pub fn new() -> Renderer {
        Renderer::default()
    }

    /// The bytes that turn the frame on screen into `lines`, in a terminal of `rows` rows.
    pub fn render(&mut self, lines: &[Line], rows: usize, out: &mut String) {
        let next: Vec<String> = lines.iter().map(Line::encoded).collect();
        // Count only the visible cells of the exact strings we write.
        self.widths = next
            .iter()
            .map(|line| str_width(&drop_controls(line)))
            .collect();
        self.rows = rows;
        if !self.drawn {
            out.push_str(&next.join("\r\n"));
            if !next.is_empty() {
                out.push('\r');
            }
            self.drawn = !next.is_empty();
            self.previous = next;
            return;
        }
        let old = &self.previous;
        let common = old.iter().zip(&next).take_while(|(a, b)| a == b).count();
        if common == old.len() && common == next.len() {
            return;
        }
        // The first line to write. A frame that only lost lines rewrites its new last line,
        // so the cursor ends on a line it wrote.
        let first = if common == next.len() {
            common.saturating_sub(1)
        } else {
            common
        };
        let top_visible = old.len().saturating_sub(rows);
        // A frame that overflowed the screen and then shrank is written whole, from the top,
        // so the part of it that fits is not left in the scrollback.
        let shrank_from_overflow = old.len() > rows && next.len() < old.len();
        if old.len() == next.len() && first >= top_visible {
            self.rewrite_changed(&next, out);
        } else if first < top_visible || shrank_from_overflow {
            // The change is in rows the terminal has scrolled away: clear the screen and the
            // scrollback, as Ink's full repaint did, and write it all. A frame taller than the
            // screen scrolls its top into the scrollback again, so it holds one copy of it.
            out.push_str(CLEAR_ALL);
            out.push_str(&next.join("\r\n"));
        } else if first == old.len() {
            // Only new lines after the last one.
            out.push_str("\r\n");
            out.push_str(&next[first..].join("\r\n"));
        } else {
            let up = old.len() - 1 - first;
            out.push('\r');
            if up > 0 {
                out.push_str(&format!("\x1b[{up}A"));
            }
            out.push_str("\x1b[J");
            out.push_str(&next[first..].join("\r\n"));
        }
        if !next.is_empty() {
            out.push('\r');
        }
        self.drawn = !next.is_empty();
        self.previous = next;
    }

    /// Rewrite each line that changed in a frame of the same height, then the last line, so
    /// the cursor ends where it rests. A spinner tick rewrites its own line and the last.
    fn rewrite_changed(&self, next: &[String], out: &mut String) {
        let last = next.len() - 1;
        let mut at = last;
        for (i, line) in next.iter().enumerate() {
            if i != last && *line == self.previous[i] {
                continue;
            }
            if i < at {
                out.push_str(&format!("\x1b[{}A", at - i));
            } else if i > at {
                out.push_str(&format!("\x1b[{}B", i - at));
            }
            out.push_str("\r\x1b[2K");
            out.push_str(line);
            at = i;
        }
    }

    /// The bytes that erase the frame on screen, leaving the cursor where it began.
    pub fn clear(&mut self, out: &mut String) {
        if self.drawn {
            erase_up(self.previous.len(), out);
        }
        self.forget();
    }

    /// The bytes that erase the frame on screen after the terminal narrowed to `columns`
    /// and `rows`; the next frame is written whole. Each line above the cursor is estimated
    /// at `ceil(width / columns)` rows. That is an estimate: terminals differ on wide
    /// characters at a row's end and on which lines they rewrap, and a terminal that keeps
    /// the cursor's screen row moves the frame's top into the scrollback. When the estimated
    /// frame does not fit the screen, or the frame overflowed it before, the screen and the
    /// scrollback are cleared, because no cursor movement reaches the scrollback.
    pub fn reflow(&mut self, columns: usize, rows: usize, out: &mut String) {
        if !self.drawn {
            return;
        }
        let rows_of = |w: &usize| w.div_ceil(columns).max(1);
        // The cursor is on the last line's first row, so only the lines above it count.
        let above: usize = self.widths[..self.widths.len() - 1]
            .iter()
            .map(rows_of)
            .sum();
        let height = above + self.widths.last().map_or(1, rows_of);
        if self.previous.len() > self.rows || height > rows {
            out.push_str(CLEAR_ALL);
        } else {
            erase_up(above + 1, out);
        }
        self.forget();
    }

    fn forget(&mut self) {
        self.previous.clear();
        self.widths.clear();
        self.drawn = false;
    }

    /// Forget the frame on screen without erasing it: the next frame is written below.
    pub fn release(&mut self, out: &mut String) {
        if self.drawn {
            out.push_str("\r\n");
        }
        self.forget();
    }
}

/// Erase the `height` rows that end at the cursor's row, leaving the cursor at the first.
fn erase_up(height: usize, out: &mut String) {
    let up = height.saturating_sub(1);
    out.push('\r');
    if up > 0 {
        out.push_str(&format!("\x1b[{up}A"));
    }
    out.push_str("\x1b[J");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflow_counts_only_cells_written_to_the_terminal() {
        let mut r = Renderer::new();
        let mut out = String::new();
        let styled = Line::plain(format!("\x1b[32m\x1b[1m{}\x1b[22m\x1b[39m", "x".repeat(55)));
        r.render(&[styled, Line::plain("footer")], 30, &mut out);
        out.clear();
        r.reflow(60, 30, &mut out);
        assert_eq!(out, "\r\x1b[1A\x1b[J");
    }

    fn lines(v: &[&str]) -> Vec<Line> {
        v.iter().map(|s| Line::plain(*s)).collect()
    }

    #[test]
    fn first_frame_is_written_whole() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["a", "b"]), 10, &mut out);
        assert_eq!(out, "a\r\nb\r");
    }

    #[test]
    fn rewrites_only_the_changed_lines_of_a_frame_of_the_same_height() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["a", "b", "c", "d"]), 10, &mut out);
        out.clear();
        r.render(&lines(&["a", "B", "c", "d"]), 10, &mut out);
        assert_eq!(out, "\x1b[2A\r\x1b[2KB\x1b[2B\r\x1b[2Kd\r");
    }

    #[test]
    fn rewrites_from_the_first_changed_line_when_the_height_changes() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["a", "b", "c"]), 10, &mut out);
        out.clear();
        r.render(&lines(&["a", "B", "c", "d"]), 10, &mut out);
        assert_eq!(out, "\r\x1b[1A\x1b[JB\r\nc\r\nd\r");
    }

    #[test]
    fn appends_new_lines() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["a"]), 10, &mut out);
        out.clear();
        r.render(&lines(&["a", "b"]), 10, &mut out);
        assert_eq!(out, "\r\nb\r");
    }

    #[test]
    fn clears_the_screen_for_a_change_above_the_visible_rows() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["a", "b", "c", "d"]), 2, &mut out);
        out.clear();
        r.render(&lines(&["A", "b", "c", "d"]), 2, &mut out);
        assert_eq!(out, "\x1b[3J\x1b[H\x1b[JA\r\nb\r\nc\r\nd\r");
    }

    #[test]
    fn a_frame_that_shrinks_from_overflowing_is_written_whole() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["a", "b", "c", "d"]), 3, &mut out);
        out.clear();
        r.render(&lines(&["a", "b", "x"]), 3, &mut out);
        assert_eq!(out, "\x1b[3J\x1b[H\x1b[Ja\r\nb\r\nx\r");
    }

    #[test]
    fn a_shorter_frame_rewrites_its_last_line() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["a", "b", "c"]), 10, &mut out);
        out.clear();
        r.render(&lines(&["a", "b"]), 10, &mut out);
        assert_eq!(out, "\r\x1b[1A\x1b[Jb\r");
    }

    #[test]
    fn a_narrower_terminal_erases_the_rows_its_lines_wrapped_to() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["", "0123456789", "a", "0123456789"]), 10, &mut out);
        out.clear();
        // At 4 columns each 10-column line takes 3 rows. The last line's rows are below the
        // cursor, so it goes up over the 1 + 3 + 1 rows above it.
        r.reflow(4, 10, &mut out);
        assert_eq!(out, "\r\x1b[5A\x1b[J");
        out.clear();
        r.render(&lines(&["", "0123", "a", "0123"]), 10, &mut out);
        assert_eq!(out, "\r\n0123\r\na\r\n0123\r");
    }

    #[test]
    fn a_narrower_terminal_clears_the_scrollback_when_the_wrapped_frame_overflows() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["a", "0123456789", "b"]), 10, &mut out);
        out.clear();
        r.reflow(2, 6, &mut out);
        assert_eq!(out, "\x1b[3J\x1b[H\x1b[J");
    }

    #[test]
    fn a_narrower_terminal_clears_the_scrollback_when_the_frame_overflowed_before() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.render(&lines(&["a", "b", "c"]), 2, &mut out);
        out.clear();
        r.reflow(1, 50, &mut out);
        assert_eq!(out, "\x1b[3J\x1b[H\x1b[J");
    }

    #[test]
    fn a_narrower_terminal_with_no_frame_drawn_writes_nothing() {
        let mut r = Renderer::new();
        let mut out = String::new();
        r.reflow(4, 10, &mut out);
        assert_eq!(out, "");
    }
}
