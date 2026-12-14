//! Bound a model request without editing the messages kept for replay.
use crate::lib::telemetry::track_event;
use image::ImageDecoder;
use std::io::Cursor;

use super::json::bytes_to_base64;
use super::{
    ApiCallError, DataContent, FileData, LanguageModelV4CallOptions as Options,
    LanguageModelV4Part as Part, ToolResultContentPart as Item, ToolResultOutput,
};

#[cfg(test)]
mod tests;

// Leave space for provider framing. The transport checks the serialized request too.
const MAX_BODY: usize = 10_000_000;
const TARGET: usize = 9_000_000;
pub(crate) const IMAGE_COUNT: usize = 20;
pub(crate) const OMITTED: &str = "[Picture omitted for size. Reopen the original file or read the earlier tool result with search_conversations by position.]";

tokio::task_local! { static IMAGE_REQUEST: (); }

#[derive(Debug, thiserror::Error)]
#[error("The pictures exceed the request size limit.")]
struct TooLarge;

/// Check the final JSON after tools, provider fields and base64 encoding.
pub(crate) fn checked_body(body: String) -> anyhow::Result<String> {
    if body.len() > MAX_BODY && IMAGE_REQUEST.try_with(|_| ()).is_ok() {
        return Err(TooLarge.into());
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
fn visit(options: &mut Options, mut keep: impl FnMut(&mut DataContent, &mut String) -> bool) {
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
}

#[derive(Default)]
struct Images {
    count: usize,
    bytes: usize,
}

fn images(options: &mut Options) -> Images {
    let mut tally = Images::default();
    visit(options, |data, _| {
        tally.count += 1;
        tally.bytes += encoded_len(data);
        true
    });
    tally
}

fn fit(options: &mut Options, limit: usize, count: usize) {
    let mut remaining = limit;
    let mut slots = count.min(IMAGE_COUNT);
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

/// Only the transport call is repeated. Tool execution occurs after this returns.
pub(super) async fn send<T, F, Fut>(mut options: Options, send: F) -> anyhow::Result<T>
where
    F: Fn(Options) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<T>>,
{
    let original = images(&mut options);
    if original.count == 0 {
        return send(options).await;
    }
    let mut len = ByteCount::default();
    serde_json::to_writer(&mut len, &options)?;
    let overhead = len.0.saturating_sub(original.bytes);
    let limit = TARGET.saturating_sub(overhead);
    let mut budget = limit;
    if original.bytes <= limit && original.count <= IMAGE_COUNT {
        match IMAGE_REQUEST.scope((), send(options.clone())).await {
            Err(err) if size_rejection(&err) => budget = original.bytes / 2,
            result => return result,
        }
    }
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
            match IMAGE_REQUEST.scope((), send(options.clone())).await {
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

#[derive(Default)]
struct ByteCount(usize);
impl std::io::Write for ByteCount {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0 += data.len();
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
