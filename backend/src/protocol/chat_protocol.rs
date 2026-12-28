//! The chat socket's wire contract, `/api/ws`, version 2.
//!
//! This module is the contract: the gateway parses every inbound frame with these
//! types and builds every outbound one from them. Each client keeps its own copy
//! of the shapes, and the recorded frames in `src/protocol/fixtures/` are what
//! hold all of them to this one. Client authors read `docs/websocket-protocol.md`.
//!
//! Every frame is JSON text except voice and dictation audio, which travels as
//! binary frames outside this contract.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::ThreadMode;
use crate::constants::MAX_ATTACHMENTS_PER_MESSAGE;
use crate::db::models::MessageRole;
use crate::types::{InvokeError, InvokeErrorType};

/// The version a client names in `hello`. There is one; an older client is told to update.
pub const PROTOCOL_VERSION: i64 = 2;

/// Close codes the server uses, in the 4000 range the WebSocket spec leaves to
/// applications. A client acts on the code, never on the reason text.
#[derive(Debug, Clone, Copy)]
pub struct CloseCodes {
    /// The client speaks another protocol version, or skipped `hello`. Update the client.
    pub protocol_unsupported: u16,
    /// No `hello` arrived in time.
    pub hello_timeout: u16,
    /// The socket fell too far behind to be sent to. Reconnect and resume.
    pub slow_consumer: u16,
    /// A newer connection took this one's place at the per-agent cap. Reconnect if still wanted.
    pub replaced: u16,
}

pub const CLOSE_CODES: CloseCodes = CloseCodes {
    protocol_unsupported: 4426,
    hello_timeout: 4408,
    slow_consumer: 4008,
    replaced: 4001,
};

/// How long the server waits for `hello` before it closes the socket.
pub const HELLO_TIMEOUT_MS: i64 = 5_000;

/// The largest text frame the server reads. A 100 MB default is a denial of service.
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;

/// The longest message a person can send, in characters. Four bytes a character
/// at worst still leaves it inside `MAX_FRAME_BYTES`.
pub const MAX_MESSAGE_CHARS: usize = 200_000;

/// The longest text of a message to a group, in UTF-16 code units.
pub const MAX_GROUP_MESSAGE_CHARS: usize = 40_000;

/// The most agents one group message names.
pub const MAX_GROUP_MENTIONS: usize = 5;

/// The longest id of an agent.
pub const MAX_AGENT_ID_CHARS: usize = 64;

/// How often a client pings, and how long it waits for the `pong`, before it treats the socket as dead.
pub const CLIENT_PING_INTERVAL_MS: i64 = 25_000;
pub const CLIENT_PONG_DEADLINE_MS: i64 = 10_000;

/// A version-4 uuid, the only id a client may choose for a message. Checked
/// rather than trusted because it becomes the row's primary key.
pub static UUID_V4: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$")
        .expect("valid regex")
});

/// The message of a value that is not a v4 uuid.
pub const UUID_V4_MESSAGE: &str = "must be a uuid v4";

/// Any uuid. Threads and attachments are minted by the server, which does not
/// promise a version.
pub static UUID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
        .expect("valid regex")
});

/// The message of a value that is not a uuid.
pub const UUID_MESSAGE: &str = "must be a uuid";

/// Whether `text` is a version-4 uuid.
pub fn is_uuid_v4(text: &str) -> bool {
    UUID_V4.is_match(text)
}

/// Whether `text` is a uuid of any version.
pub fn is_uuid(text: &str) -> bool {
    UUID.is_match(text)
}

/// A client's name for one request, echoed back as `re` on the answer: 1 to 64
/// characters.
pub const REQUEST_ID_MAX_CHARS: usize = 64;

// ============================================================================
// Client → server
// ============================================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloClient {
    /// 1 to 64 characters.
    pub name: String,
    /// At most 64 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HelloResume {
    /// 1 to 64 characters.
    pub stream_id: String,
    /// A non-negative integer.
    pub seq: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloPayload {
    /// An integer.
    pub protocol: i64,
    pub client: HelloClient,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<HelloResume>,
    /// `true` asks for the events of group conversations too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<bool>,
}

/// `{ type: 'hello', id, payload }`, the first frame a client sends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "hello")]
pub struct HelloFrame {
    pub id: String,
    pub payload: HelloPayload,
}

/// The group a sent message is for, and whom it names there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendGroup {
    /// The group's id, a v4 uuid.
    pub id: String,
    /// The message's place in the group, from 1.
    pub seq: i64,
    /// The ids of the agents it names, at most `MAX_GROUP_MENTIONS`.
    pub mentions: Vec<String>,
    /// It names every agent of the group.
    pub everyone: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendMessage {
    /// A v4 uuid (`must be a uuid v4`).
    pub id: String,
    /// A uuid (`must be a uuid`). Absent on a message to a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// At most `MAX_MESSAGE_CHARS` characters, and `MAX_GROUP_MESSAGE_CHARS` to a group.
    pub content: String,
    /// Uuids, at most `MAX_ATTACHMENTS_PER_MESSAGE`; `[]` when absent. A message
    /// needs text or an attachment (`a message needs text or an attachment`). A
    /// message to a group has none.
    #[serde(default)]
    pub attachment_ids: Vec<String>,
    /// Set on a message to a group, in place of `thread_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<SendGroup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SendPayload {
    pub message: SendMessage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SendFrame {
    pub id: String,
    pub payload: SendPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelPayload {
    /// A uuid.
    pub thread_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CancelFrame {
    pub id: String,
    pub payload: CancelPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PingFrame {
    pub id: String,
}

/// Voice and dictation keep the fields they had; `docs/voice-chat.md` and
/// `docs/dictation.md` describe them, and the gateway reads each one with care
/// of its own. The envelope is what changes: any object, `{}` when absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LooseFrame {
    pub id: String,
    #[serde(default)]
    pub payload: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DictationStopPayload {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictationStopFrame {
    pub id: String,
    #[serde(default)]
    pub payload: DictationStopPayload,
}

/// The payload of `on_call`: whether the person on this connection is on a group's call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnCallPayload {
    pub group_id: String,
    /// The call, or `None` once they are on none.
    pub call_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnCallFrame {
    pub id: String,
    pub payload: OnCallPayload,
}

/// Every frame a client may send after `hello`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ClientFrame {
    #[serde(rename = "send")]
    Send(SendFrame),
    #[serde(rename = "cancel")]
    Cancel(CancelFrame),
    #[serde(rename = "ping")]
    Ping(PingFrame),
    #[serde(rename = "voice_start")]
    VoiceStart(LooseFrame),
    #[serde(rename = "voice_stop")]
    VoiceStop(LooseFrame),
    #[serde(rename = "on_call")]
    OnCall(OnCallFrame),
    #[serde(rename = "dictation_start")]
    DictationStart(LooseFrame),
    #[serde(rename = "dictation_stop")]
    DictationStop(DictationStopFrame),
}

impl ClientFrame {
    /// The frame's `type`.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Send(_) => "send",
            Self::Cancel(_) => "cancel",
            Self::Ping(_) => "ping",
            Self::VoiceStart(_) => "voice_start",
            Self::VoiceStop(_) => "voice_stop",
            Self::OnCall(_) => "on_call",
            Self::DictationStart(_) => "dictation_start",
            Self::DictationStop(_) => "dictation_stop",
        }
    }

    /// The request id the answer names as `re`.
    pub fn id(&self) -> &str {
        match self {
            Self::Send(f) => &f.id,
            Self::Cancel(f) => &f.id,
            Self::Ping(f) => &f.id,
            Self::VoiceStart(f) | Self::VoiceStop(f) | Self::DictationStart(f) => &f.id,
            Self::OnCall(f) => &f.id,
            Self::DictationStop(f) => &f.id,
        }
    }
}

/// Validates a `hello` frame as the contract's schema does: `type` is `hello`,
/// `id` is 1 to 64 characters, `payload.protocol` an integer, `payload.client.name`
/// 1 to 64 characters, `payload.client.version` at most 64, and `payload.resume`,
/// when present, has a `streamId` of 1 to 64 characters and a non-negative
/// integer `seq`. `payload.groups` is a boolean when present. Unknown keys are
/// dropped. `Err` holds the first issue's message, worded as zod 4 words it.
pub fn parse_hello_frame(raw: &Value) -> Result<HelloFrame, String> {
    let mut issues = zod::Issues::default();
    let frame = zod::object(Some(raw), &mut issues).map(|obj| {
        zod::literal(obj.get("type"), "hello", &mut issues);
        let id = zod::request_id(obj.get("id"), &mut issues);
        let payload = zod::object(obj.get("payload"), &mut issues).map(|payload| {
            let protocol = zod::int(payload.get("protocol"), &mut issues);
            let client = zod::object(payload.get("client"), &mut issues).map(|client| {
                let name = zod::string(client.get("name"), Some(1), Some(64), &mut issues);
                let version = match client.get("version") {
                    None => None,
                    some => zod::string(some, None, Some(64), &mut issues),
                };
                HelloClient {
                    name: name.unwrap_or_default(),
                    version,
                }
            });
            let resume = match payload.get("resume") {
                None => None,
                some => zod::object(some, &mut issues).map(|resume| {
                    let stream_id =
                        zod::string(resume.get("streamId"), Some(1), Some(64), &mut issues);
                    let seq = zod::int(resume.get("seq"), &mut issues);
                    if let Some(seq) = seq {
                        zod::nonnegative(seq, &mut issues);
                    }
                    HelloResume {
                        stream_id: stream_id.unwrap_or_default(),
                        seq: seq.unwrap_or_default() as i64,
                    }
                }),
            };
            let groups = match payload.get("groups") {
                None => None,
                some => zod::boolean(some, &mut issues),
            };
            (protocol, client, resume, groups)
        });
        (id, payload)
    });
    issues.first()?;
    let Some((Some(id), Some((Some(protocol), Some(client), resume, groups)))) = frame else {
        return Err(zod::INVALID_INPUT.to_string());
    };
    Ok(HelloFrame {
        id,
        payload: HelloPayload {
            protocol: protocol as i64,
            client,
            resume,
            groups,
        },
    })
}

/// Validates a frame a client sends after `hello`: a `type` naming one of the
/// `ClientFrame` variants, `id` of 1 to 64 characters, and that variant's
/// payload. A `send` message has a v4 uuid `id` (`must be a uuid v4`), a uuid
/// `threadId` (`must be a uuid`), `content` of at most `MAX_MESSAGE_CHARS`
/// characters, at most `MAX_ATTACHMENTS_PER_MESSAGE` uuid `attachmentIds`
/// (`[]` when absent), and text or an attachment
/// (`a message needs text or an attachment`, checked after the fields). One with a
/// `group` (`SendGroup`) has no `threadId` and no attachments, and text of at most
/// `MAX_GROUP_MESSAGE_CHARS` characters. A `cancel` payload has a uuid `threadId`, and an
/// `on_call` payload a v4 uuid `groupId` and a `callId` that is a uuid or `null`.
/// Voice and dictation payloads are any object (`{}` when absent);
/// `dictation_stop`'s `commit` is a boolean when present. Unknown keys are dropped.
/// `Err` holds the first issue's message, as the gateway's `nack` sends it, worded as
/// zod 4 words it.
pub fn parse_client_frame(raw: &Value) -> Result<ClientFrame, String> {
    let mut issues = zod::Issues::default();
    let Some(obj) = zod::object(Some(raw), &mut issues) else {
        return Err(issues.first().unwrap_err());
    };
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let frame = match kind {
        "send" => {
            let id = zod::request_id(obj.get("id"), &mut issues);
            let message = zod::object(obj.get("payload"), &mut issues)
                .and_then(|payload| zod::send_message(payload.get("message"), &mut issues));
            id.zip(message).map(|(id, message)| {
                ClientFrame::Send(SendFrame {
                    id,
                    payload: SendPayload { message },
                })
            })
        }
        "cancel" => {
            let id = zod::request_id(obj.get("id"), &mut issues);
            let thread_id = zod::object(obj.get("payload"), &mut issues).and_then(|payload| {
                zod::matching(
                    payload.get("threadId"),
                    &UUID,
                    UUID_MESSAGE,
                    None,
                    &mut issues,
                )
            });
            id.zip(thread_id).map(|(id, thread_id)| {
                ClientFrame::Cancel(CancelFrame {
                    id,
                    payload: CancelPayload { thread_id },
                })
            })
        }
        "on_call" => {
            let id = zod::request_id(obj.get("id"), &mut issues);
            let payload = zod::object(obj.get("payload"), &mut issues).and_then(|payload| {
                let group_id = zod::matching(
                    payload.get("groupId"),
                    &UUID_V4,
                    UUID_V4_MESSAGE,
                    None,
                    &mut issues,
                );
                let call_id = match payload.get("callId") {
                    Some(Value::Null) => Some(None),
                    some => zod::matching(some, &UUID, UUID_MESSAGE, None, &mut issues).map(Some),
                };
                let (group_id, call_id) = group_id.zip(call_id)?;
                Some(OnCallPayload { group_id, call_id })
            });
            id.zip(payload)
                .map(|(id, payload)| ClientFrame::OnCall(OnCallFrame { id, payload }))
        }
        "ping" => zod::request_id(obj.get("id"), &mut issues)
            .map(|id| ClientFrame::Ping(PingFrame { id })),
        "voice_start" | "voice_stop" | "dictation_start" => {
            let id = zod::request_id(obj.get("id"), &mut issues);
            let payload = match obj.get("payload") {
                None => Some(Map::new()),
                some => zod::record(some, &mut issues),
            };
            id.zip(payload).map(|(id, payload)| {
                let frame = LooseFrame { id, payload };
                match kind {
                    "voice_start" => ClientFrame::VoiceStart(frame),
                    "voice_stop" => ClientFrame::VoiceStop(frame),
                    _ => ClientFrame::DictationStart(frame),
                }
            })
        }
        "dictation_stop" => {
            let id = zod::request_id(obj.get("id"), &mut issues);
            let payload = match obj.get("payload") {
                None => Some(DictationStopPayload::default()),
                some => zod::object(some, &mut issues).map(|payload| DictationStopPayload {
                    commit: match payload.get("commit") {
                        None => None,
                        some => zod::boolean(some, &mut issues),
                    },
                }),
            };
            id.zip(payload)
                .map(|(id, payload)| ClientFrame::DictationStop(DictationStopFrame { id, payload }))
        }
        _ => {
            return Err(format!(
                "Invalid discriminator value. Expected {}",
                CLIENT_FRAME_TYPES
                    .iter()
                    .map(|t| format!("'{t}'"))
                    .collect::<Vec<_>>()
                    .join(" | ")
            ));
        }
    };
    issues.first()?;
    frame.ok_or_else(|| zod::INVALID_INPUT.to_string())
}

/// The `type` of every frame a client may send after `hello`, in the order the
/// contract lists them.
const CLIENT_FRAME_TYPES: [&str; 8] = [
    "send",
    "cancel",
    "ping",
    "voice_start",
    "voice_stop",
    "on_call",
    "dictation_start",
    "dictation_stop",
];

/// Validation as the contract's zod 4 schemas do it: every field is checked in the
/// schema's key order, every issue is kept, and the first one's message is the
/// answer. A check that runs after a field's type was wrong does not run, as zod
/// skips the checks of an aborted value.
mod zod {
    use serde_json::{Map, Value};

    use super::{
        MAX_AGENT_ID_CHARS, MAX_ATTACHMENTS_PER_MESSAGE, MAX_GROUP_MENTIONS,
        MAX_GROUP_MESSAGE_CHARS, MAX_MESSAGE_CHARS, SendGroup, SendMessage, UUID, UUID_MESSAGE,
        UUID_V4, UUID_V4_MESSAGE,
    };
    use crate::support::js;

    pub(super) const INVALID_INPUT: &str = "Invalid input";

    /// The issues found so far, each with whether it aborts the checks after it.
    #[derive(Default)]
    pub(super) struct Issues(Vec<(String, bool)>);

    impl Issues {
        fn push(&mut self, message: impl Into<String>, aborts: bool) {
            self.0.push((message.into(), aborts));
        }

        /// The first issue's message, as `Err`.
        pub(super) fn first(&self) -> Result<(), String> {
            match self.0.first() {
                Some((message, _)) => Err(message.clone()),
                None => Ok(()),
            }
        }

        fn len(&self) -> usize {
            self.0.len()
        }

        /// Whether an issue from `start` on aborts later checks.
        fn aborted_since(&self, start: usize) -> bool {
            self.0[start..].iter().any(|(_, aborts)| *aborts)
        }
    }

    /// zod's name for a JSON value's type; `undefined` for a missing one.
    fn received(value: Option<&Value>) -> &'static str {
        match value {
            None => "undefined",
            Some(Value::Null) => "null",
            Some(Value::Bool(_)) => "boolean",
            Some(Value::Number(_)) => "number",
            Some(Value::String(_)) => "string",
            Some(Value::Array(_)) => "array",
            Some(Value::Object(_)) => "object",
        }
    }

    fn invalid_type(expected: &str, value: Option<&Value>, issues: &mut Issues) {
        issues.push(
            format!(
                "Invalid input: expected {expected}, received {}",
                received(value)
            ),
            true,
        );
    }

    pub(super) fn object<'a>(
        value: Option<&'a Value>,
        issues: &mut Issues,
    ) -> Option<&'a Map<String, Value>> {
        match value {
            Some(Value::Object(map)) => Some(map),
            other => {
                invalid_type("object", other, issues);
                None
            }
        }
    }

    /// `z.record(z.string(), z.unknown())`.
    pub(super) fn record(value: Option<&Value>, issues: &mut Issues) -> Option<Map<String, Value>> {
        match value {
            Some(Value::Object(map)) => Some(map.clone()),
            other => {
                invalid_type("record", other, issues);
                None
            }
        }
    }

    pub(super) fn literal(value: Option<&Value>, expected: &str, issues: &mut Issues) {
        if value.and_then(Value::as_str) != Some(expected) {
            issues.push(format!("Invalid input: expected \"{expected}\""), true);
        }
    }

    pub(super) fn boolean(value: Option<&Value>, issues: &mut Issues) -> Option<bool> {
        match value {
            Some(Value::Bool(flag)) => Some(*flag),
            other => {
                invalid_type("boolean", other, issues);
                None
            }
        }
    }

    /// `z.string()` with its `min` and `max` lengths in UTF-16 code units.
    pub(super) fn string(
        value: Option<&Value>,
        min: Option<usize>,
        max: Option<usize>,
        issues: &mut Issues,
    ) -> Option<String> {
        let Some(Value::String(text)) = value else {
            invalid_type("string", value, issues);
            return None;
        };
        let len = js::len16(text);
        if let Some(min) = min.filter(|min| len < *min) {
            issues.push(
                format!("Too small: expected string to have >={min} characters"),
                false,
            );
        }
        if let Some(max) = max.filter(|max| len > *max) {
            issues.push(
                format!("Too big: expected string to have <={max} characters"),
                false,
            );
        }
        Some(text.clone())
    }

    /// A string that must match `pattern`, worded with `message` when it does not.
    pub(super) fn matching(
        value: Option<&Value>,
        pattern: &regex::Regex,
        message: &str,
        max: Option<usize>,
        issues: &mut Issues,
    ) -> Option<String> {
        let text = string(value, None, max, issues)?;
        if !pattern.is_match(&text) {
            issues.push(message, false);
        }
        Some(text)
    }

    /// A client's name for one request: 1 to 64 characters.
    pub(super) fn request_id(value: Option<&Value>, issues: &mut Issues) -> Option<String> {
        string(value, Some(1), Some(super::REQUEST_ID_MAX_CHARS), issues)
    }

    /// `z.number().int()`, within the safe integer range.
    pub(super) fn int(value: Option<&Value>, issues: &mut Issues) -> Option<f64> {
        let Some(number) = value.and_then(Value::as_f64) else {
            invalid_type("number", value, issues);
            return None;
        };
        if number.fract() != 0.0 {
            issues.push("Invalid input: expected int, received number", true);
            return None;
        }
        const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
        if number > MAX_SAFE {
            issues.push("Too big: expected int to be <=9007199254740991", false);
        } else if number < -MAX_SAFE {
            issues.push("Too small: expected int to be >=-9007199254740991", false);
        }
        Some(number)
    }

    /// `.nonnegative()`.
    pub(super) fn nonnegative(number: f64, issues: &mut Issues) {
        if number < 0.0 {
            issues.push("Too small: expected number to be >=0", false);
        }
    }

    /// A `send` request's message, with the check that it holds text or a file run
    /// after its fields, unless one of them aborted it.
    pub(super) fn send_message(value: Option<&Value>, issues: &mut Issues) -> Option<SendMessage> {
        let start = issues.len();
        let message = object(value, issues)?;
        let id = matching(message.get("id"), &UUID_V4, UUID_V4_MESSAGE, None, issues);
        let to_group = message.contains_key("group");
        let thread_id = if to_group {
            if message.contains_key("threadId") {
                issues.push("a message to a group has no threadId", false);
            }
            None
        } else {
            Some(matching(
                message.get("threadId"),
                &UUID,
                UUID_MESSAGE,
                None,
                issues,
            )?)
        };
        let max_chars = if to_group {
            MAX_GROUP_MESSAGE_CHARS
        } else {
            MAX_MESSAGE_CHARS
        };
        let content = string(message.get("content"), None, Some(max_chars), issues);
        let attachment_ids = match message.get("attachmentIds") {
            None => Some(Vec::new()),
            Some(Value::Array(items)) => {
                let ids: Vec<Option<String>> = items
                    .iter()
                    .map(|item| matching(Some(item), &UUID, UUID_MESSAGE, None, issues))
                    .collect();
                if items.len() > MAX_ATTACHMENTS_PER_MESSAGE {
                    issues.push(
                        format!(
                            "Too big: expected array to have <={MAX_ATTACHMENTS_PER_MESSAGE} items"
                        ),
                        false,
                    );
                }
                ids.into_iter().collect::<Option<Vec<String>>>()
            }
            other => {
                invalid_type("array", other, issues);
                None
            }
        };
        let group = match message.get("group") {
            None => None,
            some => Some(send_group(some, issues)),
        };
        if !issues.aborted_since(start) {
            let has_text = content
                .as_deref()
                .is_some_and(|content| !js::trim(content).is_empty());
            let has_file = attachment_ids.as_ref().is_some_and(|ids| !ids.is_empty());
            if to_group && has_file {
                issues.push("a message to a group has no attachments", false);
            }
            if !has_text && !has_file {
                issues.push("a message needs text or an attachment", false);
            }
        }
        Some(SendMessage {
            id: id?,
            thread_id,
            content: content?,
            attachment_ids: attachment_ids?,
            group: match group {
                Some(group) => Some(group?),
                None => None,
            },
        })
    }

    /// The `group` of a `send` request's message.
    fn send_group(value: Option<&Value>, issues: &mut Issues) -> Option<SendGroup> {
        let group = object(value, issues)?;
        let id = matching(group.get("id"), &UUID_V4, UUID_V4_MESSAGE, None, issues);
        let seq = int(group.get("seq"), issues);
        if seq.is_some_and(|seq| seq < 1.0) {
            issues.push("Too small: expected number to be >=1", false);
        }
        let mentions = match group.get("mentions") {
            Some(Value::Array(items)) => {
                let ids: Vec<Option<String>> = items
                    .iter()
                    .map(|item| string(Some(item), Some(1), Some(MAX_AGENT_ID_CHARS), issues))
                    .collect();
                if items.len() > MAX_GROUP_MENTIONS {
                    issues.push(
                        format!("Too big: expected array to have <={MAX_GROUP_MENTIONS} items"),
                        false,
                    );
                }
                ids.into_iter().collect::<Option<Vec<String>>>()
            }
            other => {
                invalid_type("array", other, issues);
                None
            }
        };
        let everyone = boolean(group.get("everyone"), issues);
        Some(SendGroup {
            id: id?,
            seq: seq? as i64,
            mentions: mentions?,
            everyone: everyone?,
        })
    }
}

// ============================================================================
// Server → client
// ============================================================================

/// The state of one conversation's work, as every client sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TurnState {
    Queued,
    Running,
    Idle,
}

impl TurnState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Idle => "idle",
        }
    }
}

/// How a turn that went idle ended. Absent on a thread that was only ever queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TurnOutcome {
    Completed,
    Cancelled,
    Failed,
}

impl TurnOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}

/// The step a running turn is on: the step's number in the turn, from 1, and the
/// name of the tool call that started it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnStep {
    pub index: usize,
    pub tool: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnEventPayload {
    pub thread_id: String,
    pub state: TurnState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<TurnOutcome>,
    /// What went wrong, when `outcome` is `failed`. Written for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The step of a `running` turn, once a tool call started one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<TurnStep>,
    /// The group whose conversation this is. Sent for a group's conversation alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

/// The `error` of a failed turn. The details go to the log.
pub const TURN_FAILED: &str = "The agent could not answer. Try again.";

/// The `error` of a turn that failed on the spending limit, which a retry does not lift.
pub const SPENDING_LIMIT_REACHED: &str = "The AI spending limit is reached.";

/// The `error` of a turn whose reply is an error report.
pub fn turn_error(error: &InvokeError) -> &'static str {
    match error.kind {
        InvokeErrorType::BudgetExceeded => SPENDING_LIMIT_REACHED,
        InvokeErrorType::Generic => TURN_FAILED,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentPayload {
    pub id: String,
    pub filename: String,
    pub media_type: String,
    pub size_bytes: i64,
    pub category: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expired: Option<bool>,
    /// The message's text shows this image at its place, as `![alt](attachment:<id>)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline: Option<bool>,
}

/// What a message from another agent is: a `message`, an `ask` that waits for an
/// answer, a `notice` the delivery service itself sends, or a message in a `group` both
/// are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentMessageKind {
    Message,
    Ask,
    Notice,
    Group,
}

impl AgentMessageKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Ask => "ask",
            Self::Notice => "notice",
            Self::Group => "group",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionCardOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionCardQuestion {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    pub options: Vec<QuestionCardOption>,
    /// The label of the option the agent recommends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended: Option<String>,
    pub allow_other: bool,
    pub multi_select: bool,
}

/// One question's answer: indexes into its options, and the person's own words. A blank has neither.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionCardAnswer {
    pub options: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
}

/// Who answered a card, from the ingress headers. For display only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionCardPerson {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionCardStatus {
    Waiting,
    Answered,
    AnsweredInChat,
}

impl QuestionCardStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Answered => "answered",
            Self::AnsweredInChat => "answered_in_chat",
        }
    }
}

/// A block on an AGENT message: the agent's questions, with answer options to choose from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "question_card", rename_all = "camelCase")]
pub struct QuestionCardBlock {
    pub id: String,
    pub status: QuestionCardStatus,
    /// One short line from the agent, in plain text, shown above the questions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intro: Option<String>,
    pub questions: Vec<QuestionCardQuestion>,
    /// The most UTF-16 code units the answer route takes for one question's own answer.
    pub other_max_length: u64,
    /// In the order of `questions`. Set when `status` is `answered`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<Vec<QuestionCardAnswer>>,
    /// Null when the ingress headers hold no person. Set when `status` is `answered`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "::serde_with::rust::double_option"
    )]
    pub answered_by: Option<Option<QuestionCardPerson>>,
}

/// A block on an AGENT message: what the model wrote while it reasoned, as plain text.
/// Clients show it folded, before the message's content. `docs/websocket-protocol.md`
/// is the contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "reasoning")]
pub struct ReasoningBlock {
    pub text: String,
}

/// A block on an AGENT message: components the agent chose to show. The message's
/// content is the same UI as plain text. `docs/websocket-protocol.md` is the contract.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "generated_ui", rename_all = "camelCase")]
pub struct GeneratedUiBlock {
    pub version: u32,
    pub id: String,
    pub root: String,
    pub elements: indexmap::IndexMap<String, GeneratedUiElement>,
    /// Set by the first press of a Button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressed: Option<GeneratedUiPress>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedUiPress {
    pub element_id: String,
    pub label: String,
    /// Null when the press names no person.
    pub by: Option<QuestionCardPerson>,
}

/// One component. `props` and `children` exist only on the types that have them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum GeneratedUiElement {
    Card {
        #[serde(default)]
        props: UiCardProps,
        children: Vec<String>,
    },
    Heading {
        props: UiTextProps,
    },
    Text {
        props: UiTextProps,
    },
    Fields {
        props: UiFieldsProps,
    },
    Table {
        props: UiTableProps,
    },
    Chart {
        props: UiChartProps,
    },
    Comparison {
        props: UiComparisonProps,
    },
    Checklist {
        props: UiChecklistProps,
    },
    Image {
        props: UiImageProps,
    },
    Note {
        props: UiTextProps,
    },
    Divider {},
    Actions {
        children: Vec<String>,
    },
    LinkButton {
        props: UiLinkButtonProps,
    },
    Button {
        props: UiButtonProps,
    },
}

impl GeneratedUiElement {
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Card { .. } => "Card",
            Self::Heading { .. } => "Heading",
            Self::Text { .. } => "Text",
            Self::Fields { .. } => "Fields",
            Self::Table { .. } => "Table",
            Self::Chart { .. } => "Chart",
            Self::Comparison { .. } => "Comparison",
            Self::Checklist { .. } => "Checklist",
            Self::Image { .. } => "Image",
            Self::Note { .. } => "Note",
            Self::Divider {} => "Divider",
            Self::Actions { .. } => "Actions",
            Self::LinkButton { .. } => "LinkButton",
            Self::Button { .. } => "Button",
        }
    }

    pub fn children(&self) -> &[String] {
        match self {
            Self::Card { children, .. } | Self::Actions { children } => children,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiCardProps {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiTextProps {
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiField {
    pub label: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiFieldsProps {
    pub fields: Vec<UiField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiTableProps {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiChartKind {
    Bar,
    Line,
    Area,
    Pie,
}

impl UiChartKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::Line => "line",
            Self::Area => "area",
            Self::Pie => "pie",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiSeries {
    pub name: String,
    pub values: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UiChartProps {
    pub kind: UiChartKind,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_label: Option<String>,
    pub categories: Vec<String>,
    pub series: Vec<UiSeries>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiComparisonOption {
    pub title: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiComparisonProps {
    pub rows: Vec<String>,
    pub options: Vec<UiComparisonOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiChecklistItem {
    pub text: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiChecklistProps {
    pub items: Vec<UiChecklistItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiImageProps {
    /// `attachment:<id>`, one of the message's own attachments.
    pub attachment: String,
    pub alt: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiLinkButtonProps {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UiButtonStyle {
    Primary,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiButtonProps {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<UiButtonStyle>,
}

/// What the row of a group message has more than any other row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupRow {
    /// The message's id in the group.
    pub group_message_id: String,
    /// Its place in the group, null until the runtime has it.
    pub group_seq: Option<i64>,
    /// Sent only when true: the runtime has not received the message from its author.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relayed: bool,
}

/// One message, for any role. A client upserts it by `id`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageEventPayload {
    pub id: String,
    pub thread_id: String,
    pub role: MessageRole,
    pub content: String,
    pub triggered_by: String,
    pub tool_calls: Option<Vec<Value>>,
    pub blocks: Option<Vec<Value>>,
    pub is_compacted: bool,
    /// A verbose turn's step: text the turn delivers before its reply, except the text
    /// that introduces a generated UI. Clients fold marked messages.
    pub step: bool,
    /// ISO 8601 with milliseconds. Clients order a thread by `(createdAt, id)`.
    pub created_at: String,
    pub attachments: Option<Vec<AttachmentPayload>>,
    /// Who wrote a USER message, when the Mirantis Agent Platform sign-in named the connection.
    /// `sender_id` tells one person from another; compare it with `welcome.you.id`.
    /// `sender_name` is for display. Neither is ever used to decide what is allowed.
    pub sender_id: Option<String>,
    pub sender_name: Option<String>,
    /// What a message from another agent is (`triggeredBy: AGENT_MESSAGE`). Null
    /// on every other message.
    #[serde(default)]
    pub agent_message_kind: Option<AgentMessageKind>,
    /// Sent on a message of a group alone.
    #[serde(default, flatten, skip_serializing_if = "Option::is_none")]
    pub group: Option<GroupRow>,
    /// The group whose conversation this is. Sent for a group's conversation alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadEventPayload {
    pub thread_id: String,
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    /// A created thread's title is a placeholder, such as the daily thread's, that the
    /// first message naming the thread replaces. Sent only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub title_is_placeholder: bool,
    /// The group whose conversation this is. Sent for a group's conversation alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

/// An extension's page has new data, so an open copy of it reads the page again.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageEventPayload {
    pub extension_id: String,
    pub page: String,
}

/// Everything the stream carries. Each has a `seq`, so a client that misses some
/// can say where it stopped and have them again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "lowercase")]
pub enum StreamEvent {
    Message(MessageEventPayload),
    Turn(TurnEventPayload),
    Thread(ThreadEventPayload),
    Context(Map<String, Value>),
    Compaction(Map<String, Value>),
    Computer(Map<String, Value>),
    Update(Map<String, Value>),
    Page(PageEventPayload),
}

impl StreamEvent {
    /// The event's `type`.
    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Message(_) => "message",
            Self::Turn(_) => "turn",
            Self::Thread(_) => "thread",
            Self::Context(_) => "context",
            Self::Compaction(_) => "compaction",
            Self::Computer(_) => "computer",
            Self::Update(_) => "update",
            Self::Page(_) => "page",
        }
    }

    /// The conversation the event is about, when it is about one.
    pub fn thread_id(&self) -> Option<&str> {
        match self {
            Self::Message(message) => Some(&message.thread_id),
            Self::Turn(turn) => Some(&turn.thread_id),
            Self::Thread(thread) => Some(&thread.thread_id),
            Self::Context(payload) | Self::Compaction(payload) => {
                payload.get("threadId").and_then(Value::as_str)
            }
            Self::Computer(_) | Self::Update(_) | Self::Page(_) => None,
        }
    }

    /// Name the group whose conversation the event is about.
    pub fn set_group_id(&mut self, group_id: &str) {
        let id = Some(group_id.to_string());
        match self {
            Self::Message(message) => message.group_id = id,
            Self::Turn(turn) => turn.group_id = id,
            Self::Thread(thread) => thread.group_id = id,
            Self::Context(payload) | Self::Compaction(payload) => {
                payload.insert("groupId".to_string(), Value::from(group_id));
            }
            Self::Computer(_) | Self::Update(_) | Self::Page(_) => {}
        }
    }
}

/// A stream event with its position: `{ type, payload, seq }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SequencedEvent {
    #[serde(flatten)]
    pub event: StreamEvent,
    pub seq: i64,
}

/// Who a connection is, or nulls when the sign-in did not say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WelcomeYou {
    pub id: Option<String>,
    pub name: Option<String>,
}

/// A conversation with work queued or running, in the `welcome` snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotTurn {
    pub thread_id: String,
    /// `queued` or `running`, never `idle`.
    pub state: TurnState,
    /// The step of a `running` turn, once a tool call started one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<TurnStep>,
    /// The group whose conversation this is. Sent for a group's conversation alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

/// A question card that waits for an answer, in the `welcome` snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotQuestionCard {
    pub id: String,
    pub thread_id: String,
    /// The group whose conversation this is. Sent for a group's conversation alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WelcomeSnapshot {
    pub turns: Vec<SnapshotTurn>,
    pub computer: Option<Map<String, Value>>,
    /// Every waiting question card in the conversations a client sees, oldest first.
    #[serde(rename = "questionCards", default)]
    pub question_cards: Vec<SnapshotQuestionCard>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WelcomePayload {
    pub protocol: i64,
    /// Names this process's stream. A different one on reconnect means the replay is gone.
    pub stream_id: String,
    /// The `seq` of the last event before this socket went live.
    pub seq: i64,
    /// True when every event after the client's cursor follows this frame.
    pub resumed: bool,
    /// Who this connection is, or nulls when the sign-in did not say.
    pub you: WelcomeYou,
    /// `single`: the agent has one conversation, which `POST /threads` returns and
    /// `GET /threads` lists alone, so a client shows no way to start or switch one.
    pub thread_mode: ThreadMode,
    /// The runtime has group chats. Left out by a runtime without them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub groups: bool,
    /// The runtime can be on a group's voice call, and takes `on_call`. Left out by a runtime
    /// without them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub calls: bool,
    pub snapshot: WelcomeSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendAckPayload {
    pub message_id: String,
    /// A stream position at or after the stored message's `message` event.
    pub seq: i64,
    /// True when the message waits behind a turn in another conversation.
    pub queued: bool,
    /// True when this id was already stored and nothing new happened.
    pub duplicate: bool,
    /// The conversation of the group, on a message to a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// The group whose conversation this is. Sent for a group's conversation alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
}

/// An `ack` payload: a send's, or `{}` for any other request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AckPayload {
    Send(SendAckPayload),
    Empty {},
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NackCode {
    ProtocolUnsupported,
    Invalid,
    UnknownThread,
    IdConflict,
    RateLimited,
    Unavailable,
    Failed,
    /// An extension refused the message. `message` is its reason.
    Refused,
}

impl NackCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ProtocolUnsupported => "protocol_unsupported",
            Self::Invalid => "invalid",
            Self::UnknownThread => "unknown_thread",
            Self::IdConflict => "id_conflict",
            Self::RateLimited => "rate_limited",
            Self::Unavailable => "unavailable",
            Self::Failed => "failed",
            Self::Refused => "refused",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NackPayload {
    pub code: NackCode,
    pub message: String,
    /// Present on `rate_limited`: when the same request may be tried again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<i64>,
}

/// A frame for one socket rather than the stream. It carries no `seq`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DirectFrame {
    Welcome {
        payload: WelcomePayload,
    },
    Ack {
        re: String,
        payload: AckPayload,
    },
    Nack {
        re: Option<String>,
        payload: NackPayload,
    },
    Pong {
        re: String,
    },
    VoiceHello {
        payload: Value,
    },
    VoiceState {
        payload: Value,
    },
    VoiceError {
        payload: Value,
    },
    VoiceClear,
    VoiceTranscript {
        payload: Value,
    },
    /// Whether the agent shares its screen on a group's call. Only the call server's socket
    /// gets it.
    VoiceScreen {
        payload: Value,
    },
    /// A finished utterance of a group's call. Only the call server's socket gets it.
    VoiceSaid {
        payload: Value,
    },
    /// Whether a tool call of the agent runs. Only the call server's socket gets it.
    VoiceWorking {
        payload: Value,
    },
    DictationHello {
        payload: Value,
    },
    DictationDelta {
        payload: Value,
    },
    DictationResult {
        payload: Value,
    },
    DictationError {
        payload: Value,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SESSION: &str = include_str!("fixtures/v2-session.json");

    fn log() -> Vec<Value> {
        let session: Value = serde_json::from_str(SESSION).unwrap();
        session["log"].as_array().unwrap().clone()
    }

    #[test]
    fn reads_every_recorded_frame_into_its_type() {
        for entry in log() {
            let Some(frame) = entry.get("frame") else {
                continue;
            };
            match (
                entry["direction"].as_str().unwrap(),
                frame["type"].as_str().unwrap(),
            ) {
                ("sent", "chat") => {}
                ("sent", "hello") => {
                    let hello: HelloFrame = serde_json::from_value(frame.clone()).unwrap();
                    assert_eq!(serde_json::to_value(&hello).unwrap(), *frame);
                }
                ("sent", _) => {
                    let parsed: ClientFrame = serde_json::from_value(frame.clone()).unwrap();
                    assert_eq!(parsed.type_name(), frame["type"]);
                }
                ("received", _) if frame.get("seq").is_some() => {
                    let event: SequencedEvent = serde_json::from_value(frame.clone()).unwrap();
                    let written = serde_json::to_value(&event).unwrap();
                    if event.event.type_name() == "message" {
                        // Recorded before `agentMessageKind`, which every message now has.
                        let mut expected = frame.clone();
                        expected["payload"]
                            .as_object_mut()
                            .unwrap()
                            .insert("agentMessageKind".into(), Value::Null);
                        assert_eq!(written, expected);
                    } else {
                        assert_eq!(written, *frame);
                    }
                    let keys: Vec<&String> = written.as_object().unwrap().keys().collect();
                    assert_eq!(keys, ["type", "payload", "seq"]);
                }
                ("received", _) => {
                    let direct: DirectFrame = serde_json::from_value(frame.clone()).unwrap();
                    let mut expected = frame.clone();
                    if frame["type"] == "welcome" {
                        // Recorded before `questionCards`, which every snapshot now has.
                        expected["payload"]["snapshot"]
                            .as_object_mut()
                            .unwrap()
                            .insert("questionCards".into(), json!([]));
                    }
                    assert_eq!(
                        serde_json::to_string(&direct).unwrap(),
                        serde_json::to_string(&expected).unwrap()
                    );
                }
                (direction, kind) => panic!("unexpected {direction} {kind}"),
            }
        }
    }

    #[test]
    fn closes_a_client_from_before_protocol_2_with_the_update_code() {
        let closed = log()
            .into_iter()
            .find(|e| e["client"] == "old-client" && e["direction"] == "closed")
            .unwrap();
        assert_eq!(closed["code"], i64::from(CLOSE_CODES.protocol_unsupported));
    }

    #[test]
    fn writes_the_small_frames_as_clients_read_them() {
        let empty_ack = DirectFrame::Ack {
            re: "c-1".into(),
            payload: AckPayload::Empty {},
        };
        assert_eq!(
            serde_json::to_string(&empty_ack).unwrap(),
            r#"{"type":"ack","re":"c-1","payload":{}}"#
        );
        assert_eq!(
            serde_json::to_string(&DirectFrame::VoiceClear).unwrap(),
            r#"{"type":"voice_clear"}"#
        );
        let screen = DirectFrame::VoiceScreen {
            payload: json!({ "sharing": true }),
        };
        assert_eq!(
            serde_json::to_string(&screen).unwrap(),
            r#"{"type":"voice_screen","payload":{"sharing":true}}"#
        );
        let nack = DirectFrame::Nack {
            re: None,
            payload: NackPayload {
                code: NackCode::RateLimited,
                message: "Too many requests.".into(),
                retry_after_ms: Some(5),
            },
        };
        assert_eq!(
            serde_json::to_string(&nack).unwrap(),
            r#"{"type":"nack","re":null,"payload":{"code":"rate_limited","message":"Too many requests.","retryAfterMs":5}}"#
        );
    }

    #[test]
    fn names_the_error_a_failed_turn_shows() {
        let budget = InvokeError {
            kind: InvokeErrorType::BudgetExceeded,
            detail: None,
        };
        let generic = InvokeError {
            kind: InvokeErrorType::Generic,
            detail: Some("x".into()),
        };
        assert_eq!(turn_error(&budget), SPENDING_LIMIT_REACHED);
        assert_eq!(turn_error(&generic), TURN_FAILED);
    }

    #[test]
    fn checks_uuids() {
        assert!(is_uuid_v4("a636fe73-e7b4-4981-ae24-e45381e8ed59"));
        assert!(!is_uuid_v4("a636fe73-e7b4-1981-ae24-e45381e8ed59"));
        assert!(is_uuid("a636fe73-e7b4-1981-ae24-e45381e8ed59"));
        assert!(!is_uuid("not-a-uuid"));
    }

    #[test]
    fn accepts_every_recorded_request_apart_from_the_ones_sent_to_be_refused() {
        for entry in log() {
            if entry["direction"] != "sent" {
                continue;
            }
            let frame = &entry["frame"];
            if frame["type"] == "chat" {
                continue; // the client from before protocol 2
            }
            let accepted = if frame["type"] == "hello" {
                parse_hello_frame(frame).is_ok()
            } else {
                parse_client_frame(frame).is_ok()
            };
            assert_eq!(accepted, frame["id"] != "send-bad", "{frame}");
        }
    }

    #[test]
    fn reads_a_recorded_request_into_its_type() {
        for entry in log() {
            let frame = &entry["frame"];
            if entry["direction"] != "sent" || frame["type"] == "chat" || frame["id"] == "send-bad"
            {
                continue;
            }
            if frame["type"] == "hello" {
                assert_eq!(
                    parse_hello_frame(frame).unwrap(),
                    serde_json::from_value::<HelloFrame>(frame.clone()).unwrap()
                );
            } else {
                assert_eq!(
                    parse_client_frame(frame).unwrap(),
                    serde_json::from_value::<ClientFrame>(frame.clone()).unwrap()
                );
            }
        }
    }

    fn send(message: Value) -> Value {
        json!({ "type": "send", "id": "s-1", "payload": { "message": message } })
    }

    const MESSAGE_ID: &str = "a636fe73-e7b4-4981-ae24-e45381e8ed59";
    const THREAD_ID: &str = "d046783b-f46e-43b5-b4bb-247e6b1915bf";

    #[test]
    fn words_a_refused_request_as_zod_does() {
        let cases = [
            (
                json!("hi"),
                "Invalid input: expected object, received string",
            ),
            (json!([]), "Invalid input: expected object, received array"),
            (
                json!({ "type": "chat" }),
                "Invalid discriminator value. Expected 'send' | 'cancel' | 'ping' | 'voice_start' | 'voice_stop' | 'on_call' | 'dictation_start' | 'dictation_stop'",
            ),
            (
                json!({ "type": "ping" }),
                "Invalid input: expected string, received undefined",
            ),
            (
                json!({ "type": "ping", "id": "" }),
                "Too small: expected string to have >=1 characters",
            ),
            (
                json!({ "type": "ping", "id": "x".repeat(65) }),
                "Too big: expected string to have <=64 characters",
            ),
            (
                send(
                    json!({ "id": "not-a-uuid", "threadId": THREAD_ID, "content": "x", "attachmentIds": [] }),
                ),
                "must be a uuid v4",
            ),
            (
                send(json!({ "id": MESSAGE_ID, "threadId": "t", "content": "x" })),
                "must be a uuid",
            ),
            (
                send(json!({ "id": MESSAGE_ID, "threadId": THREAD_ID, "content": "   " })),
                "a message needs text or an attachment",
            ),
            (
                send(json!({ "id": MESSAGE_ID, "threadId": THREAD_ID, "content": 3 })),
                "Invalid input: expected string, received number",
            ),
            (
                json!({ "type": "cancel", "id": "c", "payload": { "threadId": 1 } }),
                "Invalid input: expected string, received number",
            ),
            (
                json!({ "type": "voice_start", "id": "v", "payload": [] }),
                "Invalid input: expected record, received array",
            ),
            (
                json!({ "type": "on_call", "id": "o", "payload": { "groupId": "g", "callId": null } }),
                "must be a uuid v4",
            ),
            (
                json!({ "type": "on_call", "id": "o", "payload": { "groupId": MESSAGE_ID } }),
                "Invalid input: expected string, received undefined",
            ),
            (
                json!({ "type": "on_call", "id": "o", "payload": { "groupId": MESSAGE_ID, "callId": "c" } }),
                "must be a uuid",
            ),
            (
                json!({ "type": "dictation_stop", "id": "d", "payload": { "commit": "yes" } }),
                "Invalid input: expected boolean, received string",
            ),
        ];
        for (frame, message) in cases {
            assert_eq!(parse_client_frame(&frame).unwrap_err(), message, "{frame}");
        }
    }

    #[test]
    fn fills_the_defaults_and_drops_unknown_keys() {
        let parsed = parse_client_frame(&json!({
            "type": "send",
            "id": "s",
            "extra": true,
            "payload": { "message": { "id": MESSAGE_ID, "threadId": THREAD_ID, "content": "hi" } },
        }))
        .unwrap();
        let ClientFrame::Send(frame) = parsed else {
            panic!("a send");
        };
        assert!(frame.payload.message.attachment_ids.is_empty());
        let stop = parse_client_frame(&json!({ "type": "dictation_stop", "id": "d" })).unwrap();
        assert_eq!(
            stop,
            ClientFrame::DictationStop(DictationStopFrame {
                id: "d".into(),
                payload: DictationStopPayload { commit: None },
            })
        );
        for call_id in [Some(THREAD_ID.to_string()), None] {
            let frame = json!({
                "type": "on_call",
                "id": "o",
                "payload": { "groupId": MESSAGE_ID, "callId": call_id },
            });
            let payload = OnCallPayload {
                group_id: MESSAGE_ID.into(),
                call_id,
            };
            assert_eq!(
                parse_client_frame(&frame).unwrap(),
                ClientFrame::OnCall(OnCallFrame {
                    id: "o".into(),
                    payload,
                })
            );
        }
        let voice = parse_client_frame(&json!({ "type": "voice_stop", "id": "v" })).unwrap();
        assert_eq!(
            voice,
            ClientFrame::VoiceStop(LooseFrame {
                id: "v".into(),
                payload: Map::new(),
            })
        );
    }

    #[test]
    fn refuses_a_hello_of_another_shape() {
        let hello = |payload: Value| json!({ "type": "hello", "id": "h", "payload": payload });
        assert!(
            parse_hello_frame(&hello(
                json!({ "protocol": 2, "client": { "name": "web" } })
            ))
            .is_ok()
        );
        assert_eq!(
            parse_hello_frame(&hello(
                json!({ "protocol": 2.5, "client": { "name": "web" } })
            ))
            .unwrap_err(),
            "Invalid input: expected int, received number"
        );
        assert_eq!(
            parse_hello_frame(&hello(json!({
                "protocol": 2,
                "client": { "name": "web" },
                "resume": { "streamId": "s", "seq": -1 },
            })))
            .unwrap_err(),
            "Too small: expected number to be >=0"
        );
        assert_eq!(
            parse_hello_frame(&json!({ "type": "chat", "id": "h", "payload": {} })).unwrap_err(),
            "Invalid input: expected \"hello\""
        );
    }

    const GROUP_ID: &str = "9b2f6c1e-4a77-4c0e-8f3d-2d1c5b6a7e80";

    fn group_message(change: impl FnOnce(&mut Value)) -> Value {
        let mut message = json!({
            "id": MESSAGE_ID,
            "content": "@Susan hi",
            "group": { "id": GROUP_ID, "seq": 13, "mentions": ["agent-susan"], "everyone": false },
        });
        change(&mut message);
        send(message)
    }

    #[test]
    fn reads_a_message_to_a_group() {
        let ClientFrame::Send(frame) = parse_client_frame(&group_message(|_| {})).unwrap() else {
            panic!("a send");
        };
        let message = frame.payload.message;
        assert_eq!(message.thread_id, None);
        assert_eq!(
            message.group,
            Some(SendGroup {
                id: GROUP_ID.into(),
                seq: 13,
                mentions: vec!["agent-susan".into()],
                everyone: false,
            })
        );
    }

    #[test]
    fn refuses_a_message_to_a_group_of_another_shape() {
        let cases: [(Value, &str); 9] = [
            (
                group_message(|m| m["threadId"] = json!(THREAD_ID)),
                "a message to a group has no threadId",
            ),
            (
                group_message(|m| m["attachmentIds"] = json!([THREAD_ID])),
                "a message to a group has no attachments",
            ),
            (
                group_message(|m| m["content"] = json!(" ")),
                "a message needs text or an attachment",
            ),
            (
                group_message(|m| m["content"] = json!("x".repeat(40_001))),
                "Too big: expected string to have <=40000 characters",
            ),
            (
                group_message(|m| m["group"]["id"] = json!("g")),
                "must be a uuid v4",
            ),
            (
                group_message(|m| m["group"]["seq"] = json!(0)),
                "Too small: expected number to be >=1",
            ),
            (
                group_message(|m| m["group"]["mentions"] = json!(["", "b"])),
                "Too small: expected string to have >=1 characters",
            ),
            (
                group_message(|m| {
                    m["group"].as_object_mut().unwrap().remove("everyone");
                }),
                "Invalid input: expected boolean, received undefined",
            ),
            (
                group_message(|m| m["group"] = Value::Null),
                "Invalid input: expected object, received null",
            ),
        ];
        for (frame, message) in cases {
            assert_eq!(parse_client_frame(&frame).unwrap_err(), message, "{frame}");
        }
    }

    #[test]
    fn reads_whether_a_hello_asks_for_groups() {
        let hello = |payload: Value| {
            let mut full = json!({ "protocol": 2, "client": { "name": "web" } });
            for (key, value) in payload.as_object().unwrap() {
                full[key] = value.clone();
            }
            parse_hello_frame(&json!({ "type": "hello", "id": "h", "payload": full }))
                .map(|frame| frame.payload.groups)
        };
        assert_eq!(hello(json!({})), Ok(None));
        assert_eq!(hello(json!({ "groups": true })), Ok(Some(true)));
        assert_eq!(
            hello(json!({ "groups": "yes" })),
            Err("Invalid input: expected boolean, received string".into())
        );
    }

    #[test]
    fn writes_the_group_fields_of_a_group_message_alone() {
        let payload = |group: Option<GroupRow>| {
            serde_json::to_value(MessageEventPayload {
                group_id: None,
                id: MESSAGE_ID.into(),
                thread_id: THREAD_ID.into(),
                role: MessageRole::User,
                content: "hi".into(),
                triggered_by: "USER_INPUT".into(),
                tool_calls: None,
                blocks: None,
                is_compacted: false,
                step: false,
                created_at: "2026-12-28T10:15:00.000Z".into(),
                attachments: None,
                sender_id: None,
                sender_name: None,
                agent_message_kind: None,
                group,
            })
            .unwrap()
        };
        let row = |seq: Option<i64>, relayed: bool| {
            let group = GroupRow {
                group_message_id: MESSAGE_ID.into(),
                group_seq: seq,
                relayed,
            };
            let mut written = payload(Some(group.clone()));
            let read: MessageEventPayload = serde_json::from_value(written.clone()).unwrap();
            assert_eq!(read.group, Some(group));
            let fields = written.as_object_mut().unwrap();
            fields
                .retain(|key, _| ["groupMessageId", "groupSeq", "relayed"].contains(&key.as_str()));
            written
        };
        assert_eq!(
            row(Some(13), true),
            json!({ "groupMessageId": MESSAGE_ID, "groupSeq": 13, "relayed": true })
        );
        assert_eq!(
            row(None, false),
            json!({ "groupMessageId": MESSAGE_ID, "groupSeq": null })
        );
        let plain = payload(None);
        assert!(plain.get("groupMessageId").is_none() && plain.get("groupSeq").is_none());
        let read: MessageEventPayload = serde_json::from_value(plain).unwrap();
        assert_eq!(read.group, None);
    }
}
