//! Slack Message Formatter
//!
//! Uses Slack's native markdown block, which accepts standard markdown directly.
//!
//! Reference: https://docs.slack.dev/reference/block-kit/blocks/markdown-block/
//!
//! Supported: Bold, italic, strikethrough, headers, lists, blockquotes,
//!            inline code, code blocks, links, images (as links)
//! Not supported: Tables, syntax highlighting, horizontal rules

use std::collections::HashMap;
use std::sync::LazyLock;

use indexmap::IndexSet;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::lib::inline_images::{attachment_ref_id, find_image_refs, replace_image_refs};
use crate::support::js::{len16, slice16, trim as js_trim};
use crate::utils::text_chunker::split_content;

/// A `mrkdwn` text object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "mrkdwn")]
pub struct MrkdwnText {
    pub text: String,
}

/// A `plain_text` text object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "plain_text")]
pub struct PlainText {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emoji: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "button")]
pub struct ButtonElement {
    pub action_id: String,
    pub text: PlainText,
    pub value: String,
}

/// Slack Block Kit blocks the runtime sends.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SlackBlock {
    Markdown {
        text: String,
    },
    Section {
        text: MrkdwnText,
    },
    Context {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block_id: Option<String>,
        elements: Vec<MrkdwnText>,
    },
    Actions {
        block_id: String,
        elements: Vec<ButtonElement>,
    },
    /// An image the bot uploaded, named by its Slack file id.
    Image {
        slack_file: SlackFile,
        alt_text: String,
    },
    /// A collapsed list of tasks that a reader expands.
    Plan {
        title: String,
        tasks: Vec<PlanTask>,
    },
}

/// One task of a plan block: a tool call with its input as `details`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanTask {
    pub task_id: String,
    pub title: String,
    pub status: PlanTaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlanTaskStatus {
    Complete,
    Error,
}

/// A Slack file an image block names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlackFile {
    pub id: String,
}

impl SlackBlock {
    fn context(text: impl Into<String>) -> Self {
        SlackBlock::Context {
            block_id: None,
            elements: vec![MrkdwnText { text: text.into() }],
        }
    }

    fn markdown(text: impl Into<String>) -> Self {
        SlackBlock::Markdown { text: text.into() }
    }
}

/// Individual block text limit
const BLOCK_TEXT_LIMIT: usize = 3000;
const ALT_TEXT_LIMIT: usize = 2000;

/// The most tasks Slack accepts in one plan block.
const PLAN_TASK_LIMIT: usize = 50;
/// The text a message's markdown blocks and its plan share. Slack refused a
/// message whose markdown and plan text together passed about 12,800 characters
/// (measured on #317), so this keeps a margin under that.
const MESSAGE_TEXT_LIMIT: usize = 12_000;
const PLAN_FIELD_LIMIT: usize = 2_000;
/// A plan whose inputs and outputs would get less than this each shows as the
/// names line instead.
const PLAN_FIELD_MIN: usize = 100;
const PLAN_TITLE_LIMIT: usize = 150;

// ============================================================================
// Feedback buttons (👍 / 👎 on agent responses)
// ============================================================================

pub const FEEDBACK_BLOCK_ID: &str = "lens_feedback";
pub const FEEDBACK_ACK_BLOCK_ID: &str = "lens_feedback_ack";
pub const FEEDBACK_ACTION_UP: &str = "feedback_thumbs_up";
pub const FEEDBACK_ACTION_DOWN: &str = "feedback_thumbs_down";

pub const FEEDBACK_RATING_UP: &str = "up";
pub const FEEDBACK_RATING_DOWN: &str = "down";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FeedbackRating {
    Up,
    Down,
}

impl FeedbackRating {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Up => FEEDBACK_RATING_UP,
            Self::Down => FEEDBACK_RATING_DOWN,
        }
    }
}

/// Inline acknowledgement block rendered in place of the feedback buttons after
/// a click. Generic wording on purpose: in channel/team mode the update is
/// visible to everyone, not just the clicker, so it does not claim "you rated this".
pub fn build_feedback_ack_block() -> SlackBlock {
    SlackBlock::Context {
        block_id: Some(FEEDBACK_ACK_BLOCK_ID.to_string()),
        elements: vec![MrkdwnText {
            text: "_\u{2713} Thanks for the feedback!_".to_string(),
        }],
    }
}

/// Build the actions block containing 👍 / 👎 feedback buttons for an agent message.
/// The button `value` carries the internal message ID so the action handler can
/// correlate the click back to a ConversationMessage.
pub fn build_feedback_actions_block(message_id: &str) -> SlackBlock {
    SlackBlock::Actions {
        block_id: FEEDBACK_BLOCK_ID.to_string(),
        elements: vec![
            ButtonElement {
                action_id: FEEDBACK_ACTION_UP.to_string(),
                text: PlainText {
                    text: "\u{1f44d} Helpful".to_string(),
                    emoji: Some(true),
                },
                value: message_id.to_string(),
            },
            ButtonElement {
                action_id: FEEDBACK_ACTION_DOWN.to_string(),
                text: PlainText {
                    text: "\u{1f44e} Not helpful".to_string(),
                    emoji: Some(true),
                },
                value: message_id.to_string(),
            },
        ],
    }
}

/// A markdown table: a row, the divider row, and one or more rows.
static TABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(\|[^\n\r\u{2028}\u{2029}]+\|[\r\n]+\|[-:\s|]+\|[\r\n]+(?:\|[^\n\r\u{2028}\u{2029}]+\|[\r\n]*)+)",
    )
    .expect("valid regex")
});

static DIVIDER_CELL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[-:]+$").expect("valid regex"));

/// Convert markdown tables to a simple text format since markdown blocks don't support tables.
fn convert_tables_to_text(content: &str) -> String {
    TABLE
        .replace_all(content, |caps: &regex::Captures<'_>| {
            let matched = &caps[0];
            let lines: Vec<&str> = js_trim(matched).split('\n').collect();
            if lines.len() < 3 {
                return matched.to_string();
            }

            // Parse header and rows
            let parse_row = |row: &str| -> Vec<String> {
                row.split('|')
                    .map(|cell| js_trim(cell).to_string())
                    .filter(|cell| !cell.is_empty() && !DIVIDER_CELL.is_match(cell))
                    .collect()
            };

            let headers = parse_row(lines[0]);
            let rows: Vec<Vec<String>> = lines[2..]
                .iter()
                .filter(|line| !js_trim(line).is_empty())
                .map(|line| parse_row(line))
                .collect();

            // Convert to bullet list format
            rows.iter()
                .map(|row| {
                    let items: Vec<String> = row
                        .iter()
                        .enumerate()
                        .map(|(i, cell)| {
                            let header = headers
                                .get(i)
                                .filter(|header| !header.is_empty())
                                .cloned()
                                .unwrap_or_else(|| format!("Col{}", i + 1));
                            format!("**{header}:** {cell}")
                        })
                        .collect();
                    format!("\u{2022} {}", items.join(" | "))
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .into_owned()
}

/// Options for extending the formatted message.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormatSlackMessageOptions {
    /// When set, append a 👍/👎 feedback actions block keyed by this message id.
    /// The caller is responsible for gating (length / cadence / terminal-only).
    pub feedback_message_id: Option<String>,
    /// Attachment id → Slack file id of the images the text places, each shown as
    /// an image block at its place. Any other `attachment:` image reads as its
    /// description.
    pub images: HashMap<String, String>,
    /// Show the tool calls as a plan block a reader expands to each call's input
    /// and output, in place of one line that names the tools.
    pub expand_tool_calls: bool,
}

enum TextOrImage {
    Text(String),
    Image(SlackBlock),
}

/// The content as text pieces and the image blocks between them.
fn split_at_images(content: &str, images: Option<&HashMap<String, String>>) -> Vec<TextOrImage> {
    let mut parts = Vec::new();
    let mut at = 0;
    for image in find_image_refs(content) {
        let Some(file_id) = attachment_ref_id(&image.target).and_then(|id| images?.get(id)) else {
            continue;
        };
        parts.push(TextOrImage::Text(describe_images(
            &content[at..image.start],
        )));
        let alt = js_trim(&image.alt);
        let alt = if alt.is_empty() { "image" } else { alt };
        parts.push(TextOrImage::Image(SlackBlock::Image {
            slack_file: SlackFile {
                id: file_id.clone(),
            },
            alt_text: alt.chars().take(ALT_TEXT_LIMIT).collect(),
        }));
        at = image.end;
    }
    parts.push(TextOrImage::Text(describe_images(&content[at..])));
    parts
}

/// Each `attachment:` image as its description, which Slack's markdown can show.
pub fn describe_images(content: &str) -> String {
    replace_image_refs(content, &find_image_refs(content), |image| {
        attachment_ref_id(&image.target).map(|_| image.alt.clone())
    })
}

/// A message ready for `chat.postMessage`: the fallback text and the blocks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormattedSlackMessage {
    pub text: String,
    pub blocks: Vec<SlackBlock>,
}

/// The distinct `tool` names of stored tool calls, in first-seen order, as
/// `[...new Set(toolCalls.map((tc) => tc.tool))].join(', ')` writes them.
pub(crate) fn unique_tool_names(tool_calls: &[Value]) -> String {
    let names: IndexSet<String> = tool_calls
        .iter()
        .map(|tc| match tc.get("tool") {
            Some(Value::String(name)) => name.clone(),
            None | Some(Value::Null) => String::new(),
            Some(other) => other.to_string(),
        })
        .collect();
    names.into_iter().collect::<Vec<_>>().join(", ")
}

/// `text` in at most `max` UTF-16 code units, the `…` that marks a cut included.
/// A surrogate pair is never split.
fn cut_to(text: &str, max: usize) -> String {
    if len16(text) <= max {
        return text.to_string();
    }
    if max == 0 {
        return String::new();
    }
    let mut kept = slice16(text, 0, max - 1);
    if len16(&kept) > max - 1 {
        kept.pop();
    }
    kept + "…"
}

/// A non-empty string field of a stored tool call.
fn tool_call_text<'a>(tool_call: &'a Value, key: &str) -> Option<&'a str> {
    tool_call
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// A string field of a stored tool call as preformatted rich text, cut to `limit`.
fn preformatted(tool_call: &Value, key: &str, limit: usize) -> Option<Value> {
    let text = tool_call_text(tool_call, key)?;
    Some(json!({
        "type": "rich_text",
        "elements": [{
            "type": "rich_text_preformatted",
            "elements": [{ "type": "text", "text": cut_to(text, limit) }],
        }],
    }))
}

/// The longest length each field may keep so that all of them fit in `budget`:
/// a field shorter than its share keeps all of it and leaves the rest to the
/// longer ones. At most `PLAN_FIELD_LIMIT`.
fn field_limit(mut lengths: Vec<usize>, budget: usize) -> usize {
    lengths.sort_unstable();
    let mut left = budget;
    for (i, length) in lengths.iter().enumerate() {
        let share = left / (lengths.len() - i);
        if *length > share {
            return share.min(PLAN_FIELD_LIMIT);
        }
        left -= length;
    }
    PLAN_FIELD_LIMIT
}

/// A message's tool calls as one plan block. Slack shows it collapsed, and a reader
/// expands it to see each call's input and output. Its text stays within `budget`
/// UTF-16 code units; `None` when the inputs and outputs would get too little of it.
fn tool_calls_plan(tool_calls: &[Value], budget: usize) -> Option<SlackBlock> {
    let shown = &tool_calls[..tool_calls.len().min(PLAN_TASK_LIMIT)];
    let omitted = if tool_calls.len() > shown.len() {
        format!(" (first {} of {} calls)", shown.len(), tool_calls.len())
    } else {
        String::new()
    };
    let names = format!("\u{1f527} {}", unique_tool_names(tool_calls));
    let title = cut_to(&names, PLAN_TITLE_LIMIT - len16(&omitted)) + &omitted;
    let task_title = |tool_call: &Value| {
        tool_call
            .get("tool")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let fixed = len16(&title) + shown.iter().map(|c| len16(&task_title(c))).sum::<usize>();
    let fields: Vec<usize> = shown
        .iter()
        .flat_map(|c| ["input", "output"].map(|key| tool_call_text(c, key)))
        .flatten()
        .map(len16)
        .collect();
    let limit = field_limit(fields.clone(), budget.checked_sub(fixed)?);
    if limit < PLAN_FIELD_MIN && fields.iter().any(|length| *length > limit) {
        return None;
    }
    Some(SlackBlock::Plan {
        title,
        tasks: shown
            .iter()
            .enumerate()
            .map(|(i, tool_call)| PlanTask {
                task_id: format!("tool_{i}"),
                title: task_title(tool_call),
                status: if tool_call.get("success").and_then(Value::as_bool) == Some(true) {
                    PlanTaskStatus::Complete
                } else {
                    PlanTaskStatus::Error
                },
                details: preformatted(tool_call, "input", limit),
                output: preformatted(tool_call, "output", limit),
            })
            .collect(),
    })
}

/// The UTF-16 length of the text a message's blocks show, which Slack limits for
/// the whole message.
fn shown_text_length(blocks: &[SlackBlock]) -> usize {
    blocks
        .iter()
        .map(|block| match block {
            SlackBlock::Markdown { text } => len16(text),
            SlackBlock::Section { text } => len16(&text.text),
            SlackBlock::Context { elements, .. } => elements.iter().map(|e| len16(&e.text)).sum(),
            _ => 0,
        })
        .sum()
}

/// Format a message for Slack using native markdown blocks.
pub fn format_slack_message(
    content: &str,
    triggered_by: Option<&str>,
    tool_calls: Option<&[Value]>,
    options: Option<&FormatSlackMessageOptions>,
) -> FormattedSlackMessage {
    let mut blocks: Vec<SlackBlock> = Vec::new();

    // Add context block for triggered by info. A webhook message is its body alone.
    if let Some(triggered_by) =
        triggered_by.filter(|t| !t.is_empty() && *t != "USER_INPUT" && *t != "WEBHOOK")
    {
        let context_text = match triggered_by {
            "HEARTBEAT" => "\u{1f493} Heartbeat Alert".to_string(),
            "CRON_TASK" => "\u{23f0} Scheduled Task Result".to_string(),
            other => format!("\u{1f4ec} {other}"),
        };
        blocks.push(SlackBlock::context(context_text));
    }

    // Convert tables to text format (markdown blocks don't support tables)
    let processed_content = convert_tables_to_text(content);

    for part in split_at_images(&processed_content, options.map(|o| &o.images)) {
        let text = match part {
            TextOrImage::Image(block) => {
                blocks.push(block);
                continue;
            }
            TextOrImage::Text(text) => text,
        };
        let length = len16(&text);
        if length > 0 && length <= BLOCK_TEXT_LIMIT {
            // Single markdown block
            if !js_trim(&text).is_empty() {
                blocks.push(SlackBlock::markdown(text));
            }
        } else if length > BLOCK_TEXT_LIMIT {
            // Split by paragraphs/sections to stay within limits
            for section in split_content(&text, BLOCK_TEXT_LIMIT) {
                if !js_trim(&section).is_empty() {
                    blocks.push(SlackBlock::markdown(section));
                }
            }
        }
    }

    // The plan gets the text the reply's blocks leave of Slack's limit for the
    // message. With too little left, the tools show as one line that names them.
    if let Some(tool_calls) = tool_calls.filter(|calls| !calls.is_empty()) {
        let plan = options.filter(|o| o.expand_tool_calls).and_then(|_| {
            tool_calls_plan(
                tool_calls,
                MESSAGE_TEXT_LIMIT.saturating_sub(shown_text_length(&blocks)),
            )
        });
        blocks.push(plan.unwrap_or_else(|| {
            SlackBlock::context(format!("\u{1f527} {}", unique_tool_names(tool_calls)))
        }));
    }

    // Ensure we have at least one block
    let only_context = blocks.len() == 1
        && matches!(
            blocks[0],
            SlackBlock::Context { .. } | SlackBlock::Plan { .. }
        );
    if blocks.is_empty() || only_context {
        let described = describe_images(content);
        let text = if described.is_empty() {
            "(empty message)".to_string()
        } else {
            described
        };
        blocks.push(SlackBlock::markdown(text));
    }

    // Append feedback buttons on the final message of a turn (caller decides when to pass this)
    if let Some(message_id) = options
        .and_then(|o| o.feedback_message_id.as_deref())
        .filter(|id| !id.is_empty())
    {
        blocks.push(build_feedback_actions_block(message_id));
    }

    // Slack has a limit of 50 blocks
    if blocks.len() > 50 {
        blocks.truncate(49);
        blocks.push(SlackBlock::context("_Message truncated due to length..._"));
    }

    FormattedSlackMessage {
        // Fallback plain text for notifications
        text: describe_images(content),
        blocks,
    }
}

/// The kind of a notification, which picks its emoji.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotificationType {
    #[default]
    Info,
    Warning,
    Error,
    Success,
}

/// Format a simple notification message.
pub fn format_notification(
    title: &str,
    message: &str,
    kind: NotificationType,
) -> FormattedSlackMessage {
    let emoji = match kind {
        NotificationType::Info => "\u{2139}\u{fe0f}",
        NotificationType::Warning => "\u{26a0}\u{fe0f}",
        NotificationType::Error => "\u{1f6a8}",
        NotificationType::Success => "\u{2705}",
    };

    FormattedSlackMessage {
        text: format!("{emoji} {title}: {message}"),
        blocks: vec![SlackBlock::markdown(format!(
            "{emoji} **{title}**\n\n{message}"
        ))],
    }
}

static LEADING_HASH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#").expect("valid regex"));

/// How the system prompt names a Slack channel, `#` included once, with what the agent sees of a
/// thread there and how it mentions someone: the adapter reads the whole thread, and turns a
/// person's token in a reply into a mention.
pub fn slack_channel_label(channel_name: &str) -> String {
    format!(
        "the team Slack channel **#{}**, where you see the messages of \
         the thread you reply in, where you mention someone by writing their token as it \
         appears, so Slack notifies them, and where you suggest a direct message for sensitive data",
        LEADING_HASH.replace(channel_name, "")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn block_json(block: &SlackBlock) -> Value {
        serde_json::to_value(block).unwrap()
    }

    fn markdown_texts(message: &FormattedSlackMessage) -> Vec<String> {
        message
            .blocks
            .iter()
            .filter_map(|b| match b {
                SlackBlock::Markdown { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn first_markdown(message: &FormattedSlackMessage) -> String {
        markdown_texts(message).into_iter().next().unwrap()
    }

    fn format(content: &str) -> FormattedSlackMessage {
        format_slack_message(content, None, None, None)
    }

    // formatSlackMessage: basic content

    #[test]
    fn wraps_short_content_in_a_single_markdown_block() {
        let result = format("Hello world");
        assert_eq!(result.text, "Hello world");
        assert_eq!(result.blocks.len(), 1);
        assert_eq!(
            block_json(&result.blocks[0]),
            json!({ "type": "markdown", "text": "Hello world" })
        );
    }

    #[test]
    fn returns_a_fallback_block_for_empty_content() {
        let result = format("");
        assert_eq!(result.blocks.len(), 1);
        assert_eq!(
            block_json(&result.blocks[0]),
            json!({ "type": "markdown", "text": "(empty message)" })
        );
    }

    #[test]
    fn preserves_whitespace_only_content_in_a_single_markdown_block() {
        let result = format("   ");
        assert_eq!(result.text, "   ");
        assert_eq!(result.blocks.len(), 1);
        assert_eq!(
            block_json(&result.blocks[0]),
            json!({ "type": "markdown", "text": "   " })
        );
    }

    // triggeredBy context blocks

    #[test]
    fn adds_a_heartbeat_context_block() {
        let result = format_slack_message("alert", Some("HEARTBEAT"), None, None);
        assert_eq!(
            block_json(&result.blocks[0]),
            json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": "💓 Heartbeat Alert" }] })
        );
    }

    #[test]
    fn adds_a_cron_task_context_block() {
        let result = format_slack_message("report", Some("CRON_TASK"), None, None);
        assert_eq!(
            block_json(&result.blocks[0]),
            json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": "⏰ Scheduled Task Result" }] })
        );
    }

    #[test]
    fn adds_a_custom_trigger_context_block() {
        let result = format_slack_message("msg", Some("GOAL"), None, None);
        assert_eq!(
            block_json(&result.blocks[0]),
            json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": "📬 GOAL" }] })
        );
    }

    #[test]
    fn adds_no_context_block_for_a_webhook() {
        let result = format_slack_message("msg", Some("WEBHOOK"), None, None);
        assert_eq!(result.blocks.len(), 1);
        assert!(matches!(result.blocks[0], SlackBlock::Markdown { .. }));
    }

    #[test]
    fn adds_no_context_block_for_user_input() {
        let result = format_slack_message("msg", Some("USER_INPUT"), None, None);
        assert!(
            !result
                .blocks
                .iter()
                .any(|b| matches!(b, SlackBlock::Context { .. }))
        );
        assert_eq!(result.blocks.len(), 1);
        assert!(matches!(result.blocks[0], SlackBlock::Markdown { .. }));
    }

    #[test]
    fn adds_no_context_block_without_a_trigger() {
        let result = format("msg");
        assert_eq!(result.blocks.len(), 1);
        assert!(matches!(result.blocks[0], SlackBlock::Markdown { .. }));
    }

    // toolCalls context

    #[test]
    fn appends_a_tool_context_block_with_unique_tool_names() {
        let calls = [
            json!({ "tool": "kubectl" }),
            json!({ "tool": "github" }),
            json!({ "tool": "kubectl" }),
        ];
        let result = format_slack_message("done", None, Some(&calls), None);
        assert_eq!(
            block_json(result.blocks.last().unwrap()),
            json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": "🔧 kubectl, github" }] })
        );
    }

    fn with_plan(content: &str, calls: &[Value]) -> Vec<SlackBlock> {
        let options = FormatSlackMessageOptions {
            expand_tool_calls: true,
            ..Default::default()
        };
        format_slack_message(content, None, Some(calls), Some(&options)).blocks
    }

    fn plan_of(calls: &[Value]) -> Value {
        block_json(&with_plan("done", calls)[1])
    }

    fn long_call() -> Value {
        json!({ "tool": "shell_exec", "input": "i".repeat(5_000), "output": "o".repeat(5_000), "success": true })
    }

    fn output_text(plan: &Value, task: usize) -> String {
        plan["tasks"][task]["output"]["elements"][0]["elements"][0]["text"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// The text of a plan block: its title, each task's title and each input and output.
    fn plan_text_length(plan: &Value) -> usize {
        let field = |task: &Value, key: &str| {
            task[key]["elements"][0]["elements"][0]["text"]
                .as_str()
                .map_or(0, len16)
        };
        len16(plan["title"].as_str().unwrap())
            + plan["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|task| {
                    len16(task["title"].as_str().unwrap())
                        + field(task, "details")
                        + field(task, "output")
                })
                .sum::<usize>()
    }

    #[test]
    fn cuts_each_input_and_output_to_its_limit_with_the_ellipsis_inside_it() {
        let one = plan_of(&[long_call()]);
        assert_eq!(output_text(&one, 0), format!("{}…", "o".repeat(1_999)));
        assert_eq!(len16(&output_text(&one, 0)), PLAN_FIELD_LIMIT);
    }

    #[test]
    fn gives_the_plan_what_the_replys_text_leaves_of_the_messages_limit() {
        // "done" (4) + title "🔧 shell_exec" (13) + 10 task titles (100) leave 11,883
        // for 20 fields: 594 each.
        let many = plan_of(&vec![long_call(); 10]);
        assert_eq!(output_text(&many, 9), format!("{}…", "o".repeat(593)));
        assert!(4 + plan_text_length(&many) <= MESSAGE_TEXT_LIMIT);

        let reply = "word ".repeat(1_800);
        let blocks = with_plan(&reply, &[long_call()]);
        let plan = block_json(blocks.last().unwrap());
        assert_eq!(plan["type"], "plan");
        assert!(len16(&output_text(&plan, 0)) > 1_000);
        assert!(shown_text_length(&blocks) + plan_text_length(&plan) <= MESSAGE_TEXT_LIMIT);
    }

    #[test]
    fn leaves_short_fields_whole_and_gives_the_rest_to_the_long_ones() {
        let calls = vec![
            json!({ "tool": "read", "input": "a.txt", "output": "short", "success": true }),
            long_call(),
        ];
        let plan = plan_of(&calls);
        assert_eq!(output_text(&plan, 0), "short");
        assert_eq!(len16(&output_text(&plan, 1)), PLAN_FIELD_LIMIT);
    }

    #[test]
    fn names_the_tools_in_one_line_when_the_reply_leaves_too_little_for_a_plan() {
        let reply = "word ".repeat(2_380);
        let blocks = with_plan(&reply, &[long_call()]);
        assert_eq!(
            block_json(blocks.last().unwrap()),
            json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": "🔧 shell_exec" }] })
        );
    }

    #[test]
    fn cut_to_counts_the_ellipsis_and_never_splits_a_surrogate_pair() {
        assert_eq!(cut_to("abcdef", 4), "abc…");
        assert_eq!(cut_to("abc", 3), "abc");
        assert_eq!(cut_to("a\u{1f600}b", 3), "a…");
        assert_eq!(cut_to("abc", 0), "");
    }

    #[test]
    fn lists_the_first_50_calls_and_names_how_many_it_left_out() {
        let calls: Vec<Value> = (0..60)
            .map(|i| json!({ "tool": format!("tool_{i}"), "success": true }))
            .collect();
        let plan = plan_of(&calls);
        assert_eq!(plan["tasks"].as_array().unwrap().len(), 50);
        let title = plan["title"].as_str().unwrap();
        assert!(title.ends_with("… (first 50 of 60 calls)"));
        assert!(len16(title) <= PLAN_TITLE_LIMIT);
    }

    #[test]
    fn adds_no_tool_block_when_there_are_no_tool_calls() {
        let result = format_slack_message("done", None, Some(&[]), None);
        assert_eq!(result.blocks.len(), 1);
    }

    // Table conversion

    #[test]
    fn converts_a_markdown_table_to_a_bullet_list() {
        let table = [
            "| Name | Status |",
            "| --- | --- |",
            "| svc-a | healthy |",
            "| svc-b | degraded |",
        ]
        .join("\n");
        let text = first_markdown(&format(&table));
        assert!(text.contains("• **Name:** svc-a | **Status:** healthy"));
        assert!(text.contains("• **Name:** svc-b | **Status:** degraded"));
        assert!(!text.contains("| Name | Status |"));
    }

    #[test]
    fn preserves_non_table_content_around_a_table() {
        let text = first_markdown(&format(
            "Before\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\nAfter",
        ));
        assert!(text.contains("Before"));
        assert!(text.contains("After"));
        assert!(text.contains("• **A:** 1 | **B:** 2"));
    }

    #[test]
    fn leaves_content_alone_when_there_is_no_table() {
        let content = "Just some text\nwith newlines";
        assert_eq!(first_markdown(&format(content)), content);
    }

    // Content splitting for long messages

    #[test]
    fn splits_content_over_3000_characters_into_several_blocks() {
        let para = "A".repeat(1000);
        let content = format!("{para}\n\n{para}\n\n{para}\n\n{para}");
        assert!(markdown_texts(&format(&content)).len() > 1);
    }

    #[test]
    fn splits_a_single_very_long_paragraph_at_a_sentence_boundary() {
        let content = "This is a test sentence. ".repeat(200);
        let blocks = markdown_texts(&format(&content));
        assert!(blocks.len() > 1);
        for text in blocks {
            assert!(len16(&text) <= 3000);
        }
    }

    #[test]
    fn hard_splits_text_with_no_natural_break_points() {
        let content = "X".repeat(7000);
        let blocks = markdown_texts(&format(&content));
        assert!(blocks.len() > 1);
        assert_eq!(blocks.concat(), content);
    }

    #[test]
    fn splits_at_a_newline_when_no_sentence_boundary_exists() {
        let line = "word ".repeat(100);
        let content = [js_trim(&line); 10].join("\n");
        assert!(markdown_texts(&format(&content)).len() > 1);
    }

    // 50-block truncation

    #[test]
    fn truncates_to_50_blocks_with_a_truncation_notice() {
        let para = "B".repeat(2999);
        let content = vec![para.as_str(); 55].join("\n\n");
        let result = format(&content);
        assert_eq!(result.blocks.len(), 50);
        assert_eq!(
            block_json(&result.blocks[49]),
            json!({ "type": "context", "elements": [{ "type": "mrkdwn", "text": "_Message truncated due to length..._" }] })
        );
    }

    // Fallback when only context blocks

    #[test]
    fn adds_a_fallback_markdown_block_when_content_is_empty_but_a_trigger_exists() {
        let result = format_slack_message("", Some("HEARTBEAT"), None, None);
        assert!(!markdown_texts(&result).is_empty());
    }

    // formatNotification

    #[test]
    fn formats_an_info_notification() {
        let result = format_notification("Deploy", "v1.2.3 released", NotificationType::default());
        assert_eq!(result.text, "ℹ️ Deploy: v1.2.3 released");
        assert_eq!(result.blocks.len(), 1);
        assert_eq!(
            block_json(&result.blocks[0]),
            json!({ "type": "markdown", "text": "ℹ️ **Deploy**\n\nv1.2.3 released" })
        );
    }

    #[test]
    fn formats_a_warning_notification() {
        let result = format_notification("Disk", "low space", NotificationType::Warning);
        assert!(result.text.contains("⚠️"));
    }

    #[test]
    fn formats_an_error_notification() {
        let result = format_notification("Crash", "OOM killed", NotificationType::Error);
        assert!(result.text.contains("🚨"));
    }

    #[test]
    fn formats_a_success_notification() {
        let result = format_notification("Build", "passed", NotificationType::Success);
        assert!(result.text.contains("✅"));
    }

    #[test]
    fn a_notification_defaults_to_info() {
        let result = format_notification("Test", "msg", NotificationType::default());
        assert!(result.text.contains("ℹ️"));
    }

    // Feedback actions block

    #[test]
    fn omits_the_feedback_block_by_default() {
        let result = format("Some substantive content to analyse.");
        assert!(
            !result
                .blocks
                .iter()
                .any(|b| matches!(b, SlackBlock::Actions { .. }))
        );
    }

    #[test]
    fn appends_the_feedback_block_when_a_feedback_message_id_is_given() {
        let result = format_slack_message(
            "Some substantive content to analyse.",
            None,
            None,
            Some(&FormatSlackMessageOptions {
                feedback_message_id: Some("msg-42".into()),
                ..Default::default()
            }),
        );
        let actions = result
            .blocks
            .iter()
            .find(|b| matches!(b, SlackBlock::Actions { .. }))
            .unwrap();
        assert_eq!(actions, &build_feedback_actions_block("msg-42"));
    }

    #[test]
    fn the_feedback_block_carries_the_message_id_on_both_buttons() {
        let block = block_json(&build_feedback_actions_block("msg-abc"));
        assert_eq!(block["block_id"], FEEDBACK_BLOCK_ID);
        assert_eq!(block["elements"].as_array().unwrap().len(), 2);
        assert_eq!(block["elements"][0]["type"], "button");
        assert_eq!(block["elements"][0]["action_id"], FEEDBACK_ACTION_UP);
        assert_eq!(block["elements"][0]["value"], "msg-abc");
        assert_eq!(block["elements"][1]["type"], "button");
        assert_eq!(block["elements"][1]["action_id"], FEEDBACK_ACTION_DOWN);
        assert_eq!(block["elements"][1]["value"], "msg-abc");
    }

    #[test]
    fn the_feedback_block_comes_after_the_tool_calls_block() {
        let result = format_slack_message(
            "Substantive content.",
            None,
            Some(&[json!({ "tool": "kubectl" })]),
            Some(&FormatSlackMessageOptions {
                feedback_message_id: Some("msg-42".into()),
                ..Default::default()
            }),
        );
        assert!(matches!(
            result.blocks.last().unwrap(),
            SlackBlock::Actions { .. }
        ));
    }

    #[test]
    fn the_feedback_ack_is_a_generic_thank_you() {
        let ack = block_json(&build_feedback_ack_block());
        assert_eq!(ack["type"], "context");
        let text = ack["elements"][0]["text"].as_str().unwrap();
        assert!(text.contains("Thanks for the feedback"));
        assert!(!text.to_lowercase().contains("you rated"));
        assert!(!text.contains('👍'));
        assert!(!text.contains('👎'));
    }

    #[test]
    fn writes_every_block_key_in_slack_order() {
        let message = format_slack_message(
            "hello",
            Some("HEARTBEAT"),
            Some(&[json!({ "tool": "shell_exec" })]),
            Some(&FormatSlackMessageOptions {
                feedback_message_id: Some("m-1".into()),
                ..Default::default()
            }),
        );
        assert_eq!(
            serde_json::to_string(&message.blocks).unwrap(),
            r#"[{"type":"context","elements":[{"type":"mrkdwn","text":"💓 Heartbeat Alert"}]},{"type":"markdown","text":"hello"},{"type":"context","elements":[{"type":"mrkdwn","text":"🔧 shell_exec"}]},{"type":"actions","block_id":"lens_feedback","elements":[{"type":"button","action_id":"feedback_thumbs_up","text":{"type":"plain_text","text":"👍 Helpful","emoji":true},"value":"m-1"},{"type":"button","action_id":"feedback_thumbs_down","text":{"type":"plain_text","text":"👎 Not helpful","emoji":true},"value":"m-1"}]}]"#
        );
    }

    // slackChannelLabel

    #[test]
    fn names_the_channel_with_one_hash() {
        assert!(slack_channel_label("alerts").contains("the team Slack channel **#alerts**,"));
        assert!(slack_channel_label("#general").contains("the team Slack channel **#general**,"));
    }

    #[test]
    fn tells_the_agent_to_mention_someone_with_their_token() {
        assert!(slack_channel_label("alerts").contains("writing their token"));
    }

    const CHART: &str = "3f2a9c1e-5b7d-4e8a-9c21-7d4e5f6a8b90";

    fn charted() -> String {
        format!("Rates fell.\n\n![Euribor, past year](attachment:{CHART})\n\nThey bottomed in May.")
    }

    #[test]
    fn shows_an_uploaded_image_as_an_image_block_at_its_place() {
        let formatted = format_slack_message(
            &charted(),
            None,
            None,
            Some(&FormatSlackMessageOptions {
                images: HashMap::from([(CHART.to_string(), "F_CHART".to_string())]),
                ..Default::default()
            }),
        );
        let blocks = serde_json::to_value(&formatted.blocks).unwrap();
        let kinds: Vec<&str> = blocks
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["type"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["markdown", "image", "markdown"]);
        assert_eq!(
            blocks[1],
            serde_json::json!({ "type": "image", "slack_file": { "id": "F_CHART" }, "alt_text": "Euribor, past year" })
        );
        assert_eq!(
            formatted.text,
            "Rates fell.\n\nEuribor, past year\n\nThey bottomed in May."
        );
    }

    #[test]
    fn writes_an_image_it_has_no_upload_for_as_its_description_and_leaves_a_web_image_as_written() {
        let content = format!("{}\n\n![logo](https://example.com/logo.png)", charted());
        let formatted = format_slack_message(&content, None, None, None);
        assert_eq!(
            formatted.blocks,
            vec![SlackBlock::markdown(
                "Rates fell.\n\nEuribor, past year\n\nThey bottomed in May.\n\n![logo](https://example.com/logo.png)"
            )]
        );
    }
}
