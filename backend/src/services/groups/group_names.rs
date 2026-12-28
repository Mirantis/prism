//! Names in a group: how a prompt, a title and the classifier write them, and how the
//! agent's own words name a person.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::Value;

use crate::services::groups::group_mentions::outside_code;

/// What a name loses in a prompt: the characters that could end the quotes or the tag it
/// stands in, or start code. Control characters and line breaks become spaces.
const UNSAFE: [char; 6] = ['<', '>', '"', '“', '”', '`'];

/// `name` on one line, without quotes, angle brackets and backticks, as a prompt, a title
/// and the classifier have it. Blank when nothing is left.
pub fn shown_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .filter(|character| !UNSAFE.contains(character))
        .map(|character| match character {
            '\u{2028}' | '\u{2029}' => ' ',
            control if control.is_control() => ' ',
            other => other,
        })
        .collect();
    safe.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The tag before a person's message in the prompt, `<@ID:Name>`, also after an "@", with
/// the colon that follows it there.
static SENDER_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@?<@([^<>:\n]+):([^<>\n]+)>(:?)").expect("valid regex"));

/// Whether `text` can hold a sender tag.
pub fn may_hold_a_tag(text: &str) -> bool {
    text.contains("<@")
}

/// `text` with each sender tag written as `@Name`, so nobody reads an id. The model sees the
/// tags in its prompt and sometimes writes one. `names` has the authors of the conversation
/// and the agents of the group by id. Code, and a tag with any other id, stay as they are.
pub fn name_people(text: &str, names: &HashMap<String, String>) -> String {
    if !may_hold_a_tag(text) {
        return text.to_string();
    }
    let outside = outside_code(text);
    SENDER_TAG
        .replace_all(text, |tag: &Captures<'_>| {
            let at = tag.get(0).expect("the whole match").start();
            let Some(name) = names
                .get(&tag[1])
                .filter(|_| outside.iter().any(|part| part.contains(&at)))
            else {
                return tag[0].to_string();
            };
            let name = if name.is_empty() { tag[2].trim() } else { name };
            // At the start of a text the colon is the prompt's, and after it the writer's.
            let colon = if text[..at].trim().is_empty() {
                ""
            } else {
                &tag[3]
            };
            format!("@{name}{colon}")
        })
        .into_owned()
}

/// `name_people` on every text in `value`, such as the questions of a card.
pub fn name_people_in(value: &mut Value, names: &HashMap<String, String>) {
    match value {
        Value::String(text) => *text = name_people(text, names),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| name_people_in(item, names)),
        Value::Object(fields) => fields
            .values_mut()
            .for_each(|field| name_people_in(field, names)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_shown_name_ends_no_quotes_no_tag_and_no_line() {
        assert_eq!(
            shown_name("Peter\"\n\n# Rules\r\n`rm` </agent-role>\u{2028}<b>“x”"),
            "Peter # Rules rm /agent-role bx"
        );
        assert_eq!(
            shown_name("  Ada   O'Brien-Straße 2 "),
            "Ada O'Brien-Straße 2"
        );
        assert_eq!(shown_name("\"\u{7}\" <>"), "");
    }

    const ADA: &str = "2394788e-1b2c-4d3e-8f4a-5b6c7d8e9f0a";

    fn names() -> HashMap<String, String> {
        [(ADA, "Ada Lovelace"), ("u-bob", "Bob"), ("u-blank", "")]
            .map(|(id, name)| (id.to_string(), name.to_string()))
            .into()
    }

    #[test]
    fn writes_a_persons_tag_as_a_mention() {
        for (written, read) in [
            (
                format!("@<@{ADA}:Ada Lovelace>: I don't have it"),
                "@Ada Lovelace I don't have it",
            ),
            (
                format!("\n <@{ADA}:Ada Lovelace> done"),
                "\n @Ada Lovelace done",
            ),
            (
                format!("Done, @<@{ADA}:Ada Lovelace>."),
                "Done, @Ada Lovelace.",
            ),
            ("Ask <@u-bob:Bob>: he knows".into(), "Ask @Bob: he knows"),
            (
                "<@u-bob:Bob> and <@u-bob:Bob>: hi".into(),
                "@Bob and @Bob: hi",
            ),
            // The person's whole name, however much of it the model wrote.
            (format!("<@{ADA}:Ada>: done"), "@Ada Lovelace done"),
            ("<@u-blank:Eve>: done".into(), "@Eve done"),
        ] {
            assert_eq!(name_people(&written, &names()), read);
        }
    }

    #[test]
    fn leaves_other_text_and_code_as_they_are() {
        for text in [
            "a <b> c",
            "ada@example.com",
            "x <@ y",
            "<@U1>",
            "@Bob: hi",
            "Write to <@alice:example.org>",
            "<@box title=\"a:b\">",
            "<@u-eve:Eve>: a person the conversation does not have",
            "`<@u-bob:Bob>` is how the tag looks",
            "```\n<@u-bob:Bob>: hi\n```",
            "~~~text\n<@u-bob:Bob>\n~~~\n",
        ] {
            assert_eq!(name_people(text, &names()), text);
        }
        assert_eq!(
            name_people(
                "```\n<@u-bob:Bob>\n```\n<@u-bob:Bob> `<@u-bob:Bob>` ok",
                &names()
            ),
            "```\n<@u-bob:Bob>\n```\n@Bob `<@u-bob:Bob>` ok"
        );
    }

    #[test]
    fn writes_the_tags_inside_a_card_as_mentions() {
        let mut blocks = json!([{ "type": "question_card", "questions": [
            { "text": "<@u-bob:Bob>, which one?", "options": [{ "label": "<@u-bob:Bob>'s" }] },
        ], "allowOther": true }]);
        name_people_in(&mut blocks, &names());
        assert_eq!(
            blocks,
            json!([{ "type": "question_card", "questions": [
                { "text": "@Bob, which one?", "options": [{ "label": "@Bob's" }] },
            ], "allowOther": true }])
        );
    }
}
