//! The extension details that the `prism-extension` custom section holds, as
//! JSON built at compile time.

/// The version of the `prism:extension` interface that this SDK builds.
pub const INTERFACE: &str = "1.4.0";

/// The longest prompt section, in characters.
const MAX_PROMPT_CHARS: usize = 4000;

/// The shortest poll interval, in seconds.
const MIN_INTERVAL_SECONDS: u32 = 60;

/// The longest poll interval, in seconds: one week.
const MAX_INTERVAL_SECONDS: u32 = 7 * 24 * 60 * 60;

/// The longest page refresh interval, in seconds: one day.
const MAX_REFRESH_SECONDS: u32 = 24 * 60 * 60;

pub struct Details<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub version: &'a str,
    /// The authors as `CARGO_PKG_AUTHORS` gives them: joined with `:`.
    pub authors: &'a str,
    pub license: &'a str,
    /// Empty when the package names no repository.
    pub source: &'a str,
    /// Empty when the package has no description.
    pub description: &'a str,
    pub hosts: &'a [&'a str],
    pub env: &'a [&'a str],
    /// Calls the agent's model.
    pub model: bool,
    /// Checks every tool call before it runs.
    pub tool_policy: bool,
    /// Sees the text of every tool result.
    pub result_filter: bool,
    pub worker: bool,
    pub hooks: &'a [Hook],
    /// A section of the system prompt. Empty when the extension adds none.
    pub prompt: &'a str,
    pub tools: &'a [ToolSpec],
    pub triggers: &'a [TriggerSpec],
    pub pages: &'a [PageSpec],
}

/// A tool the agent can call. [`Extension::call_tool`](crate::Extension::call_tool)
/// runs it.
#[derive(Clone, Copy, Debug)]
pub struct ToolSpec {
    /// Lowercase letters, digits, `_` and `-`, starting with a letter, at most
    /// 64 characters.
    pub name: &'static str,
    /// What the tool does. The model reads it.
    pub description: &'static str,
    /// The parameters as a JSON Schema object. The details hold it as written.
    pub parameters: &'static str,
}

/// An outside event source that starts agent work.
#[derive(Clone, Copy, Debug)]
pub struct TriggerSpec {
    /// Lowercase letters, digits, `_` and `-`, starting with a letter, at most
    /// 64 characters.
    pub name: &'static str,
    /// What the trigger watches. The person who enables the extension reads it.
    pub description: &'static str,
    pub schedule: Schedule,
}

/// A page of the web UI that the extension draws. The sidebar lists its title.
/// [`Extension::render_page`](crate::Extension::render_page) draws it.
#[derive(Clone, Copy, Debug)]
pub struct PageSpec {
    /// Lowercase letters, digits, `_` and `-`, starting with a letter, at most
    /// 64 characters.
    pub name: &'static str,
    /// What the sidebar shows.
    pub title: &'static str,
    /// Seconds between reads while the page is visible. Use `None` for event updates only.
    pub refresh_seconds: Option<u32>,
}

/// A point in the agent's work where Prism calls one of the extension's hook
/// methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hook {
    /// [`Extension::conversation_start`](crate::Extension::conversation_start).
    ConversationStart,
    /// [`Extension::prompt_submit`](crate::Extension::prompt_submit).
    PromptSubmit,
    /// [`Extension::before_tool`](crate::Extension::before_tool).
    BeforeTool,
    /// [`Extension::after_tool`](crate::Extension::after_tool).
    AfterTool,
    /// [`Extension::turn_end`](crate::Extension::turn_end).
    TurnEnd,
}

impl Hook {
    /// The name the details list.
    pub const fn name(self) -> &'static str {
        match self {
            Hook::ConversationStart => "conversation-start",
            Hook::PromptSubmit => "prompt-submit",
            Hook::BeforeTool => "before-tool",
            Hook::AfterTool => "after-tool",
            Hook::TurnEnd => "turn-end",
        }
    }
}

/// When Prism asks a trigger for events.
#[derive(Clone, Copy, Debug)]
pub enum Schedule {
    /// Prism calls [`Extension::poll_trigger`](crate::Extension::poll_trigger)
    /// every this many seconds, at least 60.
    Every(u32),
    /// Prism calls [`Extension::verify_trigger`](crate::Extension::verify_trigger)
    /// for each request to the trigger's webhook URL.
    Webhook,
}

impl Details<'_> {
    /// Stops the build when the details miss a value that Prism requires.
    pub const fn check(&self) {
        assert!(
            !self.authors.is_empty(),
            "set `authors` in the extension's Cargo.toml"
        );
        assert!(
            !self.license.is_empty(),
            "set `license` in the extension's Cargo.toml"
        );
        let mut index = 0;
        while index < self.hosts.len() {
            let host = self.hosts[index].as_bytes();
            if let [b'$', name @ ..] = host {
                assert!(
                    contains(self.env, name),
                    "a `$NAME` host needs NAME in `env`"
                );
            }
            index += 1;
        }
        assert!(
            char_count(self.prompt.as_bytes()) <= MAX_PROMPT_CHARS,
            "the prompt section is longer than 4000 characters"
        );
        let mut index = 0;
        while index < self.tools.len() {
            let tool = &self.tools[index];
            assert!(
                is_feature_name(tool.name.as_bytes()),
                "a tool name is 1 to 64 of a-z, 0-9, `_` and `-`, starting with a letter"
            );
            assert!(
                matches!(tool.parameters.as_bytes(), [b'{', ..]),
                "a tool's parameters are a JSON Schema object"
            );
            index += 1;
        }
        let mut index = 0;
        while index < self.triggers.len() {
            let trigger = &self.triggers[index];
            assert!(
                is_feature_name(trigger.name.as_bytes()),
                "a trigger name is 1 to 64 of a-z, 0-9, `_` and `-`, starting with a letter"
            );
            if let Schedule::Every(seconds) = trigger.schedule {
                assert!(
                    seconds >= MIN_INTERVAL_SECONDS,
                    "a trigger polls at most once every 60 seconds"
                );
                assert!(
                    seconds <= MAX_INTERVAL_SECONDS,
                    "a trigger polls at least once a week (604800 seconds)"
                );
            }
            index += 1;
        }
        let mut index = 0;
        while index < self.pages.len() {
            let page = &self.pages[index];
            assert!(
                is_feature_name(page.name.as_bytes()),
                "a page name is 1 to 64 of a-z, 0-9, `_` and `-`, starting with a letter"
            );
            if let Some(seconds) = page.refresh_seconds {
                assert!(
                    seconds > 0 && seconds <= MAX_REFRESH_SECONDS,
                    "a page refreshes every 1 to 86400 seconds"
                );
            }
            assert!(!page.title.is_empty(), "a page has a title");
            index += 1;
        }
    }

    /// Writes the details as JSON into `out` and returns the length of the
    /// JSON. Bytes past the end of `out` are counted but not written, so an
    /// empty `out` gives the length.
    pub const fn write_json(&self, out: &mut [u8]) -> usize {
        let mut json = Writer { out, len: 0 };
        json.raw(b"{\"interface\":");
        json.string(INTERFACE, false);
        json.raw(b",\"id\":");
        json.string(self.id, false);
        json.raw(b",\"name\":");
        json.string(self.name, false);
        json.raw(b",\"version\":");
        json.string(self.version, false);
        json.raw(b",\"author\":");
        json.string(self.authors, true);
        json.raw(b",\"license\":");
        json.string(self.license, false);
        if !self.source.is_empty() {
            json.raw(b",\"source\":");
            json.string(self.source, false);
        }
        if !self.description.is_empty() {
            json.raw(b",\"description\":");
            json.string(self.description, false);
        }
        json.raw(b",\"hosts\":");
        json.list(self.hosts);
        json.raw(b",\"env\":");
        json.list(self.env);
        if self.model {
            json.raw(b",\"model\":true");
        }
        if self.tool_policy {
            json.raw(b",\"toolPolicy\":true");
        }
        if self.worker {
            json.raw(b",\"worker\":true");
        }
        if !self.hooks.is_empty() {
            json.raw(b",\"hooks\":[");
            let mut index = 0;
            while index < self.hooks.len() {
                if index > 0 {
                    json.byte(b',');
                }
                json.string(self.hooks[index].name(), false);
                index += 1;
            }
            json.byte(b']');
        }
        if self.result_filter {
            json.raw(b",\"resultFilter\":true");
        }
        if !self.prompt.is_empty() {
            json.raw(b",\"prompt\":");
            json.string(self.prompt, false);
        }
        if !self.tools.is_empty() {
            json.raw(b",\"tools\":[");
            let mut index = 0;
            while index < self.tools.len() {
                let tool = &self.tools[index];
                if index > 0 {
                    json.byte(b',');
                }
                json.raw(b"{\"name\":");
                json.string(tool.name, false);
                json.raw(b",\"description\":");
                json.string(tool.description, false);
                json.raw(b",\"parameters\":");
                json.raw(tool.parameters.as_bytes());
                json.byte(b'}');
                index += 1;
            }
            json.byte(b']');
        }
        if !self.triggers.is_empty() {
            json.raw(b",\"triggers\":[");
            let mut index = 0;
            while index < self.triggers.len() {
                let trigger = &self.triggers[index];
                if index > 0 {
                    json.byte(b',');
                }
                json.raw(b"{\"name\":");
                json.string(trigger.name, false);
                json.raw(b",\"description\":");
                json.string(trigger.description, false);
                match trigger.schedule {
                    Schedule::Every(seconds) => {
                        json.raw(b",\"intervalSeconds\":");
                        json.number(seconds);
                    }
                    Schedule::Webhook => json.raw(b",\"webhook\":true"),
                }
                json.byte(b'}');
                index += 1;
            }
            json.byte(b']');
        }
        if !self.pages.is_empty() {
            json.raw(b",\"pages\":[");
            let mut index = 0;
            while index < self.pages.len() {
                let page = &self.pages[index];
                if index > 0 {
                    json.byte(b',');
                }
                json.raw(b"{\"name\":");
                json.string(page.name, false);
                json.raw(b",\"title\":");
                json.string(page.title, false);
                if let Some(seconds) = page.refresh_seconds {
                    json.raw(b",\"refreshSeconds\":");
                    json.number(seconds);
                }
                json.byte(b'}');
                index += 1;
            }
            json.byte(b']');
        }
        json.raw(b"}");
        json.len
    }
}

/// The number of characters in UTF-8 `bytes`: every byte that does not continue
/// a character.
const fn char_count(bytes: &[u8]) -> usize {
    let mut count = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] & 0xC0 != 0x80 {
            count += 1;
        }
        index += 1;
    }
    count
}

const fn contains(list: &[&str], wanted: &[u8]) -> bool {
    let mut index = 0;
    while index < list.len() {
        let item = list[index].as_bytes();
        if item.len() == wanted.len() {
            let mut at = 0;
            while at < item.len() && item[at] == wanted[at] {
                at += 1;
            }
            if at == item.len() {
                return true;
            }
        }
        index += 1;
    }
    false
}

/// Whether `name` matches `[a-z][a-z0-9_-]{0,63}`.
const fn is_feature_name(name: &[u8]) -> bool {
    if name.is_empty() || name.len() > 64 || !name[0].is_ascii_lowercase() {
        return false;
    }
    let mut index = 1;
    while index < name.len() {
        let byte = name[index];
        if !(byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_' || byte == b'-') {
            return false;
        }
        index += 1;
    }
    true
}

struct Writer<'a> {
    out: &'a mut [u8],
    len: usize,
}

impl Writer<'_> {
    const fn byte(&mut self, byte: u8) {
        if self.len < self.out.len() {
            self.out[self.len] = byte;
        }
        self.len += 1;
    }

    const fn raw(&mut self, bytes: &[u8]) {
        let mut index = 0;
        while index < bytes.len() {
            self.byte(bytes[index]);
            index += 1;
        }
    }

    /// A JSON string. With `authors`, each `:` becomes `, `.
    const fn string(&mut self, value: &str, authors: bool) {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let bytes = value.as_bytes();
        self.byte(b'"');
        let mut index = 0;
        while index < bytes.len() {
            match bytes[index] {
                b':' if authors => self.raw(b", "),
                b'"' => self.raw(b"\\\""),
                b'\\' => self.raw(b"\\\\"),
                byte if byte < 0x20 => {
                    self.raw(b"\\u00");
                    self.byte(HEX[(byte >> 4) as usize]);
                    self.byte(HEX[(byte & 0xf) as usize]);
                }
                byte => self.byte(byte),
            }
            index += 1;
        }
        self.byte(b'"');
    }

    /// A number in decimal.
    const fn number(&mut self, value: u32) {
        let mut digits = [0; 10];
        let mut count = 0;
        let mut rest = value;
        loop {
            digits[count] = b'0' + (rest % 10) as u8;
            count += 1;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        while count > 0 {
            count -= 1;
            self.byte(digits[count]);
        }
    }

    const fn list(&mut self, items: &[&str]) {
        self.byte(b'[');
        let mut index = 0;
        while index < items.len() {
            if index > 0 {
                self.byte(b',');
            }
            self.string(items[index], false);
            index += 1;
        }
        self.byte(b']');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(details: &Details) -> String {
        let mut out = vec![0; details.write_json(&mut [])];
        let len = details.write_json(&mut out);
        assert_eq!(len, out.len());
        String::from_utf8(out).unwrap()
    }

    fn details() -> Details<'static> {
        Details {
            id: "hello-command",
            name: "Hello command",
            version: "0.1.0",
            authors: "Ada Lovelace <ada@example.com>:Example Author",
            license: "Apache-2.0",
            source: "https://github.com/example/hello-command",
            description: "Says hello.",
            hosts: &["api.example.com", "$EXAMPLE_URL"],
            env: &["EXAMPLE_URL"],
            model: false,
            tool_policy: false,
            result_filter: false,
            worker: false,
            hooks: &[],
            prompt: "",
            tools: &[],
            triggers: &[],
            pages: &[],
        }
    }

    const TOOL: ToolSpec = ToolSpec {
        name: "word_count",
        description: "Counts words.",
        parameters: r#"{"type":"object","properties":{"text":{"type":"string"}}}"#,
    };

    #[test]
    fn writes_every_field() {
        assert_eq!(
            json(&details()),
            r#"{"interface":"1.4.0","id":"hello-command","name":"Hello command","version":"0.1.0","author":"Ada Lovelace <ada@example.com>, Example Author","license":"Apache-2.0","source":"https://github.com/example/hello-command","description":"Says hello.","hosts":["api.example.com","$EXAMPLE_URL"],"env":["EXAMPLE_URL"]}"#
        );
    }

    #[test]
    fn omits_an_empty_source_and_description() {
        let details = Details {
            source: "",
            description: "",
            hosts: &[],
            env: &[],
            ..details()
        };
        assert_eq!(
            json(&details),
            r#"{"interface":"1.4.0","id":"hello-command","name":"Hello command","version":"0.1.0","author":"Ada Lovelace <ada@example.com>, Example Author","license":"Apache-2.0","hosts":[],"env":[]}"#
        );
    }

    #[test]
    fn writes_the_features() {
        let details = Details {
            source: "",
            description: "",
            hosts: &[],
            env: &[],
            model: true,
            tool_policy: true,
            result_filter: true,
            worker: true,
            hooks: &[Hook::PromptSubmit, Hook::TurnEnd],
            prompt: "Use \"word_count\".",
            tools: &[TOOL],
            triggers: &[
                TriggerSpec {
                    name: "feed",
                    description: "Polls a feed.",
                    schedule: Schedule::Every(300),
                },
                TriggerSpec {
                    name: "push",
                    description: "Receives pushes.",
                    schedule: Schedule::Webhook,
                },
            ],
            pages: &[PageSpec {
                name: "activity",
                title: "Tool activity",
                refresh_seconds: Some(2),
            }],
            ..details()
        };
        details.check();
        assert_eq!(
            json(&details),
            concat!(
                r#"{"interface":"1.4.0","id":"hello-command","name":"Hello command","version":"0.1.0","#,
                r#""author":"Ada Lovelace <ada@example.com>, Example Author","license":"Apache-2.0","#,
                r#""hosts":[],"env":[],"model":true,"toolPolicy":true,"worker":true,"#,
                r#""hooks":["prompt-submit","turn-end"],"resultFilter":true,"#,
                r#""prompt":"Use \"word_count\".","#,
                r#""tools":[{"name":"word_count","description":"Counts words.","#,
                r#""parameters":{"type":"object","properties":{"text":{"type":"string"}}}}],"#,
                r#""triggers":[{"name":"feed","description":"Polls a feed.","intervalSeconds":300},"#,
                r#"{"name":"push","description":"Receives pushes.","webhook":true}],"#,
                r#""pages":[{"name":"activity","title":"Tool activity","refreshSeconds":2}]}"#
            )
        );
    }

    #[test]
    fn writes_each_feature_alone() {
        let details = Details {
            tool_policy: true,
            ..details()
        };
        let value: serde_json::Value = serde_json::from_str(&json(&details)).unwrap();
        assert_eq!(value["toolPolicy"], true);
        assert!(value.get("model").is_none());
        assert!(value.get("resultFilter").is_none());
        assert!(value.get("prompt").is_none());
        assert!(value.get("tools").is_none());
        assert!(value.get("triggers").is_none());
    }

    #[test]
    fn writes_numbers() {
        for seconds in [60, 300, 86_400, u32::MAX] {
            let triggers = [TriggerSpec {
                name: "feed",
                description: "",
                schedule: Schedule::Every(seconds),
            }];
            let details = Details {
                triggers: &triggers,
                ..details()
            };
            let value: serde_json::Value = serde_json::from_str(&json(&details)).unwrap();
            assert_eq!(value["triggers"][0]["intervalSeconds"], seconds);
        }
    }

    #[test]
    fn escapes_strings() {
        let details = Details {
            description: "A \"quoted\" back\\slash,\ttab, newline\n and é",
            ..details()
        };
        let value: serde_json::Value = serde_json::from_str(&json(&details)).unwrap();
        assert_eq!(value["description"], details.description);
    }

    #[test]
    fn builds_in_a_const() {
        const DETAILS: Details = Details {
            id: "a",
            name: "A",
            version: "1.0.0",
            authors: "A",
            license: "MIT",
            source: "",
            description: "",
            hosts: &[],
            env: &[],
            model: true,
            tool_policy: false,
            result_filter: false,
            worker: false,
            hooks: &[],
            prompt: "",
            tools: &[],
            triggers: &[TriggerSpec {
                name: "feed",
                description: "",
                schedule: Schedule::Every(60),
            }],
            pages: &[],
        };
        const LEN: usize = {
            DETAILS.check();
            DETAILS.write_json(&mut [])
        };
        const JSON: [u8; LEN] = {
            let mut out = [0; LEN];
            DETAILS.write_json(&mut out);
            out
        };
        assert_eq!(
            std::str::from_utf8(&JSON).unwrap(),
            r#"{"interface":"1.4.0","id":"a","name":"A","version":"1.0.0","author":"A","license":"MIT","hosts":[],"env":[],"model":true,"triggers":[{"name":"feed","description":"","intervalSeconds":60}]}"#
        );
    }

    #[test]
    #[should_panic(expected = "a `$NAME` host needs NAME in `env`")]
    fn refuses_a_host_variable_missing_from_env() {
        Details {
            env: &[],
            ..details()
        }
        .check();
    }

    #[test]
    fn checks_names() {
        for (name, valid) in [
            ("word_count", true),
            ("a", true),
            ("feed-2", true),
            (&*"a".repeat(64), true),
            (&*"a".repeat(65), false),
            ("", false),
            ("2feed", false),
            ("_feed", false),
            ("Feed", false),
            ("feed.x", false),
        ] {
            assert_eq!(is_feature_name(name.as_bytes()), valid, "{name}");
        }
    }

    #[test]
    #[should_panic(expected = "a tool name is 1 to 64")]
    fn refuses_a_bad_tool_name() {
        let tools = [ToolSpec {
            name: "Word count",
            ..TOOL
        }];
        Details {
            tools: &tools,
            ..details()
        }
        .check();
    }

    #[test]
    #[should_panic(expected = "a tool's parameters are a JSON Schema object")]
    fn refuses_parameters_that_are_not_an_object() {
        let tools = [ToolSpec {
            parameters: "[]",
            ..TOOL
        }];
        Details {
            tools: &tools,
            ..details()
        }
        .check();
    }

    #[test]
    #[should_panic(expected = "a trigger name is 1 to 64")]
    fn refuses_a_bad_trigger_name() {
        let triggers = [TriggerSpec {
            name: "",
            description: "",
            schedule: Schedule::Webhook,
        }];
        Details {
            triggers: &triggers,
            ..details()
        }
        .check();
    }

    #[test]
    #[should_panic(expected = "a trigger polls at most once every 60 seconds")]
    fn refuses_a_short_interval() {
        let triggers = [TriggerSpec {
            name: "feed",
            description: "",
            schedule: Schedule::Every(59),
        }];
        Details {
            triggers: &triggers,
            ..details()
        }
        .check();
    }

    #[test]
    #[should_panic(expected = "the prompt section is longer than 4000 characters")]
    fn refuses_a_long_prompt() {
        let prompt = "a".repeat(4001);
        Details {
            prompt: &prompt,
            ..details()
        }
        .check();
    }

    #[test]
    fn counts_the_prompt_in_characters() {
        let prompt = "ä".repeat(4000);
        Details {
            prompt: &prompt,
            ..details()
        }
        .check();
    }

    #[test]
    #[should_panic(expected = "a trigger polls at least once a week (604800 seconds)")]
    fn refuses_a_long_interval() {
        let triggers = [TriggerSpec {
            name: "feed",
            description: "",
            schedule: Schedule::Every(604_801),
        }];
        Details {
            triggers: &triggers,
            ..details()
        }
        .check();
    }

    #[test]
    #[should_panic(expected = "a page refreshes every 1 to 86400 seconds")]
    fn refuses_a_page_refresh_longer_than_a_day() {
        let pages = [PageSpec {
            name: "clock",
            title: "Clock",
            refresh_seconds: Some(86_401),
        }];
        Details {
            pages: &pages,
            ..details()
        }
        .check();
    }
}
