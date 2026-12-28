//! The arguments of a post to a group, with the text cut to what the delivery service
//! takes. The whole text stays in the agent's own conversation of the group.

use serde::Serialize;

/// The longest text of a group message, in UTF-16 code units.
pub const MAX_TEXT_CHARS: usize = 40_000;

/// The most bytes the encoded arguments of one post take.
pub const MAX_ARGUMENT_BYTES: usize = 48 * 1024;

/// What a cut text ends with.
const CUT_MARK: char = '…';

/// The arguments of the platform's tool that posts a group message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostArguments {
    pub group_id: String,
    pub id: String,
    /// The message it answers, or empty.
    pub reply_to: String,
    pub text: String,
    pub mentions: Vec<String>,
    pub everyone: bool,
}

impl PostArguments {
    /// The arguments with `text` cut until they fit in `MAX_ARGUMENT_BYTES` and it in
    /// `MAX_TEXT_CHARS`.
    pub fn fitted(self) -> Self {
        let empty = PostArguments {
            text: String::new(),
            ..self.clone()
        };
        let frame = serde_json::to_vec(&empty).map_or(MAX_ARGUMENT_BYTES, |bytes| bytes.len());
        let text = cut(&self.text, MAX_ARGUMENT_BYTES.saturating_sub(frame));
        PostArguments { text, ..self }
    }
}

/// The bytes `character` takes inside a JSON string.
fn encoded_len(character: char) -> usize {
    match character {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        control if control < '\u{20}' => 6,
        other => other.len_utf8(),
    }
}

/// `text`, or its start and `CUT_MARK` when it is longer than `max_bytes` encoded or
/// than `MAX_TEXT_CHARS`.
fn cut(text: &str, max_bytes: usize) -> String {
    let mark = encoded_len(CUT_MARK);
    let (mut bytes, mut chars) = (0usize, 0usize);
    // Where the start that leaves room for the mark ends.
    let mut end = 0;
    for (at, character) in text.char_indices() {
        if bytes + mark <= max_bytes && chars + CUT_MARK.len_utf16() <= MAX_TEXT_CHARS {
            end = at;
        }
        bytes += encoded_len(character);
        chars += character.len_utf16();
        if bytes > max_bytes || chars > MAX_TEXT_CHARS {
            return format!("{}{CUT_MARK}", &text[..end]);
        }
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::js::len16;

    fn post(text: &str) -> PostArguments {
        PostArguments {
            group_id: "9b2f6c1e-4a77-4c0e-8f3d-2d1c5b6a7e80".into(),
            id: "a636fe73-e7b4-4981-ae24-e45381e8ed59".into(),
            reply_to: String::new(),
            text: text.into(),
            mentions: vec!["agent-peter".into()],
            everyone: false,
        }
    }

    fn encoded(arguments: &PostArguments) -> usize {
        serde_json::to_vec(arguments).unwrap().len()
    }

    #[test]
    fn writes_the_arguments_the_tool_reads() {
        assert_eq!(
            serde_json::to_string(&post("Done \"now\"\n").fitted()).unwrap(),
            r#"{"groupId":"9b2f6c1e-4a77-4c0e-8f3d-2d1c5b6a7e80","id":"a636fe73-e7b4-4981-ae24-e45381e8ed59","replyTo":"","text":"Done \"now\"\n","mentions":["agent-peter"],"everyone":false}"#
        );
    }

    #[test]
    fn keeps_a_text_at_the_limits() {
        let text = "a".repeat(MAX_TEXT_CHARS);
        assert_eq!(post(&text).fitted().text, text);
    }

    #[test]
    fn cuts_a_text_with_too_many_characters() {
        let cut = post(&"a".repeat(MAX_TEXT_CHARS + 1)).fitted().text;
        assert_eq!(len16(&cut), MAX_TEXT_CHARS);
        assert!(cut.ends_with("a…"));
    }

    #[test]
    fn cuts_by_the_encoded_size_and_fills_it() {
        // Each of these is a different number of bytes encoded than in memory or in UTF-16.
        for unit in ["\"", "\n", "\u{1}", "é", "漢", "😀", "a\"😀\n"] {
            let arguments = post(&unit.repeat(MAX_ARGUMENT_BYTES)).fitted();
            let size = encoded(&arguments);
            assert!(size <= MAX_ARGUMENT_BYTES, "{unit:?}: {size} bytes");
            assert!(len16(&arguments.text) <= MAX_TEXT_CHARS, "{unit:?}");
            assert!(arguments.text.ends_with('…'), "{unit:?}");
            let one_more = MAX_ARGUMENT_BYTES - size < 6;
            assert!(
                one_more || len16(&arguments.text) >= MAX_TEXT_CHARS - 1,
                "{unit:?}: {size} bytes"
            );
        }
    }

    #[test]
    fn counts_each_character_as_the_encoder_writes_it() {
        for character in (0u32..0x3000).filter_map(char::from_u32) {
            let written = serde_json::to_string(&character.to_string()).unwrap().len() - 2;
            assert_eq!(encoded_len(character), written, "{character:?}");
        }
    }
}
