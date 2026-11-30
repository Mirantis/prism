//! Cursor moves for the text field's editing keys. Each function takes the value
//! as characters and an offset into it, and gives back the new offset. A column is
//! counted in characters, so Up and Down over wide characters can land one cell to
//! the side.

use std::sync::LazyLock;

use regex::Regex;

use crate::term::input::Key;
use crate::term::text::{Line, wrap_lines_at};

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

/// The offset where each drawn row of `rendered` starts, wrapped as a text is drawn
/// at `width` columns. A text that wrapping changes (a tab, a `\r\n`) gets one row
/// per line.
fn row_starts(rendered: &[char], width: usize) -> Vec<usize> {
    if width == 0 {
        return line_starts(rendered);
    }
    let text: String = rendered.iter().collect();
    let lines: Vec<Line> = text.split('\n').map(Line::plain).collect();
    let rows: Vec<String> = lines
        .iter()
        .map(|line| {
            wrap_lines_at(std::slice::from_ref(line), width as f64)
                .iter()
                .map(|row| {
                    row.spans
                        .iter()
                        .map(|s| s.text.as_str())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect();
    let wrapped: Vec<char> = rows.join("\n").chars().collect();
    let mut starts = vec![0];
    let mut i = 0;
    for &c in &wrapped {
        if c != '\n' {
            if rendered.get(i) != Some(&c) {
                return line_starts(rendered);
            }
            i += 1;
            continue;
        }
        if rendered.get(i) == Some(&'\n') {
            i += 1;
        }
        starts.push(i);
    }
    if i == rendered.len() {
        starts
    } else {
        line_starts(rendered)
    }
}

/// Up or Down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vertical {
    Up,
    Down,
}

/// The offset one drawn row up or down at the same column, or `None` when the
/// cursor is already on the first or last row. The rows are those of the value as
/// the field draws it at `width` columns: a cursor at the end or on a newline
/// draws as an extra cell at its offset.
pub fn vertical_target(
    value: &[char],
    offset: usize,
    width: usize,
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
    let drawn = row_starts(&rendered, width);
    let mut row = drawn.len() - 1;
    while row > 0 && drawn[row] > offset {
        row -= 1;
    }
    // Only the cursor's row holds the cell, so every later row starts one earlier in the value.
    let starts: Vec<usize> = if cell {
        drawn
            .iter()
            .map(|&s| if s > offset { s - 1 } else { s })
            .collect()
    } else {
        drawn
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

    #[test]
    fn moves_between_lines_and_wrapped_rows() {
        let value = chars("alpha\nbeta");
        assert_eq!(vertical_target(&value, 10, 80, Vertical::Up), Some(4));
        assert_eq!(vertical_target(&value, 4, 80, Vertical::Down), Some(10));
        assert_eq!(vertical_target(&value, 4, 80, Vertical::Up), None);
        let wrapped = chars("aaaa bbbb cccc");
        assert_eq!(vertical_target(&wrapped, 14, 10, Vertical::Up), Some(4));
    }
}
