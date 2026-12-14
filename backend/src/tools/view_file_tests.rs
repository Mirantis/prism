use super::*;
use crate::ai::{ToModelOutputOptions, ToolExecutionOptions};
use crate::lib::execution_environments::workspace::path_resolve;
use crate::lib::pending_file_writes::create_pending_file_writes;
use crate::tools::attachments::tests::insert;

const THREAD_ID: &str = "thread-001";
const AGENT_ID: &str = "agent-001";
const USER_ID: &str = "user-001";

/// The 8-byte PNG signature: the content check reads the first bytes for the type.
const PNG_HEADER: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];

fn attachment(id: &str) -> ViewFileInput {
    ViewFileInput {
        attachment_id: Some(id.to_string()),
        path: None,
    }
}

fn path(path: &str) -> ViewFileInput {
    ViewFileInput {
        attachment_id: None,
        path: Some(path.to_string()),
    }
}

fn failure(result: ViewFileResult) -> String {
    match result {
        ViewFileResult::Failure(f) => f.error,
        ViewFileResult::Success(s) => panic!("expected a failure, got {s:?}"),
    }
}

fn view_success(result: ViewFileResult) -> ViewFileSuccess {
    match result {
        ViewFileResult::Success(s) => s,
        ViewFileResult::Failure(f) => panic!("expected a success, got {f:?}"),
    }
}

async fn view(input: ViewFileInput, ctx: ViewFileContext) -> ViewFileResult {
    run_view_file(input, USER_ID, AGENT_ID, Some(THREAD_ID), ctx)
        .await
        .unwrap()
}

fn pdf_ctx() -> (ViewFileContext, Arc<Mutex<Vec<ModelMessage>>>) {
    let registered = Arc::new(Mutex::new(Vec::new()));
    let sink = registered.clone();
    let ctx = ViewFileContext {
        register_injection: Some(Arc::new(move |m| sink.lock().push(m))),
        injected_document_ids: Some(Arc::new(Mutex::new(HashSet::new()))),
        ..Default::default()
    };
    (ctx, registered)
}

/// A workspace holding `files`, and the context that resolves paths from it.
fn workspace(files: &[(&str, &[u8])]) -> (tempfile::TempDir, ViewFileContext) {
    let dir = tempfile::tempdir().unwrap();
    for (name, data) in files {
        std::fs::write(dir.path().join(name), data).unwrap();
    }
    let ctx = ViewFileContext {
        workspace: path_resolve(dir.path().to_str().unwrap()),
        ..Default::default()
    };
    (dir, ctx)
}

#[test]
fn the_definitions_match_the_fixture() {
    let tools = get_view_file_tools(
        "user-1",
        "agent-1",
        Some("thread-1"),
        None,
        None,
        ImageLimit::UploadCap,
        None,
    );
    crate::tools::schema_fixture::assert_matches_fixture("view-file", &tools);
}

#[test]
fn a_model_that_takes_no_image_gets_no_tool() {
    let tools = get_view_file_tools(
        "user-1",
        "agent-1",
        Some("thread-1"),
        None,
        None,
        ImageLimit::NoImages,
        None,
    );
    assert!(tools.is_empty());
}

#[test]
fn the_description_names_the_vendor_image_limit() {
    let description = view_file_description(ImageLimit::Base64Bytes(5 * 1024 * 1024));
    assert!(
        description.contains("An image can be at most 3.75 MB and a PDF 10 MB."),
        "{description}"
    );
}

#[tokio::test]
#[serial_test::serial]
async fn refuses_a_call_with_both_sources_or_neither() {
    let _db = crate::db::testing::test_db();
    for input in [
        ViewFileInput::default(),
        ViewFileInput {
            attachment_id: Some("att-001".to_string()),
            path: Some("a.png".to_string()),
        },
    ] {
        assert_eq!(
            failure(view(input, Default::default()).await),
            "Give exactly one of attachmentId and path."
        );
    }
}

#[tokio::test]
#[serial_test::serial]
async fn an_attachment_of_another_thread_is_not_found() {
    let _db = crate::db::testing::test_db();
    let error = failure(
        run_view_file(
            attachment("att-001"),
            USER_ID,
            AGENT_ID,
            None,
            Default::default(),
        )
        .await
        .unwrap(),
    );
    assert_eq!(error, "Attachment not found.");
    let id = insert("a.png", "image/png", Some(b"x"), None, "other-thread").await;
    assert_eq!(
        failure(view(attachment(&id), Default::default()).await),
        "Attachment not found."
    );
}

#[tokio::test]
#[serial_test::serial]
async fn an_image_attachment_returns_metadata_and_never_bytes() {
    let _db = crate::db::testing::test_db();
    let id = insert(
        "screenshot.png",
        "image/png",
        Some(b"fake-png-bytes"),
        None,
        THREAD_ID,
    )
    .await;
    let result = view(attachment(&id), Default::default()).await;
    assert_eq!(
        serde_json::to_string(&result).unwrap(),
        format!(
            r#"{{"success":true,"attachmentId":"{id}","filename":"screenshot.png","mediaType":"image/png","sizeBytes":14,"category":"image","note":"Image \"screenshot.png\" is attached to this tool result for this turn. In a later turn, call view_file again if you need it back."}}"#
        )
    );
}

#[tokio::test]
#[serial_test::serial]
async fn expired_content_is_reported_and_claims_nothing() {
    let _db = crate::db::testing::test_db();
    let image = insert("screenshot.png", "image/png", None, None, THREAD_ID).await;
    let error = failure(view(attachment(&image), Default::default()).await);
    assert!(error.contains("expired"), "{error}");

    let pdf = insert("gone.pdf", "application/pdf", None, None, THREAD_ID).await;
    let (ctx, registered) = pdf_ctx();
    let error = failure(view(attachment(&pdf), ctx.clone()).await);
    assert!(error.contains("expired"), "{error}");
    assert!(ctx.injected_document_ids.unwrap().lock().is_empty());
    assert!(registered.lock().is_empty());
}

/// A live Bedrock request accepted a 3,932,160-byte image (5 MiB of base64) and
/// refused one a byte longer: "image exceeds 5 MB maximum: 5242884 bytes > 5242880 bytes".
#[tokio::test]
#[serial_test::serial]
async fn an_image_is_held_to_the_vendor_limit_in_base64_bytes() {
    let _db = crate::db::testing::test_db();
    let ctx = |image_limit: ImageLimit| ViewFileContext {
        image_limit,
        ..Default::default()
    };
    let largest = insert("a.png", "image/png", Some(b"x"), Some(3_932_160), THREAD_ID).await;
    let over = insert("b.png", "image/png", Some(b"x"), Some(3_932_161), THREAD_ID).await;
    let five_mib = ImageLimit::Base64Bytes(5 * 1024 * 1024);

    view_success(view(attachment(&largest), ctx(five_mib)).await);
    assert_eq!(
        failure(view(attachment(&over), ctx(five_mib)).await),
        "Image exceeds the 3.75 MB size limit for inline viewing. Write it to disk with hydrate_attachment, shrink it with a shell command, and view the smaller copy by path."
    );
    view_success(view(attachment(&over), ctx(ImageLimit::UploadCap)).await);
}

#[tokio::test]
#[serial_test::serial]
async fn a_pdf_without_a_registrar_and_other_types_are_refused() {
    let _db = crate::db::testing::test_db();
    for (name, media_type) in [
        ("doc.pdf", "application/pdf"),
        ("archive.zip", "application/zip"),
    ] {
        let id = insert(name, media_type, Some(b"x"), None, THREAD_ID).await;
        assert_eq!(
            failure(view(attachment(&id), Default::default()).await),
            "This file type cannot be viewed inline. Use hydrate_attachment to write it to disk and inspect it with shell tools."
        );
    }
}

#[tokio::test]
#[serial_test::serial]
async fn a_pdf_attachment_is_attached_as_a_user_message_document_once() {
    let _db = crate::db::testing::test_db();
    let data = b"%PDF-1.7 fake";
    let id = insert("report.pdf", "application/pdf", Some(data), None, THREAD_ID).await;
    let (ctx, registered) = pdf_ctx();

    let first = view_success(view(attachment(&id), ctx.clone()).await);
    assert_eq!(first.category, ViewCategory::Pdf);
    assert!(first.note.contains("report.pdf"));

    {
        let registered = registered.lock();
        assert_eq!(registered.len(), 1);
        let ModelMessage::User(message) = &registered[0] else {
            panic!("expected a user message");
        };
        let UserContent::Parts(parts) = &message.content else {
            panic!("expected parts");
        };
        let UserContentPart::File(file) = &parts[0] else {
            panic!("expected a file part");
        };
        assert_eq!(file.media_type, "application/pdf");
        assert_eq!(file.filename.as_deref(), Some("report.pdf"));
        assert_eq!(
            Value::Object(file.provider_options.clone().unwrap()),
            json!({ "bedrock": { "citations": { "enabled": true } } })
        );
        let UserContentPart::Text(text) = &parts[1] else {
            panic!("expected a text part");
        };
        assert_eq!(
            text.text,
            format!("[Document \"report.pdf\" (id={id}) attached for analysis via view_file]")
        );
    }

    let (a, b) = tokio::join!(
        view(attachment(&id), ctx.clone()),
        view(attachment(&id), ctx.clone()),
    );
    let second = view_success(a);
    view_success(b);
    assert!(second.note.contains("already attached"));
    assert_eq!(registered.lock().len(), 1);
}

#[tokio::test]
#[serial_test::serial]
async fn an_oversized_pdf_attachment_is_refused_with_a_hydrate_hint() {
    let _db = crate::db::testing::test_db();
    let id = insert(
        "huge.pdf",
        "application/pdf",
        Some(b"x"),
        Some(11 * 1024 * 1024),
        THREAD_ID,
    )
    .await;
    let (ctx, _) = pdf_ctx();
    assert_eq!(
        failure(view(attachment(&id), ctx).await),
        "Document exceeds the 10 MB size limit for inline viewing. Use hydrate_attachment to write it to disk and inspect it with shell tools (e.g. pdftotext)."
    );
}

#[tokio::test]
#[serial_test::serial]
async fn a_path_resolves_from_the_workspace_and_is_typed_by_its_content() {
    let _db = crate::db::testing::test_db();
    let png = [PNG_HEADER.as_slice(), b"pixels"].concat();
    let (_dir, ctx) = workspace(&[("chart.png", &png), ("notes.png", b"plain text")]);

    let shown = view_success(view(path("chart.png"), ctx.clone()).await);
    let full = format!("{}/chart.png", ctx.workspace);
    assert_eq!(
        serde_json::to_value(&shown).unwrap(),
        json!({
            "success": true,
            "path": full,
            "filename": "chart.png",
            "mediaType": "image/png",
            "sizeBytes": 14,
            "category": "image",
            "note": "Image \"chart.png\" is attached to this tool result for this turn. In a later turn, call view_file again if you need it back.",
        })
    );
    view_success(view(path(&full), ctx.clone()).await);

    assert_eq!(
        failure(view(path("notes.png"), ctx.clone()).await),
        "This file type cannot be viewed inline. Inspect it with shell tools."
    );
}

#[tokio::test]
#[serial_test::serial]
async fn a_path_outside_the_workspace_or_missing_is_refused() {
    let _db = crate::db::testing::test_db();
    let (_dir, ctx) = workspace(&[]);

    let outside = failure(view(path("../elsewhere.png"), ctx.clone()).await);
    assert!(outside.starts_with("Path outside workspace."), "{outside}");

    let missing = failure(view(path("missing.png"), ctx.clone()).await);
    assert!(
        missing.starts_with(&format!("Cannot read {}/missing.png: ", ctx.workspace)),
        "{missing}"
    );

    std::fs::create_dir(format!("{}/shots", ctx.workspace)).unwrap();
    assert_eq!(
        failure(view(path("shots"), ctx.clone()).await),
        format!("{}/shots is a directory.", ctx.workspace)
    );
}

#[tokio::test]
#[serial_test::serial]
async fn a_path_image_over_the_vendor_limit_gets_a_shrink_hint() {
    let _db = crate::db::testing::test_db();
    let png = [PNG_HEADER.as_slice(), &[0u8; 3_932_153]].concat();
    let (_dir, mut ctx) = workspace(&[("photo.png", &png)]);
    ctx.image_limit = ImageLimit::Base64Bytes(5 * 1024 * 1024);
    assert_eq!(
        failure(view(path("photo.png"), ctx).await),
        "Image exceeds the 3.75 MB size limit for inline viewing. Shrink it with a shell command and view the smaller copy by path."
    );
}

#[tokio::test]
#[serial_test::serial]
async fn a_path_pdf_is_attached_under_its_path() {
    let _db = crate::db::testing::test_db();
    let (_dir, files) = workspace(&[("brief.pdf", b"%PDF-1.4 fake")]);
    let (ctx, registered) = pdf_ctx();
    let ctx = ViewFileContext {
        workspace: files.workspace.clone(),
        ..ctx
    };

    let shown = view_success(view(path("brief.pdf"), ctx.clone()).await);
    assert_eq!(shown.category, ViewCategory::Pdf);
    let registered = registered.lock();
    let ModelMessage::User(message) = &registered[0] else {
        panic!("expected a user message");
    };
    let UserContent::Parts(parts) = &message.content else {
        panic!("expected parts");
    };
    let UserContentPart::Text(text) = &parts[1] else {
        panic!("expected a text part");
    };
    assert_eq!(
        text.text,
        format!(
            "[Document \"brief.pdf\" ({}/brief.pdf) attached for analysis via view_file]",
            files.workspace
        )
    );
}

/// Run the tool's `execute` as a step does, under `tool_call_id`.
async fn execute(tools: &ToolSet, tool_call_id: &str, input: Value) -> Value {
    let execute = tools[VIEW_FILE_TOOL_NAME].execute.clone().unwrap();
    execute(
        input,
        ToolExecutionOptions {
            tool_call_id: tool_call_id.to_string(),
            ..Default::default()
        },
    )
    .await
    .unwrap()
}

/// The tool's model output for `output`, as the step builds it for `tool_call_id`.
async fn model_output(tools: &ToolSet, tool_call_id: &str, output: Value) -> Value {
    let to_model = tools[VIEW_FILE_TOOL_NAME].to_model_output.clone().unwrap();
    let shown = to_model(ToModelOutputOptions {
        tool_call_id: tool_call_id.to_string(),
        input: json!({}),
        output,
    })
    .await
    .unwrap();
    serde_json::to_value(shown).unwrap()
}

#[tokio::test]
async fn views_a_preview_of_an_oversized_photo_and_keeps_the_file_intact() {
    let image = image::RgbImage::from_fn(160, 160, |x, y| image::Rgb([x as u8, y as u8, 4]));
    let mut buf = std::io::Cursor::new(Vec::new());
    image.write_to(&mut buf, image::ImageFormat::Png).unwrap();
    let mut png = buf.into_inner();
    png.resize(64_000, 0);
    let (dir, _) = workspace(&[("receipt.png", &png)]);
    let tools = get_view_file_tools(
        USER_ID,
        AGENT_ID,
        Some(THREAD_ID),
        dir.path().to_str(),
        None,
        ImageLimit::Base64Bytes(32_000),
        None,
    );
    let result = execute(&tools, "preview", json!({"path":"receipt.png"})).await;
    let output = model_output(&tools, "preview", result).await;
    assert_eq!(output["value"][1]["mediaType"], "image/jpeg");
    let bytes = output["value"][1]["data"].as_str().unwrap();
    assert!(bytes.len() <= 32_000);
    assert_eq!(std::fs::read(dir.path().join("receipt.png")).unwrap(), png);
}

#[tokio::test]
#[serial_test::serial]
async fn the_model_output_shows_the_bytes_the_call_checked() {
    let _db = crate::db::testing::test_db();
    let id = insert("photo.jpg", "image/jpeg", Some(b"hello"), None, THREAD_ID).await;
    let png = [PNG_HEADER.as_slice(), b"chart"].concat();
    let (dir, _) = workspace(&[("chart.png", &png), ("agent.db", b"secret")]);
    let root = dir.path().to_str().unwrap().to_string();
    let tools = get_view_file_tools(
        USER_ID,
        AGENT_ID,
        Some(THREAD_ID),
        Some(&root),
        None,
        ImageLimit::UploadCap,
        None,
    );

    let output = execute(&tools, "call-1", json!({ "attachmentId": id })).await;
    assert_eq!(
        model_output(&tools, "call-1", output.clone()).await,
        json!({
            "type": "content",
            "value": [
                { "type": "text", "text": "[Viewing photo.jpg]" },
                { "type": "image-data", "data": "aGVsbG8=", "mediaType": "image/jpeg" }
            ]
        })
    );
    // The bytes go out once: a second conversion of the call finds none.
    assert_eq!(
        model_output(&tools, "call-1", output).await,
        serde_json::to_value(ToolResultOutput::text(
            "The content of \"photo.jpg\" is no longer available."
        ))
        .unwrap()
    );

    // A result filter that names another file in the output does not change the bytes.
    let mut output = execute(&tools, "call-2", json!({ "path": "chart.png" })).await;
    output["path"] = json!(format!("{root}/agent.db"));
    let shown = model_output(&tools, "call-2", output).await;
    assert_eq!(
        shown["value"][1]["data"],
        base64::engine::general_purpose::STANDARD.encode(&png)
    );
    assert_eq!(shown["value"][1]["mediaType"], "image/png");
}

#[tokio::test]
#[serial_test::serial]
async fn the_model_output_of_a_pdf_a_failure_or_a_filtered_result_is_text() {
    let _db = crate::db::testing::test_db();
    let tools = get_view_file_tools(
        USER_ID,
        AGENT_ID,
        Some(THREAD_ID),
        None,
        None,
        ImageLimit::UploadCap,
        None,
    );
    let output = json!({
        "success": true,
        "attachmentId": "att-1",
        "filename": "photo.jpg",
        "mediaType": "image/jpeg",
        "sizeBytes": 5,
        "category": "image",
        "note": "Image \"photo.jpg\" is attached to this tool result.",
    });
    let text = |text: &str| serde_json::to_value(ToolResultOutput::text(text)).unwrap();

    let mut pdf = output.clone();
    pdf["category"] = json!("pdf");
    pdf["note"] = json!("Attached \"photo.jpg\" to the conversation.");
    assert_eq!(
        model_output(&tools, "call-1", pdf).await,
        text("Attached \"photo.jpg\" to the conversation.")
    );
    assert_eq!(
        model_output(
            &tools,
            "call-1",
            json!({ "success": false, "error": "Attachment not found." })
        )
        .await,
        text("Attachment not found.")
    );
    let mut filtered = output.clone();
    filtered["category"] = json!("[redacted]");
    assert_eq!(
        model_output(&tools, "call-1", filtered.clone()).await,
        text(&filtered.to_string())
    );
    assert_eq!(
        model_output(&tools, "call-1", json!("[redacted]")).await,
        text("[redacted]")
    );
}

#[tokio::test]
#[serial_test::serial]
async fn a_rewritten_pdf_is_attached_again() {
    let _db = crate::db::testing::test_db();
    let (dir, files) = workspace(&[("brief.pdf", b"%PDF-1.4 first")]);
    let (ctx, registered) = pdf_ctx();
    let ctx = ViewFileContext {
        workspace: files.workspace.clone(),
        ..ctx
    };

    view_success(view(path("brief.pdf"), ctx.clone()).await);
    std::fs::write(dir.path().join("brief.pdf"), b"%PDF-1.4 second").unwrap();
    let rewritten = view_success(view(path("brief.pdf"), ctx.clone()).await);
    assert!(rewritten.note.starts_with("Attached"), "{}", rewritten.note);
    let unchanged = view_success(view(path("brief.pdf"), ctx.clone()).await);
    assert!(
        unchanged.note.contains("already attached"),
        "{}",
        unchanged.note
    );
    assert_eq!(registered.lock().len(), 2);
}

#[tokio::test]
#[serial_test::serial]
async fn a_path_is_read_after_a_write_to_it_in_the_same_step() {
    let _db = crate::db::testing::test_db();
    let (dir, files) = workspace(&[("chart.png", b"not yet a picture")]);
    let pending = create_pending_file_writes();
    let full_path = format!("{}/chart.png", files.workspace);
    pending.register(Some("write-1"), "shell_write_file", Some(&full_path));
    pending.announce(Some("view-1"), VIEW_FILE_TOOL_NAME);
    let ctx = ViewFileContext {
        pending_writes: Some(pending.clone()),
        tool_call_id: Some("view-1".to_string()),
        ..files
    };

    let viewing = tokio::spawn(view(path("chart.png"), ctx));
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let png = [PNG_HEADER.as_slice(), b"pixels"].concat();
    std::fs::write(dir.path().join("chart.png"), &png).unwrap();
    pending.settle(Some("write-1"));

    let shown = view_success(viewing.await.unwrap());
    assert_eq!(shown.media_type, "image/png");
    assert_eq!(shown.size_bytes, png.len() as i64);
}
