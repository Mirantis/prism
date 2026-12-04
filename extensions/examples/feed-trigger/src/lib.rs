//! Tells the agent about new items in a JSON feed. The `feed` trigger polls
//! `$FEED_URL` every five minutes. The `push` trigger receives one item per
//! webhook request, signed with `FEED_WEBHOOK_SECRET`.

use hmac::{Hmac, KeyInit, Mac};
use prism_extension::http::Request;
use prism_extension::triggers::{Batch, Event, WebhookRequest};
use prism_extension::{Error, ErrorCode, Extension, Schedule, TriggerSpec, require_env};
use serde::Deserialize;
use sha2::Sha256;

const TRIGGERS: &[TriggerSpec] = &[
    TriggerSpec {
        name: "feed",
        description: "Checks the feed at FEED_URL for new items every five minutes.",
        schedule: Schedule::Every(300),
    },
    TriggerSpec {
        name: "push",
        description: "Receives the new items that the feed sends to the webhook URL.",
        schedule: Schedule::Webhook,
    },
];

/// The most items one poll reports.
const MAX_EVENTS: usize = 20;

const SIGNATURE_HEADER: &str = "x-feed-signature";
const SIGNATURE_PREFIX: &str = "sha256=";

/// One feed item. The feed is a JSON array of them, newest first.
#[derive(Deserialize)]
struct Item {
    id: String,
    title: String,
    url: String,
}

impl Item {
    fn into_event(self) -> Event {
        Event {
            request: format!(
                "A new item was posted: {} ({}). Tell the person about it.",
                self.title, self.url
            ),
            id: self.id,
        }
    }
}

struct FeedTrigger;

impl Extension for FeedTrigger {
    fn poll_trigger(trigger: String, cursor: Option<String>) -> Result<Batch, Error> {
        if trigger != "feed" {
            return Err(unknown_trigger(&trigger));
        }
        let items: Vec<Item> = Request::get(require_env("FEED_URL")?)
            .send()?
            .error_for_status()?
            .json()?;
        Ok(new_items(items, cursor))
    }

    fn verify_trigger(trigger: String, request: WebhookRequest) -> Result<Vec<Event>, Error> {
        if trigger != "push" {
            return Err(unknown_trigger(&trigger));
        }
        let secret = require_env("FEED_WEBHOOK_SECRET")
            .map_err(|error| Error::new(ErrorCode::Unauthorized, error.message))?;
        let signature = request
            .headers
            .iter()
            .find(|header| header.name.eq_ignore_ascii_case(SIGNATURE_HEADER))
            .map(|header| header.value.as_str());
        verify_signature(secret.as_bytes(), &request.body, signature)?;
        let item: Item = serde_json::from_slice(&request.body).map_err(|error| {
            Error::new(
                ErrorCode::InvalidInput,
                format!("the body is not a feed item: {error}"),
            )
        })?;
        Ok(vec![item.into_event()])
    }
}

fn unknown_trigger(trigger: &str) -> Error {
    Error::new(
        ErrorCode::InvalidInput,
        format!("unknown trigger: {trigger}"),
    )
}

/// The batch for `items`, newest first. `cursor` is the id of the newest item
/// already reported. The events are the items before it, or every item when
/// the feed does not hold it, and at most [`MAX_EVENTS`]. The next cursor is
/// the newest item's id, or `cursor` again when the feed is empty.
fn new_items(items: Vec<Item>, cursor: Option<String>) -> Batch {
    let unseen = cursor
        .as_deref()
        .and_then(|cursor| items.iter().position(|item| item.id == cursor))
        .unwrap_or(items.len());
    let next_cursor = items.first().map(|item| item.id.clone()).or(cursor);
    let events = items
        .into_iter()
        .take(unseen.min(MAX_EVENTS))
        .map(Item::into_event)
        .collect();
    Batch {
        events,
        cursor: next_cursor,
    }
}

/// Checks that `header` is `sha256=<hex>` and that the hex is the
/// HMAC-SHA256 of `body` with `secret`. The comparison takes constant time.
fn verify_signature(secret: &[u8], body: &[u8], header: Option<&str>) -> Result<(), Error> {
    let unauthorized = |message: &str| Error::new(ErrorCode::Unauthorized, message);
    let header =
        header.ok_or_else(|| unauthorized("the request has no x-feed-signature header"))?;
    let signature = header
        .strip_prefix(SIGNATURE_PREFIX)
        .and_then(decode_hex)
        .ok_or_else(|| unauthorized("x-feed-signature is not sha256=<hex>"))?;
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC takes a key of any length");
    mac.update(body);
    mac.verify_slice(&signature)
        .map_err(|_| unauthorized("the signature does not match the body"))
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect()
}

prism_extension::export!(
    FeedTrigger,
    name = "Feed trigger",
    hosts = ["$FEED_URL"],
    env = ["FEED_URL", "FEED_WEBHOOK_SECRET"],
    triggers = TRIGGERS,
);

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(ids: &[&str]) -> Vec<Item> {
        ids.iter()
            .map(|id| Item {
                id: id.to_string(),
                title: format!("Item {id}"),
                url: format!("https://example.com/{id}"),
            })
            .collect()
    }

    fn ids(batch: &Batch) -> Vec<&str> {
        batch.events.iter().map(|event| event.id.as_str()).collect()
    }

    #[test]
    fn reports_every_item_on_the_first_poll() {
        let batch = new_items(feed(&["3", "2", "1"]), None);
        assert_eq!(ids(&batch), ["3", "2", "1"]);
        assert_eq!(batch.cursor.as_deref(), Some("3"));
        assert_eq!(
            batch.events[0].request,
            "A new item was posted: Item 3 (https://example.com/3). Tell the person about it."
        );
    }

    #[test]
    fn reports_the_items_newer_than_the_cursor() {
        let batch = new_items(feed(&["5", "4", "3", "2"]), Some("3".into()));
        assert_eq!(ids(&batch), ["5", "4"]);
        assert_eq!(batch.cursor.as_deref(), Some("5"));
    }

    #[test]
    fn reports_nothing_when_the_newest_item_is_the_cursor() {
        let batch = new_items(feed(&["3", "2"]), Some("3".into()));
        assert!(batch.events.is_empty());
        assert_eq!(batch.cursor.as_deref(), Some("3"));
    }

    #[test]
    fn keeps_the_cursor_for_an_empty_feed() {
        let batch = new_items(Vec::new(), Some("3".into()));
        assert!(batch.events.is_empty());
        assert_eq!(batch.cursor.as_deref(), Some("3"));
    }

    #[test]
    fn reports_at_most_twenty_items() {
        let all: Vec<String> = (0..30).rev().map(|id| id.to_string()).collect();
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        let batch = new_items(feed(&all), Some("gone".into()));
        assert_eq!(ids(&batch), &all[..20]);
        assert_eq!(batch.cursor.as_deref(), Some("29"));
    }

    fn sign(secret: &[u8], body: &[u8]) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret).unwrap();
        mac.update(body);
        let hex: String = mac
            .finalize()
            .into_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        format!("sha256={hex}")
    }

    #[test]
    fn accepts_a_valid_signature() {
        let body = br#"{"id":"1","title":"A","url":"https://example.com/1"}"#;
        let header = sign(b"secret", body);
        assert!(verify_signature(b"secret", body, Some(&header)).is_ok());
        let upper = format!("sha256={}", header["sha256=".len()..].to_uppercase());
        assert!(verify_signature(b"secret", body, Some(&upper)).is_ok());
    }

    #[test]
    fn refuses_a_missing_or_wrong_signature() {
        let body = b"{}";
        let wrong_key = sign(b"other", body);
        let wrong_body = sign(b"secret", b"{ }");
        let bare_hex = sign(b"secret", body).replace("sha256=", "");
        for header in [
            None,
            Some(wrong_key.as_str()),
            Some(wrong_body.as_str()),
            Some(bare_hex.as_str()),
            Some("sha256=zz"),
            Some("sha256=abc"),
            Some("sha256="),
        ] {
            let error = verify_signature(b"secret", body, header).unwrap_err();
            assert_eq!(error.code, ErrorCode::Unauthorized, "{header:?}");
        }
    }
}
