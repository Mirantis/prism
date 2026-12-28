//! Who a request names as its sender, from the headers the Mirantis Agent Platform ingress writes.

use std::sync::LazyLock;

use http::HeaderMap;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::lib::origin_guard::header_text;
use crate::support::js;

/// The most code points kept from each ingress header value.
const MAX_SENDER_CHARS: usize = 128;

/// The headers the Mirantis Agent Platform ingress names the signed-in caller in. It strips any
/// copy a client sent, and omits the id and the display name when it has none.
const FORWARDED_USER_HEADER: &str = "x-forwarded-user";
const FORWARDED_USER_ID_HEADER: &str = "x-forwarded-user-id";
const FORWARDED_USER_DISPLAY_NAME_HEADER: &str = "x-forwarded-user-display-name";

static SENDER_UNSAFE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[<>:\x00-\x1f\x7f]").expect("valid regex"));

/// Who the ingress says sent a request: the id that a group knows the person by, and the
/// name to show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardedSender {
    pub id: String,
    pub name: String,
}

/// One header value, or `None` when the header is absent: each byte read as Latin-1
/// and repeated headers joined with `, `, as Node gives it.
pub fn header_of(headers: &HeaderMap, name: &str) -> Option<String> {
    header_text(headers, name)
}

/// A name or id made safe to show: no angle brackets, colons or control characters, and
/// capped.
pub fn clean_sender(value: Option<&str>) -> Option<String> {
    let value = value.filter(|v| !v.is_empty())?;
    let cleaned = SENDER_UNSAFE.replace_all(value, "");
    let capped: String = js::trim(&cleaned).chars().take(MAX_SENDER_CHARS).collect();
    (!capped.is_empty()).then_some(capped)
}

/// `decodeURIComponent`: `None` for a malformed escape or bytes that are not UTF-8.
fn decode_uri_component(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            // Exactly two hex digits, as `decodeURIComponent` reads them: no sign.
            let hex = bytes.get(i + 1..i + 3)?;
            if !hex.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The display name header, which the ingress always percent-encodes.
fn decoded_display_name(value: Option<&str>) -> Option<String> {
    let value = value.filter(|v| !v.is_empty())?;
    clean_sender(Some(&decode_uri_component(value)?))
}

/// Who is on this connection, from the ingress's headers. The id is the signed-in
/// person's user id. The name is their display name. Each falls back to
/// `x-forwarded-user`, the person's email or user id, when the ingress omits it.
///
/// The ingress writes the headers for a private port after it signed the caller in, and
/// strips any copy a client sent. The name is for display. The id decides whose words a
/// group's message is (`group_service.rs`): the agent takes a message as a request only
/// when it comes from its author. A runtime reached some other way, such as in local
/// development, reads what the client wrote, so its port belongs behind the ingress.
pub fn sender_of(headers: &HeaderMap) -> Option<ForwardedSender> {
    let legacy = clean_sender(header_of(headers, FORWARDED_USER_HEADER).as_deref());
    let id = clean_sender(header_of(headers, FORWARDED_USER_ID_HEADER).as_deref())
        .or_else(|| legacy.clone())?;
    let name =
        decoded_display_name(header_of(headers, FORWARDED_USER_DISPLAY_NAME_HEADER).as_deref())
            .or(legacy)
            .unwrap_or_else(|| id.clone());
    Some(ForwardedSender { id, name })
}

/// The id of the signed-in person as the ingress writes it, to compare with an id the platform
/// gives. `sender_of` has the one to show, in which two ids can read alike.
pub fn forwarded_id(headers: &HeaderMap) -> Option<String> {
    [FORWARDED_USER_ID_HEADER, FORWARDED_USER_HEADER]
        .into_iter()
        .find_map(|name| header_of(headers, name).filter(|id| clean_sender(Some(id)).is_some()))
}

#[cfg(test)]
mod tests {
    use http::HeaderValue;

    use super::*;

    fn headers(pairs: &[(&'static str, &[u8])]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.append(*name, HeaderValue::from_bytes(value).unwrap());
        }
        map
    }

    #[test]
    fn keeps_the_id_of_the_person_as_the_ingress_writes_it() {
        let (id, user) = ("x-forwarded-user-id", "x-forwarded-user");
        for (given, expected) in [
            (vec![(id, b"u:1".as_slice()), (user, b"ada")], Some("u:1")),
            (vec![(id, b"::"), (user, b"f:9b2f:ada")], Some("f:9b2f:ada")),
            (vec![(user, b":")], None),
        ] {
            let map = headers(&given);
            assert_eq!(forwarded_id(&map).as_deref(), expected);
            // A connection has both ids or none.
            assert_eq!(sender_of(&map).is_some(), expected.is_some());
        }
    }

    #[test]
    fn reads_header_bytes_as_latin_1_like_node() {
        let map = headers(&[("x-forwarded-user", b"j\xe4ri\xc3\xa4")]);
        assert_eq!(
            header_of(&map, "x-forwarded-user").as_deref(),
            Some("j\u{e4}ri\u{c3}\u{a4}")
        );
        let sender = sender_of(&map).unwrap();
        assert_eq!(sender.id, "j\u{e4}ri\u{c3}\u{a4}");
    }

    #[test]
    fn refuses_a_signed_escape_and_falls_back_like_decode_uri_component() {
        assert_eq!(decode_uri_component("%+5"), None);
        assert_eq!(decode_uri_component("%-1"), None);
        assert_eq!(decode_uri_component("%4"), None);
        assert_eq!(
            decode_uri_component("J%C3%A4ri").as_deref(),
            Some("J\u{e4}ri")
        );
        let map = headers(&[
            ("x-forwarded-user", b"jari@example.com"),
            ("x-forwarded-user-display-name", b"%+5"),
        ]);
        assert_eq!(sender_of(&map).unwrap().name, "jari@example.com");
    }
}
