use super::*;
use crate::ai::LanguageModelV4Message as Message;
use serde_json::Value;
use std::cell::Cell;

const SMALL_HOST: ImageRequestLimits = ImageRequestLimits {
    body_bytes: Some(10_000_000),
    images: Some(20),
};

fn photo() -> DataContent {
    let mut random = 17u32;
    let photo = image::RgbImage::from_fn(448, 400, |_, _| {
        random = random.wrapping_mul(1664525).wrapping_add(1013904223);
        let [a, b, c, _] = random.to_be_bytes();
        image::Rgb([a, b, c])
    });
    let mut png = Cursor::new(Vec::new());
    photo.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner().into()
}

fn prompt(photo: DataContent, count: usize) -> Options {
    let picture = Item::File {
        data: FileData::Data { data: photo },
        media_type: "image/png".into(),
        filename: None,
        provider_options: None,
    };
    Options {
        prompt: vec![Message::Tool {
            content: vec![Part::ToolResult {
                tool_call_id: "read".into(),
                tool_name: "view_file".into(),
                output: ToolResultOutput::Content {
                    value: vec![picture; count],
                },
                provider_options: None,
            }],
            provider_options: None,
        }],
        ..Default::default()
    }
}

#[tokio::test]
async fn fits_twenty_photos_and_counts_the_rest_of_the_request() {
    let original = prompt(photo(), 20);
    assert!(serde_json::to_vec(&original).unwrap().len() > SMALL_HOST.body_bytes.unwrap());
    let mut sent = send(original.clone(), SMALL_HOST, |options| async move {
        checked_body(serde_json::to_string(&options)?)?;
        Ok(options)
    })
    .await
    .unwrap();
    assert_eq!(images(&mut sent).count, 20);
    let mut previews = 0;
    visit(&mut sent, |data, media| {
        if media == "image/jpeg" {
            previews += 1;
        }
        assert!(image::load_from_memory(&data.to_bytes().unwrap()).is_ok());
        true
    });
    assert!(previews > 0);
    assert!(serde_json::to_vec(&original).unwrap().len() > SMALL_HOST.body_bytes.unwrap());
}

#[tokio::test]
async fn a_413_retries_the_model_with_a_smaller_picture() {
    let attempts = Cell::new(0);
    let original = prompt(photo(), 1);
    let mut sent = send(original.clone(), ImageRequestLimits::default(), |options| {
        let n = attempts.replace(attempts.get() + 1);
        async move {
            if n == 0 {
                assert_eq!(options.prompt.len(), 1);
                return Err(
                    ApiCallError::new("too large", "", Value::Null, Some(413), None, None).into(),
                );
            }
            Ok(options)
        }
    })
    .await
    .unwrap();
    assert_eq!(attempts.get(), 2);
    assert_eq!(images(&mut sent).count, 1);
    assert!(
        serde_json::to_vec(&sent).unwrap().len() < serde_json::to_vec(&original).unwrap().len()
    );
}

#[tokio::test]
async fn keeps_small_calls_identical_and_leaves_other_errors_alone() {
    let options = prompt(photo(), 1);
    let attempts = Cell::new(0);
    let expected = &options;
    let error = send(options.clone(), ImageRequestLimits::default(), |options| {
        attempts.set(attempts.get() + 1);
        async move {
            assert_eq!(options.prompt, expected.prompt);
            Err::<(), _>(
                ApiCallError::new("bad tool", "", Value::Null, Some(400), None, None).into(),
            )
        }
    })
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), "bad tool");
    assert_eq!(attempts.get(), 1);
}

#[tokio::test]
async fn bounds_long_histories_and_checks_final_provider_framing() {
    let mut options = prompt(DataContent::Base64("YWJj".into()), 290);
    let original = options.clone();
    options = send(options, SMALL_HOST, |options| async move {
        assert!(checked_body("x".repeat(SMALL_HOST.body_bytes.unwrap() + 1)).is_err());
        Ok(options)
    })
    .await
    .unwrap();
    assert!(images(&mut options).count <= SMALL_HOST.images.unwrap());
    assert_eq!(options.prompt[0].role(), original.prompt[0].role());
    let Part::ToolResult {
        output: ToolResultOutput::Content { value },
        ..
    } = &options.prompt[0].parts().unwrap()[0]
    else {
        panic!()
    };
    assert!(matches!(value.first(), Some(Item::Text { .. })));
    assert!(matches!(value.last(), Some(Item::File { .. })));
}

#[tokio::test]
async fn leaves_a_batch_above_ten_megabytes_unchanged_when_the_endpoint_accepts_it() {
    let original = prompt(photo(), 21);
    let bytes = serde_json::to_string(&original).unwrap();
    assert!(bytes.len() > 10_000_000 && bytes.len() < 25_000_000);
    for body_bytes in [None, Some(25_000_000), Some(128_000_000), Some(512_000_000)] {
        let limits = ImageRequestLimits {
            body_bytes,
            images: None,
        };
        let sent = send(original.clone(), limits, |options| async move {
            checked_body(serde_json::to_string(&options)?)
        })
        .await
        .unwrap();
        assert!(sent == bytes);
    }
}

#[test]
fn the_oldest_picture_changes_only_at_a_batch_boundary() {
    for cap in [20, HISTORY_IMAGES] {
        let mut previous = Vec::new();
        for n in cap + 1..=cap + 10 {
            let mut options = prompt(DataContent::Base64("YWJj".into()), n);
            assert_eq!(trim(&mut options, cap).count, n - 10);
            let Part::ToolResult {
                output: ToolResultOutput::Content { value },
                ..
            } = &options.prompt[0].parts().unwrap()[0]
            else {
                panic!()
            };
            assert!(value.starts_with(&previous));
            assert!(matches!(value.get(9), Some(Item::Text { .. })));
            assert!(matches!(value.get(10), Some(Item::File { .. })));
            previous = value.clone();
        }
        assert_eq!(retained(cap + 11, cap), cap - 9);
    }
}

#[test]
fn reloading_a_long_history_keeps_the_live_image_boundary() {
    let mut live = prompt(DataContent::Base64("YWJj".into()), HISTORY_IMAGES + 4);
    let mut loaded = live.clone();
    let mut remaining = HISTORY_IMAGES;
    visit(&mut loaded, |_, _| {
        let keep = remaining > 0;
        remaining = remaining.saturating_sub(1);
        keep
    });
    trim(&mut live, HISTORY_IMAGES);
    trim(&mut loaded, HISTORY_IMAGES);
    assert_eq!(live.prompt, loaded.prompt);
}
