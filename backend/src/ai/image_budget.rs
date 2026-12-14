//! Bound a model request without editing the messages kept for replay.
use crate::lib::telemetry::track_event;
use image::ImageDecoder;
use std::io::Cursor;

use super::json::bytes_to_base64;
use super::model::ImageRequestLimits;
use super::{
    ApiCallError, DataContent, FileData, LanguageModelV4CallOptions as Options,
    LanguageModelV4Part as Part, ToolResultContentPart as Item, ToolResultOutput,
};

#[cfg(test)]
mod tests;

// Bound the working history even on hosts that accept far larger requests.
// The saved pictures remain available through conversation search.
pub(crate) const HISTORY_IMAGES: usize = 60;
pub(crate) const OMITTED: &str = "[Picture omitted. Check the earlier tool result with search_conversations or reopen the file with view_file if available.]";

tokio::task_local! { static BODY_LIMIT: Option<usize>; }

#[derive(Debug, thiserror::Error)]
#[error("The pictures exceed the request size limit.")]
struct TooLarge {
    excess: usize,
}

/// Check the final JSON after tools, provider fields and base64 encoding.
pub(crate) fn checked_body(body: String) -> anyhow::Result<String> {
    if let Ok(Some(limit)) = BODY_LIMIT.try_with(|limit| *limit)
        && body.len() > limit
    {
        return Err(TooLarge {
            excess: body.len() - limit,
        }
        .into());
    }
    Ok(body)
}

fn size_rejection(err: &anyhow::Error) -> bool {
    if err.is::<TooLarge>() {
        return true;
    }
    let Some(api) = err.downcast_ref::<ApiCallError>() else {
        return false;
    };
    api.status_code == Some(413)
        || (api.status_code == Some(400)
            && [Some(api.message.as_str()), api.response_body.as_deref()]
                .into_iter()
                .flatten()
                .any(|s| s.to_ascii_lowercase().contains("request body too large")))
}

fn encoded_len(data: &DataContent) -> usize {
    match data {
        DataContent::Base64(value) => value.len(),
        DataContent::Bytes(bytes) => bytes.len().div_ceil(3) * 4,
    }
}

/// A preview is encoded separately from the attachment or recorded tool result.
pub(crate) fn preview(data: &DataContent, limit: usize) -> Option<String> {
    if limit < 1024 {
        return None;
    }
    let bytes = data.to_bytes().ok()?;
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    let orientation = decoder.orientation().ok();
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        picture.apply_orientation(orientation);
    }
    for width in [1600, 1024, 640, 384, 192] {
        if picture.width().max(picture.height()) > width {
            picture = picture.thumbnail(width, width);
        } else if width != 1600 {
            continue;
        }
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82)
            .encode_image(&picture.to_rgb8())
            .ok()?;
        if bytes.len().div_ceil(3) * 4 <= limit {
            return Some(bytes_to_base64(&bytes));
        }
    }
    None
}

// Walk normalized files in reverse so the latest screen stays available.
fn visit(
    options: &mut Options,
    mut keep: impl FnMut(&mut DataContent, &mut String) -> bool,
) -> usize {
    let mut omitted = 0;
    for msg in options.prompt.iter_mut().rev() {
        let Some(parts) = msg.parts_mut() else {
            continue;
        };
        for part in parts.iter_mut().rev() {
            match part {
                Part::File {
                    data: FileData::Data { data },
                    media_type,
                    ..
                } if media_type.starts_with("image/") => {
                    if !keep(data, media_type) {
                        *part = Part::Text {
                            text: OMITTED.into(),
                            provider_options: None,
                        };
                    }
                }
                Part::ToolResult {
                    output: ToolResultOutput::Content { value },
                    ..
                } => {
                    for item in value.iter_mut().rev() {
                        if matches!(item, Item::Text {text, ..} if text == OMITTED) {
                            omitted += 1;
                        }
                        if let Item::File {
                            data: FileData::Data { data },
                            media_type,
                            ..
                        } = item
                            && media_type.starts_with("image/")
                            && !keep(data, media_type)
                        {
                            *item = Item::Text {
                                text: OMITTED.into(),
                                provider_options: None,
                            };
                        }
                    }
                }
                _ => {}
            }
        }
    }
    omitted
}

#[derive(Default)]
struct Images {
    omitted: usize,
    count: usize,
    bytes: usize,
}

fn images(options: &mut Options) -> Images {
    let mut tally = Images::default();
    tally.omitted = visit(options, |data, _| {
        tally.count += 1;
        tally.bytes += encoded_len(data);
        true
    });
    tally
}

fn fit(options: &mut Options, limit: usize, count: usize) {
    let mut remaining = limit;
    let mut slots = count;
    visit(options, |data, media| {
        if slots == 0 {
            return false;
        }
        let allowance = remaining / slots;
        slots -= 1;
        if encoded_len(data) > allowance {
            let Some(jpeg) = preview(data, allowance) else {
                return false;
            };
            *data = DataContent::Base64(jpeg);
            *media = "image/jpeg".into();
        }
        remaining -= encoded_len(data);
        true
    });
}

async fn smaller(mut options: Options, limit: usize, count: usize) -> anyhow::Result<Options> {
    Ok(tokio::task::spawn_blocking(move || {
        fit(&mut options, limit, count);
        options
    })
    .await?)
}

/// Retire the oldest pictures in groups. A new picture within the same
/// group leaves every earlier message byte-identical.
fn retained(total: usize, cap: usize) -> usize {
    let batch = (cap / 2).clamp(1, 10);
    total.saturating_sub(total.saturating_sub(cap).div_ceil(batch) * batch)
}

fn trim(options: &mut Options, limit: usize) -> Images {
    let original = images(options);
    // A streaming history read can already have replaced old pictures with
    // the same marker. Count their positions to keep the live batch boundary.
    let keep = retained(original.count + original.omitted, limit);
    if original.count <= keep {
        return original;
    }
    let mut seen = 0;
    visit(options, |_, _| {
        seen += 1;
        seen <= keep
    });
    images(options)
}

/// Only the transport call is repeated. Tool execution occurs after this returns.
pub(super) async fn send<T, F, Fut>(
    mut options: Options,
    limits: ImageRequestLimits,
    send: F,
) -> anyhow::Result<T>
where
    F: Fn(Options) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<T>>,
{
    let cap = limits.images.unwrap_or(HISTORY_IMAGES).min(HISTORY_IMAGES);
    let original = trim(&mut options, cap);
    if original.count == 0 {
        return send(options).await;
    }
    // Measure the provider's final JSON. An unknown endpoint gets the full
    // request first and can report a smaller limit with HTTP 413.
    let rejected = match BODY_LIMIT
        .scope(limits.body_bytes, send(options.clone()))
        .await
    {
        Err(err) if size_rejection(&err) => err,
        result => return result,
    };
    let mut budget = rejected
        .downcast_ref::<TooLarge>()
        .map_or(original.bytes / 2, |error| {
            original.bytes.saturating_sub(error.excess + 1024)
        });
    track_event(
        "image request reduction started",
        None,
        Some(indexmap::indexmap! {
            "images".into() => original.count.to_string(),
        }),
    );
    let result = async {
        let mut count = original.count;
        for _ in 0..2 {
            options = smaller(options, budget, count).await?;
            let current = images(&mut options);
            match BODY_LIMIT.scope(limits.body_bytes, send(options.clone())).await {
                Err(err) if size_rejection(&err) => {}
                result => return result,
            }
            if current.count == 0 {break;}
            budget = current.bytes / 2;
            count = current.count;
        }
        anyhow::bail!("The request is still too large after reducing the pictures. The original files are unchanged.")
    }.await;
    track_event(
        "image request reduction finished",
        None,
        Some(indexmap::indexmap! {
            "success".into() => result.is_ok().to_string(),
        }),
    );
    result
}
