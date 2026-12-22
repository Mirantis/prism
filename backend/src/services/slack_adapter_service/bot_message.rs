//! A message another app's bot posted in Slack: its sender's name and its text.
//! An alerting tool often posts its details in attachments or blocks.

use serde_json::Value;

use super::str_field;

/// The name Slack shows for the bot, or its id when the event has no name.
pub(super) fn bot_sender(message: &Value) -> &str {
    str_field(message, "username")
        .or_else(|| str_field(message.get("bot_profile")?, "name"))
        .or_else(|| str_field(message, "bot_id"))
        .unwrap_or("bot")
}

/// The message's text, then the text of its blocks and attachments, one part per line.
/// A sender often repeats its text in a block or an attachment: a repeat is left out.
/// A value that repeats inside a group stays, as each item of a grouped alert has its own.
pub(super) fn bot_text(message: &Value) -> String {
    let mut own = texts(message, &["text"]);
    add_new(&mut own, block_texts(message), &[]);
    let mut parts = own.clone();
    for attachment in items(message, "attachments") {
        let mut attached = Vec::new();
        for group in [
            texts(attachment, &["pretext", "title", "text"]),
            field_texts(attachment),
            block_texts(attachment),
        ] {
            add_new(&mut attached, group, &own);
        }
        if attached.is_empty() {
            add_new(&mut attached, texts(attachment, &["fallback"]), &own);
        }
        parts.append(&mut attached);
    }
    parts.join("\n")
}

/// Adds the parts of a group that neither `parts` nor `own` had before the group.
fn add_new(parts: &mut Vec<String>, mut group: Vec<String>, own: &[String]) {
    group.retain(|part| !parts.contains(part) && !own.contains(part));
    parts.append(&mut group);
}

fn texts(holder: &Value, keys: &[&str]) -> Vec<String> {
    keys.iter()
        .filter_map(|key| str_field(holder, key))
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .collect()
}

fn field_texts(attachment: &Value) -> Vec<String> {
    items(attachment, "fields")
        .map(|field| texts(field, &["title", "value"]).join(": "))
        .filter(|text| !text.is_empty())
        .collect()
}

fn block_texts(holder: &Value) -> Vec<String> {
    let mut found = Vec::new();
    for block in items(holder, "blocks") {
        match str_field(block, "type") {
            Some("rich_text") => {
                found.extend(Some(rich_text(block)).filter(|text| !text.is_empty()));
            }
            Some("image") => {
                found.extend(texts(&block["title"], &["text"]));
                found.extend(texts(block, &["alt_text"]));
            }
            Some("data_visualization") => {
                found.extend(texts(block, &["title"]));
                found.extend(chart_texts(&block["chart"]));
            }
            _ => {
                for row in items(block, "rows").filter_map(Value::as_array) {
                    found.push(row.iter().map(cell_text).collect::<Vec<_>>().join(" | "));
                }
                found.extend(texts(block, &["text"]));
                for object in block
                    .get("text")
                    .into_iter()
                    .chain(items(block, "fields"))
                    .chain(items(block, "elements"))
                {
                    found.extend(texts(object, &["text"]));
                }
            }
        }
    }
    found
}

/// The axis labels of a chart, then a line per value: a pie chart has segments, and
/// the other charts have named series.
fn chart_texts(chart: &Value) -> Vec<String> {
    let point = |point: &Value| {
        let label = str_field(point, "label").unwrap_or_default();
        format!("{label}: {}", point["value"])
    };
    let mut found = texts(&chart["axis_config"], &["x_label", "y_label"]);
    found.extend(items(chart, "segments").map(point));
    for series in items(chart, "series") {
        let name = str_field(series, "name").unwrap_or_default();
        found.extend(items(series, "data").map(|data| format!("{name}, {}", point(data))));
    }
    found
}

/// The text of a table cell, which is plain or rich text.
fn cell_text(cell: &Value) -> String {
    match str_field(cell, "text") {
        Some(text) => text.trim().to_string(),
        None => rich_text(cell),
    }
}

/// The text of a rich text node: a line per section and list item, with links,
/// mentions and emoji as Slack writes them in `text`.
fn rich_text(node: &Value) -> String {
    let field = |key| str_field(node, key).unwrap_or_default();
    match field("type") {
        "text" => field("text").to_string(),
        "link" => match (field("url"), field("text")) {
            (url, "") => format!("<{url}>"),
            (url, label) => format!("<{url}|{label}>"),
        },
        "user" => format!("<@{}>", field("user_id")),
        "usergroup" => format!("<!subteam^{}>", field("usergroup_id")),
        "channel" => format!("<#{}>", field("channel_id")),
        "broadcast" => format!("<!{}>", field("range")),
        "emoji" => format!(":{}:", field("name")),
        "date" => field("fallback").to_string(),
        "rich_text" | "rich_text_list" => items(node, "elements")
            .map(|line| rich_text(line).trim().to_string())
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => items(node, "elements").map(rich_text).collect(),
    }
}

fn items<'a>(holder: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    holder
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_a_bot_by_its_username_then_its_profile_then_its_id() {
        let mut message = json!({
            "bot_id": "B1", "bot_profile": { "name": "Alerts" }, "username": "Night alerts",
        });
        assert_eq!(bot_sender(&message), "Night alerts");
        message["username"] = json!("");
        assert_eq!(bot_sender(&message), "Alerts");
        message["bot_profile"] = json!(null);
        assert_eq!(bot_sender(&message), "B1");
    }

    #[test]
    fn reads_the_text_of_attachments_and_blocks_once() {
        let message = json!({
            "text": "Disk almost full",
            "blocks": [
                { "type": "header", "text": { "type": "plain_text", "text": "Disk almost full" } },
                { "type": "section", "text": { "type": "mrkdwn", "text": "*Host:* db-1" },
                  "fields": [{ "type": "mrkdwn", "text": "*Used:* 97%" }] },
                { "type": "divider" },
                { "type": "context", "elements": [
                    { "type": "image", "image_url": "https://example.com/i.png", "alt_text": "icon" },
                    { "type": "mrkdwn", "text": "Rule 7" },
                ] },
            ],
            "attachments": [
                { "fallback": "Disk almost full on db-1", "title": "db-1", "text": "97% of 100 GB",
                  "fields": [{ "title": "Region", "value": "north" }, { "title": "", "value": "paged" }] },
                { "blocks": [{ "type": "section", "text": { "type": "mrkdwn", "text": "Runbook 12" } }] },
                { "fallback": "Chart of the last hour", "image_url": "https://example.com/c.png" },
            ],
        });
        assert_eq!(
            bot_text(&message),
            "Disk almost full\n*Host:* db-1\n*Used:* 97%\nRule 7\ndb-1\n97% of 100 GB\nRegion: north\npaged\nRunbook 12\nChart of the last hour"
        );
        assert_eq!(bot_text(&json!({ "text": "" })), "");
    }

    #[test]
    fn keeps_a_value_that_repeats_across_the_items_of_a_grouped_alert() {
        let attachment = |host: &str, status: &str| json!({ "title": host, "fields": [{ "title": "Status", "value": status }] });
        let section = |host: &str, status: &str| {
            json!({ "type": "section", "text": { "type": "mrkdwn", "text": host },
                    "fields": [{ "type": "mrkdwn", "text": format!("Status: {status}") }] })
        };
        let grouped = "db-1\nStatus: down\ndb-2\nStatus: up\ndb-3\nStatus: down";
        assert_eq!(
            bot_text(&json!({ "attachments": [
                attachment("db-1", "down"), attachment("db-2", "up"), attachment("db-3", "down"),
            ] })),
            grouped
        );
        assert_eq!(
            bot_text(&json!({ "blocks": [
                section("db-1", "down"), section("db-2", "up"), section("db-3", "down"),
            ] })),
            grouped
        );
    }

    #[test]
    fn reads_the_title_and_the_alt_text_of_an_image_block() {
        let message = json!({ "text": "", "blocks": [{
            "type": "image", "image_url": "https://example.com/c.png",
            "title": { "type": "plain_text", "text": "Disk usage" },
            "alt_text": "db-1 disk usage at 97%",
        }] });
        assert_eq!(bot_text(&message), "Disk usage\ndb-1 disk usage at 97%");
    }

    #[test]
    fn reads_the_title_and_the_values_of_a_chart_block() {
        let chart = |chart: Value| json!({ "text": "", "blocks": [{ "type": "data_visualization", "title": "Disk usage", "chart": chart }] });
        assert_eq!(
            bot_text(&chart(json!({ "type": "pie", "segments": [
                { "label": "db-1", "value": 97 }, { "label": "db-2", "value": 40.5 },
            ] }))),
            "Disk usage\ndb-1: 97\ndb-2: 40.5"
        );
        assert_eq!(
            bot_text(&chart(json!({ "type": "line", "series": [
                { "name": "db-1", "data": [{ "label": "10:00", "value": 91 }, { "label": "10:05", "value": 97 }] },
                { "name": "db-2", "data": [{ "label": "10:00", "value": 40 }] },
            ], "axis_config": { "categories": ["10:00", "10:05"], "y_label": "Used %" } }))),
            "Disk usage\nUsed %\ndb-1, 10:00: 91\ndb-1, 10:05: 97\ndb-2, 10:00: 40"
        );
    }

    #[test]
    fn reads_a_table_block_row_by_row() {
        let raw = |text: &str| json!({ "type": "raw_text", "text": text });
        let bold = |text: &str| {
            json!({ "type": "rich_text", "elements": [{ "type": "rich_text_section",
                "elements": [{ "type": "text", "text": text, "style": { "bold": true } }] }] })
        };
        let message = json!({ "blocks": [{ "type": "table", "rows": [
            [bold("Host"), bold("Status")],
            [raw("db-1"), raw("down")],
            [raw("db-2"), raw("")],
        ] }] });
        assert_eq!(bot_text(&message), "Host | Status\ndb-1 | down\ndb-2 | ");
    }

    #[test]
    fn reads_a_rich_text_block() {
        let mut message = json!({
            "text": "",
            "blocks": [{ "type": "rich_text", "elements": [
                { "type": "rich_text_section", "elements": [
                    { "type": "emoji", "name": "warning" },
                    { "type": "text", "text": " Backup of " },
                    { "type": "text", "text": "db-1", "style": { "bold": true } },
                    { "type": "text", "text": " failed, see " },
                    { "type": "link", "url": "https://example.com/r/12", "text": "runbook 12" },
                    { "type": "text", "text": "\n" },
                ] },
                { "type": "rich_text_list", "style": "bullet", "elements": [
                    { "type": "rich_text_section", "elements": [{ "type": "text", "text": "Disk full" }] },
                    { "type": "rich_text_section", "elements": [
                        { "type": "text", "text": "On call: " }, { "type": "user", "user_id": "U7" },
                    ] },
                ] },
                { "type": "rich_text_preformatted", "elements": [{ "type": "text", "text": "exit 28" }] },
            ] }],
        });
        assert_eq!(
            bot_text(&message),
            ":warning: Backup of db-1 failed, see <https://example.com/r/12|runbook 12>\nDisk full\nOn call: <@U7>\nexit 28"
        );
        let details = bot_text(&message);
        message["text"] = json!("New alert");
        assert_eq!(bot_text(&message), format!("New alert\n{details}"));
        message["text"] = json!(details);
        assert_eq!(bot_text(&message), details);
    }
}
