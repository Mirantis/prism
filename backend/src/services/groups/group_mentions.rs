//! The agents a group message names. A mention is "@" and a name, in any letter case. The
//! "@" follows no letter, digit or underscore, and no letter, digit, underscore or hyphen
//! follows the name. Where several names fit, the longest is the mention. Code, links and
//! web addresses hold no mention.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

/// The name that stands for every agent of the group.
const EVERYONE: &str = "everyone";

static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_]$").expect("valid regex"));

/// A web address: `https://`, `http://` or `www.` and what follows up to white space, an
/// angle bracket, a double quote or a backtick.
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(^|[^a-z0-9])((?:https?://|www\.)[\p{L}\p{N}][^\s<>"“”`]*)"#)
        .expect("valid regex")
});

/// Whom a message names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mentions {
    /// The ids of the agents, in the order of `agents`.
    pub agents: Vec<String>,
    pub everyone: bool,
}

/// The `agents` (id and name) that `markdown` names, without the author `own`. An agent
/// can be there under several names. A mention that is one of the `people` names no agent
/// with a shorter name that it starts with.
pub fn mentions_in(
    markdown: &str,
    agents: &[(String, String)],
    people: &[String],
    own: &str,
) -> Mentions {
    let names: Vec<Vec<char>> = agents.iter().map(|(_, name)| lowered(name)).collect();
    let people: Vec<Vec<char>> = people.iter().map(|name| lowered(name)).collect();
    let everyone = lowered(EVERYONE);
    let mut found = Mentions::default();
    let mut named = vec![false; agents.len()];
    for run in plain_runs(markdown) {
        let mut before: Option<char> = None;
        let mut at = 0;
        while let Some(character) = run[at..].chars().next() {
            let rest = &run[at + character.len_utf8()..];
            if character != '@' || before.is_some_and(is_word) {
                before = Some(character);
                at += character.len_utf8();
                continue;
            }
            let longest = names
                .iter()
                .chain(&people)
                .chain([&everyone])
                .filter_map(|name| name_length(rest, name))
                .max();
            let Some(length) = longest else {
                before = Some(character);
                at += 1;
                continue;
            };
            for (index, name) in names.iter().enumerate() {
                named[index] |= name_length(rest, name) == Some(length);
            }
            found.everyone |= name_length(rest, &everyone) == Some(length);
            before = rest[..length].chars().next_back();
            at += 1 + length;
        }
    }
    for ((id, _), named) in agents.iter().zip(named) {
        if named && id != own && !found.agents.contains(id) {
            found.agents.push(id.clone());
        }
    }
    found
}

fn is_word(character: char) -> bool {
    WORD.is_match(character.encode_utf8(&mut [0; 4]))
}

fn lowered(text: &str) -> Vec<char> {
    text.trim().chars().flat_map(char::to_lowercase).collect()
}

/// The bytes that `name` takes at the start of `text`, in any letter case, when it ends
/// there as a whole word.
pub fn starts_with_name(text: &str, name: &str) -> Option<usize> {
    name_length(text, &lowered(name))
}

/// `starts_with_name` for a `name` in lower case.
fn name_length(text: &str, name: &[char]) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    let mut left = name;
    let mut characters = text.char_indices();
    while !left.is_empty() {
        let (_, character) = characters.next()?;
        for lower in character.to_lowercase() {
            left = left.strip_prefix(&[lower])?;
        }
    }
    let end = characters.offset();
    let after = text[end..].chars().next();
    (!after.is_some_and(|next| next == '-' || is_word(next))).then_some(end)
}

/// The runs of `markdown` that are plain text: outside code, links and web addresses.
fn plain_runs(markdown: &str) -> Vec<&str> {
    let mut runs = Vec::new();
    for block in outside_fences(markdown) {
        let block = &markdown[block];
        for text in outside_spans(block, true) {
            let text = &block[text];
            let mut start = 0;
            for address in ADDRESS.captures_iter(text) {
                if let Some(address) = address.get(2) {
                    runs.push(&text[start..address.start()]);
                    start = address.end();
                }
            }
            runs.push(&text[start..]);
        }
    }
    runs
}

/// The parts of `markdown` outside fenced code blocks and code spans, in order.
pub fn outside_code(markdown: &str) -> Vec<Range<usize>> {
    outside_fences(markdown)
        .into_iter()
        .flat_map(|block| {
            let from = block.start;
            outside_spans(&markdown[block], false)
                .into_iter()
                .map(move |text| from + text.start..from + text.end)
        })
        .collect()
}

/// The mark that opens or closes a fenced code block on `line`, such as "```". Backticks
/// with another one later on the line are no fence.
fn fence_of(line: &str) -> Option<&str> {
    let text = line.trim_start_matches(' ');
    if line.len() - text.len() > 3 {
        return None;
    }
    let mark = text
        .chars()
        .next()
        .filter(|mark| matches!(mark, '`' | '~'))?;
    let length = text.len() - text.trim_start_matches(mark).len();
    let (fence, rest) = text.split_at(length);
    (length >= 3 && !(mark == '`' && rest.contains('`'))).then_some(fence)
}

/// The parts of `markdown` outside its fenced code blocks.
fn outside_fences(markdown: &str) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut open: Option<&str> = None;
    let mut start = 0;
    let mut at = 0;
    for line in markdown.split_inclusive('\n') {
        let end = at + line.len();
        match (open, fence_of(line)) {
            (None, Some(mark)) => {
                parts.push(start..at);
                open = Some(mark);
            }
            (Some(opening), Some(mark)) if mark.starts_with(opening) && line.trim() == mark => {
                open = None;
                start = end;
            }
            _ => {}
        }
        at = end;
    }
    if open.is_none() {
        parts.push(start..markdown.len());
    }
    parts
}

/// The parts of `text` outside its code spans and, with `links`, its `[text](address)`
/// links.
fn outside_spans(text: &str, links: bool) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while let Some(offset) = text[at..].find(['`', '[']) {
        let from = at + offset;
        let skipped = if text[from..].starts_with('`') {
            code_span(&text[from..])
        } else {
            link(&text[from..]).filter(|_| links)
        };
        match skipped {
            Some(length) => {
                parts.push(start..from);
                start = from + length;
                at = start;
            }
            // An unmatched run of backticks is text as a whole.
            None => at = from + text[from..].len() - text[from..].trim_start_matches('`').len(),
        }
        if at == from {
            at += 1;
        }
    }
    parts.push(start..text.len());
    parts
}

/// The length of the code span `text` starts with.
fn code_span(text: &str) -> Option<usize> {
    let ticks = text.len() - text.trim_start_matches('`').len();
    let mut at = ticks;
    while let Some(offset) = text[at..].find('`') {
        let from = at + offset;
        let run = text[from..].len() - text[from..].trim_start_matches('`').len();
        if run == ticks {
            return Some(from + run);
        }
        at = from + run;
    }
    None
}

/// The length of the `[text](address)` link `text` starts with.
fn link(text: &str) -> Option<usize> {
    let closed = closing(text, '[', ']')?;
    text[closed..].starts_with('(').then_some(())?;
    Some(closed + closing(&text[closed..], '(', ')')?)
}

/// The length of `text` up to and with the `close` that ends the `open` it starts with.
fn closing(text: &str, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    for (at, character) in text.char_indices() {
        if character == open {
            depth += 1;
        } else if character == close {
            depth -= 1;
            if depth == 0 {
                return Some(at + close.len_utf8());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(text: &str, agents: &[&str]) -> (Vec<String>, bool) {
        let agents: Vec<(String, String)> = agents
            .iter()
            .map(|name| (format!("id-{name}"), name.to_string()))
            .collect();
        let found = mentions_in(text, &agents, &[], "id-Susan");
        (found.agents, found.everyone)
    }

    fn agents_in(text: &str, agents: &[&str]) -> Vec<String> {
        named(text, agents).0
    }

    #[test]
    fn finds_a_name_in_any_letter_case_and_with_punctuation_after_it() {
        for text in [
            "@Grace please",
            "ask @grace, now",
            "@GRACE's plan",
            "(@Grace)",
            "over to @Grace",
        ] {
            assert_eq!(agents_in(text, &["Grace"]), ["id-Grace"], "{text}");
        }
    }

    #[test]
    fn finds_no_name_inside_another_word() {
        for text in [
            "@Gracefully",
            "@Grace-like",
            "@Grace_2",
            "ada@Grace",
            "Grace",
            "@ Grace",
            "@Ada𠀀",
            "𠀀@Ada",
        ] {
            assert!(agents_in(text, &["Grace", "Ada"]).is_empty(), "{text}");
        }
    }

    #[test]
    fn takes_the_longest_name_and_everyone_who_has_it() {
        assert_eq!(
            agents_in("@Ada Lovelace knows", &["Ada", "Ada Lovelace"]),
            ["id-Ada Lovelace"]
        );
        let twins = [
            ("a".to_string(), "Ada".to_string()),
            ("b".to_string(), "ada".to_string()),
        ];
        assert_eq!(mentions_in("@Ada", &twins, &[], "c").agents, ["a", "b"]);
        assert_eq!(
            agents_in("@Ops @Grace", &["Ops @Grace", "Grace"]),
            ["id-Ops @Grace"]
        );
    }

    #[test]
    fn leaves_out_its_own_name_and_keeps_it_from_naming_another() {
        assert_eq!(
            agents_in("@Susan and @Peter", &["Susan", "Peter"]),
            ["id-Peter"]
        );
        let agents = [
            ("own".to_string(), "Ada Lovelace".to_string()),
            ("other".to_string(), "Ada".to_string()),
        ];
        assert!(
            mentions_in("@Ada Lovelace", &agents, &[], "own")
                .agents
                .is_empty()
        );
    }

    #[test]
    fn a_persons_longer_name_names_no_agent() {
        let agents = [("ada".to_string(), "Ada".to_string())];
        let people = ["Ada Lovelace".to_string(), "Everyone Example".to_string()];
        let named = |text: &str| mentions_in(text, &agents, &people, "own");
        for text in [
            "@Ada Lovelace knows",
            "@ada lovelace, done",
            "@Everyone Example",
        ] {
            assert_eq!(named(text), Mentions::default(), "{text}");
        }
        assert_eq!(named("@Ada Lovelace and @Ada").agents, ["ada"]);
        assert_eq!(named("@Ada Love").agents, ["ada"]);
        assert!(named("@Everyone, look").everyone);
        // A person and an agent of one name cannot be told apart, so the agent has it.
        let same = ["Ada".to_string()];
        assert_eq!(mentions_in("@Ada", &agents, &same, "own").agents, ["ada"]);
    }

    #[test]
    fn everyone_is_a_name_of_its_own() {
        assert_eq!(named("@Everyone, look", &["Peter"]), (vec![], true));
        assert_eq!(named("@everyones", &["Peter"]), (vec![], false));
        assert_eq!(
            named("@everyone and @Peter", &["Peter"]),
            (vec!["id-Peter".to_string()], true)
        );
    }

    #[test]
    fn compares_letter_case_one_character_at_a_time() {
        assert_eq!(agents_in("@İpek and", &["İpek"]), ["id-İpek"]);
        assert_eq!(agents_in("@ÉMILE", &["Émile"]), ["id-Émile"]);
    }

    #[test]
    fn a_web_address_holds_no_mention() {
        assert_eq!(
            agents_in(
                "@Grace see https://example.com/@Writer",
                &["Grace", "Writer"]
            ),
            ["id-Grace"]
        );
        assert_eq!(
            agents_in("www.example.com/@Writer then @Grace", &["Grace", "Writer"]),
            ["id-Grace"]
        );
    }

    #[test]
    fn code_and_links_hold_no_mention() {
        for text in [
            "`@Grace`",
            "``a ` @Grace``",
            "```\n@Grace\n```",
            "~~~sh\n@Grace\n~~~\n",
            "```\n@Grace is in a block that never ends",
            "```@Grace``` is in a code span",
            "[@Grace](https://example.com)",
        ] {
            assert!(agents_in(text, &["Grace"]).is_empty(), "{text}");
        }
        for text in [
            "a ` alone, @Grace",
            "```\ncode\n```\n@Grace",
            "```npm test``` fails.\n@Grace, can you check it?",
            "[note] @Grace",
            "[a](b) @Grace",
        ] {
            assert_eq!(agents_in(text, &["Grace"]), ["id-Grace"], "{text}");
        }
    }
}
