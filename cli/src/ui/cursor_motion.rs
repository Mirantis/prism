//! Cursor moves for the text field's editing keys. Each function takes the value
//! as characters and an offset into it, and gives back the new offset. A column is
//! counted in characters, so Up and Down over wide characters can land one cell to
//! the side.

use std::sync::LazyLock;

use regex::Regex;

use super::layout::DrawnText;
use crate::term::input::Key;
use crate::term::style::Style;
use crate::term::text::{Line, Span};

/// A combining mark belongs to the letter before it, so a word move never splits the pair.
static WORD_CHAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{M}\p{N}_]$").unwrap());

fn is_word_char(c: Option<&char>) -> bool {
    c.is_some_and(|c| WORD_CHAR.is_match(c.encode_utf8(&mut [0; 4])))
}

pub fn line_start(value: &[char], offset: usize) -> usize {
    value[..offset]
        .iter()
        .rposition(|&c| c == '\n')
        .map_or(0, |i| i + 1)
}

pub fn line_end(value: &[char], offset: usize) -> usize {
    value[offset..]
        .iter()
        .position(|&c| c == '\n')
        .map_or(value.len(), |i| offset + i)
}

pub fn word_left(value: &[char], offset: usize) -> usize {
    let mut i = offset;
    while i > 0 && !is_word_char(value.get(i - 1)) {
        i -= 1;
    }
    while i > 0 && is_word_char(value.get(i - 1)) {
        i -= 1;
    }
    i
}

pub fn word_right(value: &[char], offset: usize) -> usize {
    let mut i = offset;
    while i < value.len() && !is_word_char(value.get(i)) {
        i += 1;
    }
    while i < value.len() && is_word_char(value.get(i)) {
        i += 1;
    }
    i
}

/// The target of a line or word key, or `None` when the key is not one of them.
/// Cmd+Left arrives as Ctrl+A or as Home, depending on the terminal.
pub fn editing_key_target(value: &[char], offset: usize, input: &str, key: &Key) -> Option<usize> {
    if key.home || (key.ctrl && input == "a") {
        return Some(line_start(value, offset));
    }
    if key.end || (key.ctrl && input == "e") {
        return Some(line_end(value, offset));
    }
    if ((key.meta || key.ctrl) && key.left) || (key.meta && input == "b") {
        return Some(word_left(value, offset));
    }
    if ((key.meta || key.ctrl) && key.right) || (key.meta && input == "f") {
        return Some(word_right(value, offset));
    }
    None
}

fn line_starts(rendered: &[char]) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        rendered
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == '\n')
            .map(|(i, _)| i + 1),
    );
    starts
}

/// The offset where each drawn row of `rendered` starts, wrapped as the field draws
/// its text. The character at `cursor` draws as the cursor, so the frame keeps its
/// row. A text that wrapping changes (a tab, a `\r\n`) gets one row per line.
fn row_starts(rendered: &[char], cursor: usize, drawn: DrawnText) -> Vec<usize> {
    if drawn.columns == 0 {
        return line_starts(rendered);
    }
    let mut starts = Vec::new();
    let mut line_start = 0;
    for line in rendered.split(|&c| c == '\n') {
        let line_end = line_start + line.len();
        let mut i = line_start;
        for row in drawn.wrap(&[styled_line(line, cursor.checked_sub(line_start))]) {
            let row: Vec<char> = row.spans.iter().flat_map(|s| s.text.chars()).collect();
            if !rendered[i..line_end].starts_with(&row) {
                return line_starts(rendered);
            }
            starts.push(i);
            i += row.len();
        }
        // What is left are the spaces of the rows the frame's edge dropped.
        if rendered[i..line_end].iter().any(|&c| c != ' ') {
            return line_starts(rendered);
        }
        line_start = line_end + 1;
    }
    starts
}

/// One line of the value, with the character at `cursor` in the cursor's style.
fn styled_line(line: &[char], cursor: Option<usize>) -> Line {
    let mut out = Line::new();
    for (i, c) in line.iter().enumerate() {
        let style = if Some(i) == cursor {
            Style::new().inverse()
        } else {
            Style::default()
        };
        out.push(Span::new(c.to_string(), style));
    }
    out
}

/// Up or Down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vertical {
    Up,
    Down,
}

/// The offset one drawn row up or down at the same column, or `None` when the
/// cursor is already on the first or last row. The rows are those of the value as
/// the field draws it (`drawn`): a cursor at the end or on a newline draws as an
/// extra cell at its offset.
pub fn vertical_target(
    value: &[char],
    offset: usize,
    drawn: DrawnText,
    direction: Vertical,
) -> Option<usize> {
    let cell = offset == value.len() || value[offset] == '\n';
    let rendered: Vec<char> = if cell {
        value[..offset]
            .iter()
            .chain(std::iter::once(&' '))
            .chain(&value[offset..])
            .copied()
            .collect()
    } else {
        value.to_vec()
    };
    let rows = row_starts(&rendered, offset, drawn);
    let mut row = rows.len() - 1;
    while row > 0 && rows[row] > offset {
        row -= 1;
    }
    // Only the cursor's row holds the cell, so every later row starts one earlier in the value.
    let starts: Vec<usize> = if cell {
        rows.iter()
            .map(|&s| if s > offset { s - 1 } else { s })
            .collect()
    } else {
        rows
    };
    let next = match direction {
        Vertical::Up => row.checked_sub(1)?,
        Vertical::Down => row + 1,
    };
    if next >= starts.len() {
        return None;
    }
    let column = offset - starts[row];
    let last = if next + 1 < starts.len() {
        starts[next + 1] - 1
    } else {
        value.len()
    };
    Some((starts[next] + column).min(last))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    #[test]
    fn keeps_a_combining_accent_with_its_letter() {
        let value = chars("cafe\u{301} menu");
        assert_eq!(word_right(&value, 0), 5);
        assert_eq!(word_left(&value, 5), 0);
    }

    #[test]
    fn moves_over_a_devanagari_word_as_one_word() {
        let word = chars("हिन्दी");
        let value = chars("हिन्दी भाषा");
        assert_eq!(word_right(&value, 0), word.len());
        assert_eq!(word_left(&value, word.len()), 0);
    }

    fn drawn(columns: usize, at_edge: bool) -> DrawnText {
        DrawnText { columns, at_edge }
    }

    #[test]
    fn moves_between_lines_and_wrapped_rows() {
        let value = chars("alpha\nbeta");
        let wide = drawn(80, false);
        assert_eq!(vertical_target(&value, 10, wide, Vertical::Up), Some(4));
        assert_eq!(vertical_target(&value, 4, wide, Vertical::Down), Some(10));
        assert_eq!(vertical_target(&value, 4, wide, Vertical::Up), None);
        let wrapped = chars("aaaa bbbb cccc");
        assert_eq!(
            vertical_target(&wrapped, 14, drawn(10, false), Vertical::Up),
            Some(4)
        );
    }

    #[test]
    fn skips_the_row_of_spaces_the_frame_edge_drops() {
        // 97 letters and a space in a field the frame's right edge narrows to 97 columns.
        let row = "a".repeat(97);
        let edge = drawn(97, true);
        let spaced = chars(&format!("{row} "));
        assert_eq!(vertical_target(&spaced, 0, edge, Vertical::Down), None);
        assert_eq!(
            vertical_target(&spaced, 0, drawn(97, false), Vertical::Down),
            Some(97)
        );
        // The cursor on the space draws it, so that row stays.
        assert_eq!(vertical_target(&spaced, 97, edge, Vertical::Up), Some(0));
        assert_eq!(vertical_target(&spaced, 98, edge, Vertical::Up), Some(1));
        // In a draft of several lines, Down goes from the first line to the next one.
        let lines = chars(&format!("{row} \nb"));
        assert_eq!(vertical_target(&lines, 0, edge, Vertical::Down), Some(99));
        assert_eq!(vertical_target(&lines, 99, edge, Vertical::Up), Some(0));
    }
}
