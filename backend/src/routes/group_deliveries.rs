//! Group Deliveries Route
//!
//! POST /agents/groups — what the delivery service says of the groups this agent is in:
//! their agents, their messages, and that the agent is asked to answer one. Served on
//! `AGENT_MESSAGES_PORT` alone, beside `POST /agents/agent-messages` and with its check of
//! who posted. The service sends the deliveries of one agent in order, and sends one again
//! until it gets an answer.

use axum::Router;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::config::CONFIG;
use crate::lib::log_redaction::err_json;
use crate::log_error;
use crate::protocol::chat_protocol::{
    MAX_AGENT_ID_CHARS, MAX_GROUP_MENTIONS, MAX_GROUP_MESSAGE_CHARS, UUID_V4, UUID_V4_MESSAGE,
};
use crate::routes::agent_messages::{
    Checked, invalid_type, issue, matching, max_chars, object, one_line, one_line_field,
    refused_delivery, string, unrecognized,
};
use crate::services::groups::group_service::{
    DeliveredGroupMessage, Delivery, GROUP_SERVICE, GroupAgent, GroupAuthor, GroupAuthorKind,
    GroupMembers,
};
use crate::services::inbound_message_service::STARTING;
use crate::support::http::{JsonBody, error_json, json};
use crate::support::{js, parse_iso};

pub fn router() -> Router {
    Router::new().route("/agents/groups", post(receive_group_delivery))
}

/// The longest id of a person or an agent.
const MAX_ID_CHARS: usize = 128;

/// A longer name is cut.
const MAX_NAME_CHARS: usize = 128;

/// The body of `POST /agents/groups`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupDelivery {
    Members(GroupMembers),
    Removed {
        group_id: String,
    },
    Deleted {
        group_id: String,
    },
    Message {
        group_id: String,
        message: DeliveredGroupMessage,
        history: bool,
    },
    Answer {
        group_id: String,
        message_id: String,
    },
}

/// The 202 body.
#[derive(Debug, Clone, Serialize)]
pub struct GroupDeliveryBody {
    pub status: &'static str,
}

fn uuid(path: &[&str], value: Option<&Value>) -> Checked<String> {
    matching(path, value, &UUID_V4, UUID_V4_MESSAGE)
}

fn boolean(path: &[&str], value: Option<&Value>) -> Checked<bool> {
    match value {
        Some(Value::Bool(flag)) => Ok(*flag),
        other => Err(invalid_type(path, "boolean", other)),
    }
}

/// A name on one line, cut to `MAX_NAME_CHARS`. A blank one is `id` instead.
fn name(path: &[&str], value: Option<&Value>, id: &str) -> Checked<String> {
    let line = js::slice16(&one_line(string(path, value)?), 0, MAX_NAME_CHARS);
    Ok(if line.is_empty() {
        id.to_string()
    } else {
        line
    })
}

fn mentions(value: Option<&Value>) -> Checked<Vec<String>> {
    let path = ["message", "mentions"];
    let items = match value {
        Some(Value::Array(items)) => items,
        other => return Err(invalid_type(&path, "array", other)),
    };
    if items.len() > MAX_GROUP_MENTIONS {
        let text = format!("Too big: expected array to have <={MAX_GROUP_MENTIONS} items");
        return Err(issue(&path, text));
    }
    items
        .iter()
        .map(|item| one_line_field(&path, Some(item), MAX_AGENT_ID_CHARS))
        .collect()
}

fn members(value: Option<&Value>) -> Checked<Vec<GroupAgent>> {
    let path = ["group", "members"];
    let items = match value {
        Some(Value::Array(items)) => items,
        other => return Err(invalid_type(&path, "array", other)),
    };
    items
        .iter()
        .map(|item| {
            let agent = object(&path, Some(item))?;
            let id = one_line_field(&["group", "members", "id"], agent.get("id"), MAX_ID_CHARS)?;
            let name = name(&["group", "members", "name"], agent.get("name"), &id)?;
            unrecognized(&path, agent, &["id", "name"])?;
            Ok(GroupAgent { id, name })
        })
        .collect()
}

fn group(value: Option<&Value>) -> Checked<GroupMembers> {
    let map = object(&["group"], value)?;
    let id = uuid(&["group", "id"], map.get("id"))?;
    let name = match map.get("name") {
        Some(Value::Null) => None,
        given => Some(name(&["group", "name"], given, "")?).filter(|name| !name.is_empty()),
    };
    let you = one_line_field(&["group", "you"], map.get("you"), MAX_ID_CHARS)?;
    let members = members(map.get("members"))?;
    unrecognized(&["group"], map, &["id", "name", "you", "members"])?;
    Ok(GroupMembers {
        id,
        name,
        you,
        members,
    })
}

fn author(value: Option<&Value>) -> Checked<GroupAuthor> {
    let map = object(&["message", "author"], value)?;
    let kind = match map.get("kind").and_then(Value::as_str) {
        Some("person") => GroupAuthorKind::Person,
        Some("agent") => GroupAuthorKind::Agent,
        _ => {
            return Err(issue(
                &["message", "author", "kind"],
                "Invalid option: expected one of \"person\"|\"agent\"",
            ));
        }
    };
    let id = one_line_field(&["message", "author", "id"], map.get("id"), MAX_ID_CHARS)?;
    let name = name(&["message", "author", "name"], map.get("name"), &id)?;
    unrecognized(&["message", "author"], map, &["kind", "id", "name"])?;
    Ok(GroupAuthor { kind, id, name })
}

fn seq(value: Option<&Value>) -> Checked<i64> {
    let path = ["message", "seq"];
    let Some(Value::Number(number)) = value else {
        return Err(invalid_type(&path, "number", value));
    };
    match number.as_i64() {
        Some(seq) if seq >= 1 => Ok(seq),
        _ => Err(issue(&path, "must be a whole number from 1")),
    }
}

fn created_at(value: Option<&Value>) -> Checked<DateTime<Utc>> {
    let path = ["message", "createdAt"];
    parse_iso(string(&path, value)?).ok_or_else(|| issue(&path, "must be an ISO 8601 time"))
}

fn message(value: Option<&Value>) -> Checked<DeliveredGroupMessage> {
    let map = object(&["message"], value)?;
    let id = uuid(&["message", "id"], map.get("id"))?;
    let seq = seq(map.get("seq"))?;
    let author = author(map.get("author"))?;
    let text = string(&["message", "text"], map.get("text"))?;
    max_chars(&["message", "text"], text, MAX_GROUP_MESSAGE_CHARS)?;
    if js::trim(text).is_empty() {
        return Err(issue(&["message", "text"], "must not be blank"));
    }
    let mentions = mentions(map.get("mentions"))?;
    let everyone = boolean(&["message", "everyone"], map.get("everyone"))?;
    if !matches!(map.get("replyTo"), Some(Value::Null)) {
        uuid(&["message", "replyTo"], map.get("replyTo"))?;
    }
    let created_at = created_at(map.get("createdAt"))?;
    let known = [
        "id",
        "seq",
        "author",
        "text",
        "mentions",
        "everyone",
        "replyTo",
        "createdAt",
    ];
    unrecognized(&["message"], map, &known)?;
    Ok(DeliveredGroupMessage {
        id,
        seq,
        author,
        text: text.to_string(),
        mentions,
        everyone,
        created_at,
    })
}

fn check_body(body: Option<&Value>) -> Checked<GroupDelivery> {
    let map: &Map<String, Value> = object(&[], body)?;
    let group_id = || uuid(&["groupId"], map.get("groupId"));
    let (delivery, known): (GroupDelivery, &[&str]) = match map.get("kind").and_then(Value::as_str)
    {
        Some("members") => (
            GroupDelivery::Members(group(map.get("group"))?),
            &["kind", "group"],
        ),
        Some("removed") => (
            GroupDelivery::Removed {
                group_id: group_id()?,
            },
            &["kind", "groupId"],
        ),
        Some("deleted") => (
            GroupDelivery::Deleted {
                group_id: group_id()?,
            },
            &["kind", "groupId"],
        ),
        Some("message") => (
            GroupDelivery::Message {
                group_id: group_id()?,
                message: message(map.get("message"))?,
                history: boolean(&["history"], map.get("history"))?,
            },
            &["kind", "groupId", "message", "history"],
        ),
        Some("answer") => (
            GroupDelivery::Answer {
                group_id: group_id()?,
                message_id: uuid(&["messageId"], map.get("messageId"))?,
            },
            &["kind", "groupId", "messageId"],
        ),
        _ => {
            return Err(issue(
                &["kind"],
                "Invalid option: expected one of \"members\"|\"removed\"|\"deleted\"|\"message\"|\"answer\"",
            ));
        }
    };
    unrecognized(&[], map, known)?;
    Ok(delivery)
}

/// The delivery a body holds, or the first thing that is wrong with it.
pub fn parse_group_delivery(body: Option<&Value>) -> Result<GroupDelivery, String> {
    check_body(body).map_err(|issue| issue.text())
}

async fn take(delivery: GroupDelivery) -> anyhow::Result<Delivery> {
    match delivery {
        GroupDelivery::Members(group) => GROUP_SERVICE.set_members(group).await,
        GroupDelivery::Removed { group_id } => GROUP_SERVICE.remove(&group_id).await,
        GroupDelivery::Deleted { group_id } => GROUP_SERVICE.delete(&group_id).await,
        GroupDelivery::Message {
            group_id,
            message,
            history,
        } => GROUP_SERVICE.receive(&group_id, message, history).await,
        GroupDelivery::Answer {
            group_id,
            message_id,
        } => GROUP_SERVICE.answer(&group_id, &message_id).await,
    }
}

/// POST /agents/groups
async fn receive_group_delivery(headers: HeaderMap, body: JsonBody) -> Response {
    if let Some(refused) = refused_delivery(&headers) {
        return refused;
    }
    let delivery = match parse_group_delivery(body.0.as_ref()) {
        Ok(delivery) => delivery,
        Err(error) => return error_json(400, error),
    };
    if CONFIG.agent_id().is_none_or(|id| id.is_empty()) {
        return error_json(503, STARTING);
    }
    // On a task of its own: the service can hang up before a delivery is done, and a stored
    // message still has to be decided on.
    let taken = tokio::spawn(take(delivery))
        .await
        .unwrap_or_else(|error| Err(error.into()));
    let status = match taken {
        Ok(Delivery::Accepted) => "accepted",
        Ok(Delivery::Duplicate) => "duplicate",
        Ok(Delivery::Ignored) => "ignored",
        // The body tells the service that the runtime has groups, and not this one.
        Ok(Delivery::UnknownGroup) => return error_json(404, "unknown-group"),
        Err(err) => {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[Groups] Could not take a delivery"
            );
            return error_json(500, "The delivery could not be stored.");
        }
    };
    json(202, GroupDeliveryBody { status })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::routes::agent_messages::testing::TOKEN_ID;
    use crate::support::http::testing::{TestResponse, app, request, send};

    const GROUP: &str = "9b2f6c1e-4a77-4c0e-8f3d-2d1c5b6a7e80";
    const MESSAGE: &str = "a636fe73-e7b4-4981-ae24-e45381e8ed59";
    const DELIVERY_TOKEN_ID: &str = "3c1f0a9e-7b2d-4e8f-9a61-5d4c3b2a1f0e";

    fn members_body() -> Value {
        json!({
            "kind": "members",
            "group": {
                "id": GROUP,
                "name": "Launch",
                "you": "agent-susan",
                "members": [
                    { "id": "agent-susan", "name": "Susan" },
                    { "id": "agent-peter", "name": "Peter" },
                ],
            },
        })
    }

    fn message_body() -> Value {
        json!({
            "kind": "message",
            "groupId": GROUP,
            "message": {
                "id": MESSAGE,
                "seq": 12,
                "author": { "kind": "person", "id": "user-ada", "name": "Ada" },
                "text": "Who can check the build?",
                "mentions": [],
                "everyone": false,
                "replyTo": null,
                "createdAt": "2026-12-28T10:15:00.000Z",
            },
            "history": true,
        })
    }

    /// The token id the listener expects, until the guard goes.
    struct Expected;

    impl Expected {
        fn set() -> Self {
            TOKEN_ID.set(Some(DELIVERY_TOKEN_ID.to_string()));
            Expected
        }
    }

    impl Drop for Expected {
        fn drop(&mut self) {
            TOKEN_ID.set(None);
        }
    }

    async fn post(body: Value, headers: &[(&str, &str)]) -> TestResponse {
        let mut req = request("POST", "/agents/groups", Some(body));
        for (name, value) in headers {
            req.headers_mut().insert(
                http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                value.parse().unwrap(),
            );
        }
        send(app(router()), req).await
    }

    #[tokio::test]
    async fn takes_a_delivery_from_the_delivery_service_alone() {
        assert_eq!(post(members_body(), &[]).await.status, 503);
        let _expected = Expected::set();
        let token = ("x-forwarded-token-id", DELIVERY_TOKEN_ID);
        assert_eq!(post(members_body(), &[]).await.status, 401);
        let other = ("x-forwarded-token-id", "another-token");
        assert_eq!(post(members_body(), &[other]).await.status, 401);
        let person = ("x-forwarded-user", "ada@example.com");
        assert_eq!(post(members_body(), &[person, token]).await.status, 403);
        // Past the check, the body is read.
        let res = post(json!({}), &[token]).await;
        assert_eq!(res.status, 400);
        assert_eq!(
            res.json(),
            json!({ "error": "kind: Invalid option: expected one of \"members\"|\"removed\"|\"deleted\"|\"message\"|\"answer\"" })
        );
    }

    #[test]
    fn reads_each_kind_of_delivery() {
        let GroupDelivery::Members(group) = parse_group_delivery(Some(&members_body())).unwrap()
        else {
            panic!("members");
        };
        assert_eq!(group.name.as_deref(), Some("Launch"));
        assert_eq!(group.you, "agent-susan");
        assert_eq!(group.members.len(), 2);

        let GroupDelivery::Message {
            message, history, ..
        } = parse_group_delivery(Some(&message_body())).unwrap()
        else {
            panic!("a message");
        };
        assert!(history);
        assert_eq!((message.seq, message.author.name.as_str()), (12, "Ada"));

        for kind in ["removed", "deleted"] {
            assert!(parse_group_delivery(Some(&json!({ "kind": kind, "groupId": GROUP }))).is_ok());
        }
        assert_eq!(
            parse_group_delivery(Some(
                &json!({ "kind": "answer", "groupId": GROUP, "messageId": MESSAGE })
            )),
            Ok(GroupDelivery::Answer {
                group_id: GROUP.into(),
                message_id: MESSAGE.into()
            })
        );
    }

    #[test]
    fn keeps_names_on_one_line_and_never_blank() {
        let mut body = members_body();
        body["group"]["name"] = json!(" \n ");
        body["group"]["members"][1]["name"] = json!("Peter\nthe \u{7}second");
        body["group"]["members"][0]["name"] = json!("");
        let GroupDelivery::Members(group) = parse_group_delivery(Some(&body)).unwrap() else {
            panic!("members");
        };
        assert_eq!(group.name, None);
        assert_eq!(group.members[0].name, "agent-susan");
        assert_eq!(group.members[1].name, "Peter the second");
    }

    #[test]
    fn refuses_a_body_that_does_not_match_the_contract() {
        let with = |path: &[&str], value: Value| {
            let mut body = message_body();
            let mut at = &mut body;
            for key in path {
                at = &mut at[*key];
            }
            *at = value;
            body
        };
        let cases = [
            (with(&["groupId"], json!("g")), "groupId: must be a uuid v4"),
            (
                with(&["history"], Value::Null),
                "history: Invalid input: expected boolean, received null",
            ),
            (
                with(&["extra"], json!(1)),
                "body: Unrecognized key: \"extra\"",
            ),
            (
                with(&["message", "seq"], json!(0)),
                "message.seq: must be a whole number from 1",
            ),
            (
                with(&["message", "seq"], json!(1.5)),
                "message.seq: must be a whole number from 1",
            ),
            (
                with(&["message", "text"], json!("  ")),
                "message.text: must not be blank",
            ),
            (
                with(&["message", "text"], json!("x".repeat(40_001))),
                "message.text: Too big: expected string to have <=40000 characters",
            ),
            (
                with(
                    &["message", "mentions"],
                    json!(["a", "b", "c", "d", "e", "f"]),
                ),
                "message.mentions: Too big: expected array to have <=5 items",
            ),
            (
                with(&["message", "author", "kind"], json!("bot")),
                "message.author.kind: Invalid option: expected one of \"person\"|\"agent\"",
            ),
            (
                with(&["message", "replyTo"], json!("x")),
                "message.replyTo: must be a uuid v4",
            ),
            (
                with(&["message", "createdAt"], json!("yesterday")),
                "message.createdAt: must be an ISO 8601 time",
            ),
            (
                with(&["message", "extra"], json!(1)),
                "message: Unrecognized key: \"extra\"",
            ),
        ];
        for (body, expected) in cases {
            assert_eq!(
                parse_group_delivery(Some(&body)).unwrap_err(),
                expected,
                "{body}"
            );
        }
    }
}
