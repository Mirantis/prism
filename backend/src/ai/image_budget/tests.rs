use super::*;
use crate::ai::LanguageModelV4Message as Message;
use serde_json::Value;
use std::cell::Cell;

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
    assert!(serde_json::to_vec(&original).unwrap().len() > MAX_BODY);
    let mut sent = send(original.clone(), |options| async move {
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
    assert!(serde_json::to_vec(&original).unwrap().len() > MAX_BODY);
}

#[tokio::test]
async fn a_413_retries_the_model_with_a_smaller_picture() {
    let attempts = Cell::new(0);
    let original = prompt(photo(), 1);
    let mut sent = send(original.clone(), |options| {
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
    let error = send(options.clone(), |options| {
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
    options = send(options, |options| async move {
        assert!(checked_body("x".repeat(MAX_BODY + 1)).is_err());
        Ok(options)
    })
    .await
    .unwrap();
    assert!(images(&mut options).count <= IMAGE_COUNT);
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
