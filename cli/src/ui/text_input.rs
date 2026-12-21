//! A text field with a block cursor, the composer and every form field.
//!
//! A key carrying Ctrl, a lone Escape and Tab are never typed into the value:
//! those keys belong to the screen around the field. The editing chords are the
//! exception: Home, End, Ctrl+A and Ctrl+E go to the start or end of the line, and
//! Option+Left/Right, Meta+B/F and Ctrl+Left/Right move one word
//! (`cursor_motion.rs`). Given how the field's text is drawn, Up and Down move
//! one drawn row, and on the first or last row they report the edge; without it
//! they are ignored. Enter submits, and Shift+Enter or Option+Enter types a newline,
//! as Ctrl+J does. A multi-character input (a paste) is inserted whole.

use super::cursor_motion::{Vertical, editing_key_target, vertical_target};
use super::layout::{BoxEl, DrawnText, row, text_line};
use crate::images::graphics::is_late_probe_reply;
use crate::term::input::KeyEvent;
use crate::term::style::Style;
use crate::term::text::{Line, Span};

#[derive(Clone, Debug, Default)]
pub struct TextInput {
    pub value: String,
    /// The cursor's position, in characters.
    cursor: usize,
    /// Drawn for each character instead, for a password field.
    mask: Option<char>,
}

/// What a key did to the field.
#[derive(Debug, PartialEq, Eq)]
pub enum Edit {
    None,
    Changed,
    Submit,
    /// Up on the first drawn row, or Down on the last.
    Edge(Vertical),
}

impl TextInput {
    pub fn new(value: &str) -> TextInput {
        TextInput {
            value: value.to_string(),
            cursor: value.chars().count(),
            mask: None,
        }
    }

    /// An empty field that draws `mask` for each character.
    pub fn masked(mask: char) -> TextInput {
        TextInput {
            mask: Some(mask),
            ..TextInput::default()
        }
    }

    /// Replace the value and put the cursor at its end.
    pub fn reset(&mut self, value: &str) {
        self.value = value.to_string();
        self.cursor = value.chars().count();
    }

    /// Replace the value, keeping the cursor inside it.
    pub fn set_value(&mut self, value: &str) {
        let len = value.chars().count();
        self.value = value.to_string();
        if self.cursor + 1 > len {
            self.cursor = len;
        }
    }

    /// The value as drawn: the mask in place of each character of a password.
    fn shown(&self) -> Vec<char> {
        match self.mask {
            Some(m) => vec![m; self.value.chars().count()],
            None => self.value.chars().collect(),
        }
    }

    /// Apply a key. `drawn` is how the value is drawn, when Up and Down move between
    /// its rows.
    pub fn handle(&mut self, ev: &KeyEvent, show_cursor: bool, drawn: Option<DrawnText>) -> Edit {
        let k = &ev.key;
        if k.tab || k.escape || is_late_probe_reply(&ev.input) {
            return Edit::None;
        }
        let shown = self.shown();
        let cursor = self.cursor.min(shown.len());
        if k.up || k.down {
            let Some(drawn) = drawn else {
                return Edit::None;
            };
            let direction = if k.up { Vertical::Up } else { Vertical::Down };
            let target = show_cursor
                .then(|| vertical_target(&shown, cursor, drawn, direction))
                .flatten();
            return match target {
                Some(t) => {
                    self.cursor = t;
                    Edit::None
                }
                None => Edit::Edge(direction),
            };
        }
        // The drawn value, so a word move in a masked field shows no word boundaries.
        if let Some(target) = editing_key_target(&shown, cursor, &ev.input, k) {
            if show_cursor {
                self.cursor = target;
            }
            return Edit::None;
        }
        if k.ctrl {
            return Edit::None;
        }
        if k.ret && !k.shift && !k.meta {
            return Edit::Submit;
        }
        let chars: Vec<char> = self.value.chars().collect();
        let mut cursor = cursor as isize;
        let mut next: Option<String> = None;
        if k.left {
            if show_cursor {
                cursor -= 1;
            }
        } else if k.right {
            if show_cursor {
                cursor += 1;
            }
        } else if k.backspace || k.delete {
            if cursor > 0 {
                let at = cursor as usize;
                let mut v: String = chars[..at - 1].iter().collect();
                v.extend(&chars[at..]);
                next = Some(v);
                cursor -= 1;
            }
        } else {
            let typed = if k.ret { "\n" } else { ev.input.as_str() };
            let at = cursor as usize;
            let mut v: String = chars[..at].iter().collect();
            v.push_str(typed);
            v.extend(&chars[at..]);
            cursor += typed.chars().count() as isize;
            next = Some(v);
        }
        let len = next
            .as_ref()
            .map(|v| v.chars().count())
            .unwrap_or(chars.len());
        self.cursor = cursor.clamp(0, len as isize) as usize;
        match next {
            Some(v) if v != self.value => {
                self.value = v;
                Edit::Changed
            }
            _ => Edit::None,
        }
    }

    /// The field as laid out: its text in a box of its own.
    pub fn view(&self, focused: bool, show_cursor: bool) -> BoxEl {
        row(vec![text_line(self.line(focused, show_cursor))])
    }

    /// The field's text: with a block cursor when it has focus.
    /// The value as one line, with the cursor where it is when focused.
    pub fn line(&self, focused: bool, show_cursor: bool) -> Line {
        let shown = self.shown();
        if !(show_cursor && focused) {
            return Line::plain(shown.iter().collect::<String>());
        }
        let inverse = Style::new().inverse();
        let mut line = Line::new();
        if shown.is_empty() {
            line.push(Span::new(" ", inverse));
            return line;
        }
        for (i, &c) in shown.iter().enumerate() {
            if i != self.cursor {
                line.push(Span::plain(c.to_string()));
            } else if c == '\n' {
                // An inverse newline shows nothing, so a cursor on one draws as a cell before it.
                line.push(Span::new(" ", inverse));
                line.push(Span::plain("\n"));
            } else {
                line.push(Span::new(c.to_string(), inverse));
            }
        }
        if self.cursor == shown.len() {
            line.push(Span::new(" ", inverse));
        }
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::input::key_event;

    const WIDE: DrawnText = DrawnText {
        columns: 80,
        at_edge: false,
    };

    fn press(input: &mut TextInput, s: &str) -> Edit {
        input.handle(&key_event(s).unwrap(), true, Some(WIDE))
    }

    /// The value after `keys` and then an "X".
    fn type_after(value: &str, keys: &[&str]) -> String {
        let mut t = TextInput::new(value);
        for key in keys {
            press(&mut t, key);
        }
        press(&mut t, "X");
        t.value
    }

    #[test]
    fn types_and_deletes() {
        let mut t = TextInput::default();
        press(&mut t, "abc");
        press(&mut t, "\x1b[D");
        press(&mut t, "\x7f");
        assert_eq!(t.value, "ac");
        press(&mut t, "X");
        assert_eq!(t.value, "aXc");
        assert_eq!(type_after("abc", &["\x1b[D"; 4]), "Xabc");
    }

    #[test]
    fn ignores_ctrl_chords_and_escape() {
        let mut t = TextInput::default();
        assert_eq!(press(&mut t, "\x0f"), Edit::None);
        assert_eq!(press(&mut t, "\x03"), Edit::None);
        assert_eq!(press(&mut t, "\x1b"), Edit::None);
        for extended in ["\x1b[99;5u", "\x1b[49;5u", "\x1b[27u"] {
            assert_eq!(press(&mut t, extended), Edit::None);
        }
        assert_eq!(t.value, "");
    }

    #[test]
    fn enter_submits_and_shift_or_option_enter_types_a_newline() {
        let mut t = TextInput::new("hi");
        assert_eq!(press(&mut t, "\r"), Edit::Submit);
        assert_eq!(press(&mut t, "\x1b[57414u"), Edit::Submit);
        assert_eq!(type_after("a", &["\x1b[13;2u"]), "a\nX");
        assert_eq!(type_after("a", &["\x1b[27;2;13~"]), "a\nX");
        assert_eq!(type_after("a", &["\x1b\r"]), "a\nX");
        assert_eq!(type_after("a", &["\n"]), "a\nX");
    }

    #[test]
    fn moves_by_line_and_by_word() {
        for key in ["\x1b[H", "\x01"] {
            assert_eq!(type_after("one\ntwo", &[key]), "one\nXtwo");
        }
        for key in ["\x1b[F", "\x05"] {
            let keys = ["\x1b[D", "\x1b[D", "\x1b[D", key];
            assert_eq!(type_after("hello world", &keys), "hello worldX");
        }
        for key in ["\x1b[1;3D", "\x1bb", "\x1b[1;5D"] {
            assert_eq!(type_after("hello big world", &[key]), "hello big Xworld");
        }
        for key in ["\x1b[1;3C", "\x1bf", "\x1b[1;5C"] {
            assert_eq!(
                type_after("hello big world", &["\x1b[H", key]),
                "helloX big world"
            );
        }
    }

    #[test]
    fn moves_by_word_over_the_mask() {
        let mut t = TextInput::masked('•');
        t.reset("blue horse!42");
        press(&mut t, "\x1b[1;3D");
        press(&mut t, "X");
        assert_eq!(t.value, "Xblue horse!42");
    }

    #[test]
    fn moves_between_rows_and_reports_the_edges() {
        assert_eq!(type_after("alpha\nbeta", &["\x1b[A"]), "alphXa\nbeta");
        let mut t = TextInput::new("alpha\nbeta");
        assert_eq!(press(&mut t, "\x1b[B"), Edit::Edge(Vertical::Down));
        assert_eq!(press(&mut t, "\x1b[A"), Edit::None);
        assert_eq!(press(&mut t, "\x1b[A"), Edit::Edge(Vertical::Up));
        let mut forms = TextInput::new("alpha\nbeta");
        assert_eq!(
            forms.handle(&key_event("\x1b[A").unwrap(), true, None),
            Edit::None
        );
        assert_eq!(
            forms.handle(&key_event("\x1b[A").unwrap(), false, Some(WIDE)),
            Edit::Edge(Vertical::Up)
        );
    }

    #[test]
    fn draws_the_cursor_at_the_end_and_on_a_newline() {
        let t = TextInput::new("ab");
        let line = t.line(true, true);
        assert_eq!(line.text(), "ab ");
        assert!(line.spans.last().unwrap().style.inverse);
        let mut pw = TextInput::masked('•');
        pw.reset("pw");
        assert_eq!(pw.line(true, true).text(), "•• ");
        let mut t = TextInput::new("alpha\nbeta");
        press(&mut t, "\x1b[A");
        press(&mut t, "\x05");
        assert_eq!(t.line(true, true).text(), "alpha \nbeta");
        press(&mut t, "\x1b[B");
        press(&mut t, "X");
        assert_eq!(t.value, "alpha\nbetaX");
    }
}
