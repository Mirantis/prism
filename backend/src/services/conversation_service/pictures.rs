//! Bound tool pictures separately from original attachments. A row and its pictures
//! share the same transaction, conversation, and deletion lifetime.
use super::*;
use crate::ai::image_budget::{OMITTED, preview};
use crate::ai::{
    DataContent, ModelMessage, ToolContentPart, ToolResultContentPart as Item, ToolResultOutput,
};

const ROW_BYTES: usize = 512 * 1024;
const ROWS: i64 = 512;
const EXPIRED: &str =
    "[Picture outside the saved history limit. For a file, reopen the original with view_file.]";

fn parts(messages: &mut [ModelMessage]) -> impl Iterator<Item = &mut Item> {
    messages
        .iter_mut()
        .rev()
        .filter_map(|msg| match msg {
            ModelMessage::Tool(tool) => Some(tool.content.iter_mut().rev()),
            _ => None,
        })
        .flatten()
        .filter_map(|part| {
            let ToolContentPart::ToolResult(result) = part else {
                return None;
            };
            let ToolResultOutput::Content { value } = &mut result.output else {
                return None;
            };
            Some(value.iter_mut().rev())
        })
        .flatten()
}

fn bound(messages: &mut [ModelMessage], mut budget: usize) -> bool {
    let mut changed = false;
    let mut remaining = parts(messages)
        .filter(|item| matches!(item, Item::ImageData { .. }))
        .count();
    for part in parts(messages) {
        let Item::ImageData {
            data, media_type, ..
        } = part
        else {
            continue;
        };
        let allowance = budget / remaining;
        remaining -= 1;
        if data.len() > allowance {
            changed = true;
            if allowance < 1024 {
                *part = Item::Text {
                    text: EXPIRED.into(),
                    provider_options: None,
                };
                continue;
            }
            let original = DataContent::Base64(std::mem::take(data));
            let Some(jpeg) = preview(&original, allowance) else {
                *part = Item::Text {
                    text: EXPIRED.into(),
                    provider_options: None,
                };
                continue;
            };
            *media_type = "image/jpeg".into();
            *data = jpeg;
        }
        budget -= data.len();
    }
    changed
}

/// Keep only the recent pictures in memory as the rows are read, newest first.
pub(super) fn replay(messages: &mut [ModelMessage], remaining: &mut usize) {
    for part in parts(messages) {
        if !matches!(part, Item::ImageData { .. }) {
            continue;
        }
        if *remaining == 0 {
            *part = Item::Text {
                text: OMITTED.into(),
                provider_options: None,
            };
        } else {
            *remaining -= 1;
        }
    }
}

pub(super) fn for_storage(mut messages: Vec<ModelMessage>) -> DbJson {
    bound(&mut messages, ROW_BYTES);
    DbJson(serde_json::to_value(messages).expect("model messages serialize"))
}

/// The rows displaced by this insert lose only their image parts. This runs inside
/// the insert transaction so a restart cannot miss a displaced row.
pub(super) fn expire(
    conn: &mut SqliteConnection,
    thread: &str,
    inserted: i64,
) -> anyhow::Result<()> {
    if inserted == 0 {
        return Ok(());
    }
    let old = mm::message_model_messages
        .inner_join(m::conversation_messages)
        .filter(m::thread_id.eq(thread))
        .order((m::created_at.desc(), m::id.desc()))
        .offset(ROWS)
        .limit(inserted)
        .select((mm::message_id, mm::messages))
        .load::<(String, Value)>(conn)?;
    for (id, value) in old {
        let Ok(mut messages) = serde_json::from_value::<Vec<ModelMessage>>(value) else {
            continue;
        };
        if bound(&mut messages, 0) {
            diesel::update(mm::message_model_messages.find(id))
                .set(mm::messages.eq(DbJson(serde_json::to_value(messages)?)))
                .execute(conn)?;
        }
    }
    Ok(())
}

/// Only tool images in an authorized message of the current thread. Reasoning,
/// other model messages and file bytes stay out of search results.
pub(crate) async fn saved(thread: String, id: String) -> anyhow::Result<Vec<Item>> {
    let value = crate::db::run(move |conn| {
        Ok(mm::message_model_messages
            .inner_join(m::conversation_messages)
            .filter(m::thread_id.eq(thread))
            .filter(mm::message_id.eq(id))
            .select(mm::messages)
            .first::<Value>(conn)
            .optional()?)
    })
    .await?;
    let Some(value) = value else {
        return Ok(vec![]);
    };
    let mut messages: Vec<ModelMessage> = serde_json::from_value(value)?;
    let mut pictures = parts(&mut messages)
        .filter(|item| matches!(item, Item::ImageData { .. }))
        .map(|item| item.clone())
        .collect::<Vec<_>>();
    pictures.reverse();
    Ok(pictures)
}
