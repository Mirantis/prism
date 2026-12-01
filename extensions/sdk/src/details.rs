//! The extension details that the `prism-extension` custom section holds, as
//! JSON built at compile time.

/// The version of the `prism:extension` interface that this SDK builds.
pub const INTERFACE: &str = "1.0.0";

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
        json.raw(b"}");
        json.len
    }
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
        }
    }

    #[test]
    fn writes_every_field() {
        assert_eq!(
            json(&details()),
            r#"{"interface":"1.0.0","id":"hello-command","name":"Hello command","version":"0.1.0","author":"Ada Lovelace <ada@example.com>, Example Author","license":"Apache-2.0","source":"https://github.com/example/hello-command","description":"Says hello.","hosts":["api.example.com","$EXAMPLE_URL"],"env":["EXAMPLE_URL"]}"#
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
            r#"{"interface":"1.0.0","id":"hello-command","name":"Hello command","version":"0.1.0","author":"Ada Lovelace <ada@example.com>, Example Author","license":"Apache-2.0","hosts":[],"env":[]}"#
        );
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
            r#"{"interface":"1.0.0","id":"a","name":"A","version":"1.0.0","author":"A","license":"MIT","hosts":[],"env":[]}"#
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
}
