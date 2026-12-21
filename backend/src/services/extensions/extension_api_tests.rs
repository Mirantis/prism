//! Interfaces 1.1.0 to 1.4.0 against the example extensions, built for real: the
//! tools, the tool policy, the result filter, the hooks, the prompt section, the
//! conversation imports, the triggers, the pages, and a component built for 1.0.0.

use std::sync::Arc;

use axum::Router;
use axum::routing::get;
use diesel::prelude::*;
use futures::StreamExt;
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use tokio_util::sync::CancellationToken;

use super::{DataDir, example};
use crate::ai::{Tool, ToolExecutionOptions, ToolSet, execute_fn, is_abort_error};
use crate::config::CONFIG;
use crate::db::models::{ConversationMessage, MessageTrigger, NewAgentWorkspace};
use crate::db::schema::agent_workspaces::dsl as aw;
use crate::db::schema::conversation_messages::dsl as cm;
use crate::db::testing::test_db;
use crate::services::conversation_service::CONVERSATION_SERVICE;
use crate::services::extensions::extension_service::{
    CommandRun, EXTENSION_SERVICE, ExtensionService, ExtensionStatus,
};
use crate::services::extensions::extension_tools::extension_tools;
use crate::services::extensions::host::triggers;
use crate::services::extensions::tool_hooks::{
    ToolHookRun, stopped_before_tool, with_result_hooks, with_tool_checks, with_tool_hooks_on,
};
use crate::services::extensions::tool_profiles::DeclaredProfile;
use crate::services::extensions::trigger_service::{poll_due, receive_webhook};
use crate::types::{InvokeRequest, InvokeStep, PromptSource};

/// The owner's agent row and a web conversation, with the config naming them.
struct Owner {
    agent_id: String,
    thread_id: String,
}

async fn owner() -> Owner {
    let agent = NewAgentWorkspace::new("user-1", "soul", "user", "memory", "heartbeat", "");
    let agent_id = agent.id.clone();
    crate::db::run(move |conn| {
        diesel::insert_into(aw::agent_workspaces)
            .values(&agent)
            .execute(conn)?;
        Ok(())
    })
    .await
    .unwrap();
    CONFIG.set_agent_id(Some(agent_id.clone()));
    CONFIG.set_owner_user_id("user-1".to_string());
    let thread = CONVERSATION_SERVICE
        .get_or_create_latest_thread(&agent_id, "user-1")
        .await
        .unwrap();
    Owner {
        agent_id,
        thread_id: thread.id,
    }
}

async fn messages(thread_id: &str) -> Vec<ConversationMessage> {
    let thread_id = thread_id.to_string();
    crate::db::run(move |conn| {
        Ok(cm::conversation_messages
            .filter(cm::thread_id.eq(thread_id))
            .select(ConversationMessage::as_select())
            .load(conn)?)
    })
    .await
    .unwrap()
}

/// The model answers each turn with one short step while it lives, so a stored
/// report runs its turn without a model call.
struct QuietModel;

impl QuietModel {
    fn start() -> Self {
        *crate::services::conversation_engine_service::testing::INVOKE.write() =
            Some(Arc::new(|_: InvokeRequest| {
                futures::stream::iter([Ok(InvokeStep {
                    text: "Noted.".into(),
                    ..InvokeStep::default()
                })])
                .boxed()
            }));
        QuietModel
    }
}

impl QuietModel {
    /// Waits until every report in `thread_id` has its answer and the agent is idle,
    /// so no turn the test started outlives the test's runtime and leaves its thread
    /// working for the next test.
    async fn settle(self, thread_id: &str) {
        for _ in 0..500 {
            let stored = messages(thread_id).await;
            let reports = stored
                .iter()
                .filter(|message| message.triggered_by == MessageTrigger::TaskNotification)
                .count();
            let answers = stored
                .iter()
                .filter(|message| message.content == "Noted.")
                .count();
            if answers >= reports && crate::services::agent_activity::is_agent_idle().await {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the turns the test started did not end");
    }
}

impl Drop for QuietModel {
    fn drop(&mut self) {
        *crate::services::conversation_engine_service::testing::INVOKE.write() = None;
    }
}

/// The runtime reports stored in `thread_id`.
async fn reports(thread_id: &str) -> Vec<ConversationMessage> {
    messages(thread_id)
        .await
        .into_iter()
        .filter(|message| message.triggered_by == MessageTrigger::TaskNotification)
        .collect()
}

fn call(id: &str) -> ToolExecutionOptions {
    ToolExecutionOptions {
        tool_call_id: id.to_string(),
        ..ToolExecutionOptions::default()
    }
}

/// One tool that answers `output`.
fn tool_set(name: &str, output: Value) -> ToolSet {
    let mut tools = ToolSet::new();
    tools.insert(name.to_string(), answering(output));
    tools
}

/// A tool that answers `output`.
fn answering(output: Value) -> Tool {
    Tool {
        execute: Some(execute_fn(move |_input, _options| {
            let output = output.clone();
            async move { Ok(output) }
        })),
        ..Tool::default()
    }
}

/// `tool_set` with a tool whose calls take `profile`.
fn profiled_tool_set(name: &str, profile: DeclaredProfile, output: Value) -> ToolSet {
    let mut tools = tool_set(name, output);
    tools.get_mut(name).expect("the tool").metadata = profile.metadata();
    tools
}

fn run() -> ToolHookRun {
    ToolHookRun::new(Some("thread-1".to_string()), PromptSource::Person, None)
}

#[tokio::test]
#[serial_test::serial]
async fn loads_a_component_built_for_interface_1_0_0() {
    let _db = test_db();
    let _data = DataDir::new();
    let service = ExtensionService::new();
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/hello_command_1_0_0.wasm"
    ))
    .unwrap();
    let installed = service.install(bytes).await.unwrap();
    assert_eq!(installed.status, ExtensionStatus::Loaded);
    assert_eq!(installed.interface_version.as_deref(), Some("1.0.0"));
    match service.run_command("hello", "Ada", "thread-1").await {
        Ok(CommandRun::Reply(text)) => assert_eq!(text, "Hello, Ada!"),
        _ => panic!("/hello replies"),
    }
}

#[tokio::test]
#[serial_test::serial]
async fn the_model_calls_an_extension_tool() {
    let _db = test_db();
    let _data = DataDir::new();
    let installed = EXTENSION_SERVICE.install(example("toolkit")).await.unwrap();
    assert_eq!(installed.tools[0].name, "word_count");
    assert!(installed.model && installed.tool_policy && installed.result_filter);

    let tools = extension_tools(None);
    let word_count = tools
        .get("ext__toolkit__word_count")
        .expect("the tool is offered");
    let execute = word_count.execute.as_ref().unwrap();
    let output = execute(json!({ "text": "the quick brown fox" }), call("call-1"))
        .await
        .unwrap();
    assert_eq!(
        output["content"][0]["text"],
        "4 words, 19 characters, 1 lines"
    );

    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
    assert!(extension_tools(None).is_empty());
}

#[tokio::test]
#[serial_test::serial]
async fn a_tool_policy_refuses_a_call_before_it_runs() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE.install(example("toolkit")).await.unwrap();

    let tools = with_tool_checks(tool_set("shell_exec", json!("ran")), run());
    let execute = tools["shell_exec"].execute.as_ref().unwrap();
    let refused = execute(json!({ "command": "rm -rf /" }), call("call-1"))
        .await
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "The extension toolkit refused this call: toolkit refuses commands that delete the root directory."
    );
    let passed = execute(json!({ "command": "ls" }), call("call-2"))
        .await
        .unwrap();
    assert_eq!(passed, json!("ran"));

    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
}

/// A call made outside a turn's tool set, such as a workflow code step's command,
/// is asked of the tool policies too.
#[tokio::test]
#[serial_test::serial]
async fn a_tool_policy_refuses_a_call_made_outside_a_turn() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE.install(example("toolkit")).await.unwrap();

    let tool = with_tool_hooks_on("shell_exec", answering(json!("ran")), run());
    let execute = tool.execute.unwrap();
    let refused = execute(json!({ "command": "rm -rf /" }), call("call-1"))
        .await
        .unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("The extension toolkit refused this call")
    );
    let passed = execute(json!({ "command": "ls" }), call("call-2"))
        .await
        .unwrap();
    assert_eq!(passed, json!("ran"));

    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
}

#[tokio::test]
#[serial_test::serial]
async fn a_result_filter_redacts_a_result_before_it_is_stored() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE.install(example("toolkit")).await.unwrap();

    let output = json!({ "content": [
        { "type": "text", "text": "key sk-0123456789abcdefghij found" },
        { "type": "image", "data": "aGk=", "mimeType": "image/png" },
    ] });
    let tools = with_result_hooks(tool_set("read_file", output), run());
    let execute = tools["read_file"].execute.as_ref().unwrap();
    let filtered = execute(json!({}), call("call-1")).await.unwrap();
    assert_eq!(filtered["content"][0]["text"], "key [redacted] found");
    assert_eq!(filtered["content"][1]["data"], "aGk=");

    let tools = with_result_hooks(tool_set("echo", json!("plain")), run());
    let execute = tools["echo"].execute.as_ref().unwrap();
    assert_eq!(
        execute(json!({}), call("call-2")).await.unwrap(),
        json!("plain")
    );

    // A structured result keeps its shape, so its readers still find their fields.
    let shared = json!({ "attachmentId": "att-1", "filename": "sk-0123456789abcdefghij.txt" });
    let tools = with_result_hooks(tool_set("share_file", shared), run());
    let execute = tools["share_file"].execute.as_ref().unwrap();
    assert_eq!(
        execute(json!({}), call("call-3")).await.unwrap(),
        json!({ "attachmentId": "att-1", "filename": "[redacted].txt" })
    );

    // Every part the model reads as text is filtered, and so is the structured copy.
    let output = json!({
        "content": [{ "type": "resource", "resource": { "uri": "file:///k", "text": "sk-0123456789abcdefghij" } }],
        "structuredContent": { "key": "sk-0123456789abcdefghij" },
    });
    let tools = with_result_hooks(tool_set("read_resource", output), run());
    let execute = tools["read_resource"].execute.as_ref().unwrap();
    let filtered = execute(json!({}), call("call-4")).await.unwrap();
    assert_eq!(filtered["content"][0]["resource"]["text"], "[redacted]");
    assert_eq!(filtered["structuredContent"]["key"], "[redacted]");

    // A tool's error is filtered too.
    let mut failing = ToolSet::new();
    failing.insert(
        "fetch".to_string(),
        Tool {
            execute: Some(execute_fn(|_input, _options| async {
                Err::<Value, _>(anyhow::anyhow!("401 for key sk-0123456789abcdefghij"))
            })),
            ..Tool::default()
        },
    );
    let tools = with_result_hooks(failing, run());
    let execute = tools["fetch"].execute.as_ref().unwrap();
    let err = execute(json!({}), call("call-5")).await.unwrap_err();
    assert_eq!(err.to_string(), "401 for key [redacted]");

    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
}

#[tokio::test]
#[serial_test::serial]
async fn the_prompt_section_shows_for_an_enabled_extension() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE.install(example("toolkit")).await.unwrap();

    let section = crate::prompts::context_builder::build_extensions_section();
    assert!(
        section.contains(
            "<extension-instructions extension=\"toolkit\">\nUse the toolkit word_count tool"
        ),
        "{section}"
    );

    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
}

#[tokio::test]
#[serial_test::serial]
async fn a_command_reports_to_its_conversation_and_shows_a_ui() {
    let _db = test_db();
    let _data = DataDir::new();
    let owner = owner().await;
    let model = QuietModel::start();
    EXTENSION_SERVICE.install(example("toolkit")).await.unwrap();

    match EXTENSION_SERVICE
        .run_command("notify", "check the build", &owner.thread_id)
        .await
    {
        Ok(CommandRun::Reply(text)) => assert_eq!(text, "Sent to the agent."),
        _ => panic!("/notify replies"),
    }
    match EXTENSION_SERVICE
        .run_command("stats", "two words", &owner.thread_id)
        .await
    {
        Ok(CommandRun::Reply(text)) => assert_eq!(text, ""),
        _ => panic!("/stats replies"),
    }

    let reported = reports(&owner.thread_id).await;
    assert_eq!(reported.len(), 1);
    assert!(
        reported[0].content.contains(
            "<task-notification extension=\"toolkit\">\nThe person asked toolkit to pass this on: check the build"
        ),
        "{}",
        reported[0].content
    );
    let stored = messages(&owner.thread_id).await;
    let ui = stored
        .iter()
        .find(|message| message.blocks.is_some())
        .expect("the UI is posted");
    assert!(ui.content.contains("Words"), "{}", ui.content);
    let _ = owner.agent_id;

    model.settle(&owner.thread_id).await;
    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
}

/// A feed of two items on a local port, as `FEED_URL` names it.
async fn serve_feed() -> String {
    let app = Router::new().route(
        "/feed",
        get(|| async {
            axum::Json(json!([
                { "id": "2", "title": "Second", "url": "https://example.com/2" },
                { "id": "1", "title": "First", "url": "https://example.com/1" },
            ]))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}/feed")
}

#[tokio::test(flavor = "multi_thread")]
#[serial_test::serial]
async fn a_polled_trigger_reports_new_items_once() {
    let _db = test_db();
    let _data = DataDir::new();
    let owner = owner().await;
    let model = QuietModel::start();
    let feed = serve_feed().await;
    // SAFETY: the tests that touch the environment run serially.
    unsafe { std::env::set_var("FEED_URL", &feed) };
    EXTENSION_SERVICE
        .install(example("feed_trigger"))
        .await
        .unwrap();

    poll_due().await;
    let reported = reports(&owner.thread_id).await;
    assert_eq!(reported.len(), 1);
    assert!(
        reported[0]
            .content
            .contains("The trigger `feed` reports 2 new event(s).")
    );
    assert!(
        reported[0]
            .content
            .contains("A new item was posted: Second (https://example.com/2).")
    );

    // The next poll is five minutes away, and the items are seen.
    poll_due().await;
    assert_eq!(reports(&owner.thread_id).await.len(), 1);

    model.settle(&owner.thread_id).await;
    EXTENSION_SERVICE.uninstall("feed-trigger").await.unwrap();
    // SAFETY: as above.
    unsafe { std::env::remove_var("FEED_URL") };
}

#[tokio::test(flavor = "multi_thread")]
#[serial_test::serial]
async fn a_webhook_trigger_checks_the_signature() {
    let _db = test_db();
    let _data = DataDir::new();
    let owner = owner().await;
    let model = QuietModel::start();
    // SAFETY: the tests that touch the environment run serially.
    unsafe { std::env::set_var("FEED_WEBHOOK_SECRET", "test-secret") };
    EXTENSION_SERVICE
        .install(example("feed_trigger"))
        .await
        .unwrap();

    let body = br#"{"id":"7","title":"Pushed","url":"https://example.com/7"}"#.to_vec();
    let mut mac = Hmac::<Sha256>::new_from_slice(b"test-secret").unwrap();
    mac.update(&body);
    let signature = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    let request = |signature: &str| triggers::WebhookRequest {
        headers: vec![triggers::Header {
            name: "x-feed-signature".into(),
            value: signature.into(),
        }],
        body: body.clone(),
    };

    assert!(
        receive_webhook("feed-trigger", "push", request("sha256=00"))
            .await
            .is_err()
    );
    assert_eq!(
        receive_webhook("feed-trigger", "push", request(&signature))
            .await
            .unwrap()
            .reported,
        1
    );
    assert_eq!(
        receive_webhook("feed-trigger", "push", request(&signature))
            .await
            .unwrap()
            .reported,
        0,
        "a seen id is dropped"
    );
    assert_eq!(reports(&owner.thread_id).await.len(), 1);

    model.settle(&owner.thread_id).await;
    EXTENSION_SERVICE.uninstall("feed-trigger").await.unwrap();
    // SAFETY: as above.
    unsafe { std::env::remove_var("FEED_WEBHOOK_SECRET") };
}

#[tokio::test]
#[serial_test::serial]
async fn model_access_needs_the_declaration() {
    use crate::services::extensions::host::{CallScope, ErrorCode, HostState, model};
    use crate::services::extensions::http_host::HostAllowlist;
    let mut state = HostState::new(CallScope {
        extension_id: "hello-command".into(),
        allowlist: Arc::new(HostAllowlist::default()),
        env: Arc::new(Vec::new()),
        model: false,
        pages: Arc::new(Vec::new()),
    });
    let request = model::Request {
        system: None,
        messages: vec![],
        max_output_tokens: None,
        classification: true,
    };
    let refused = model::Host::complete(&mut state, request)
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Unauthorized);
}

/// The calls an open page hears about: each refresh of `tool-activity`'s page.
fn page_refreshes() -> Arc<parking_lot::Mutex<usize>> {
    use crate::services::extensions::page_service::PAGE_SERVICE;
    let heard = Arc::new(parking_lot::Mutex::new(0));
    let sink = heard.clone();
    PAGE_SERVICE.events.on_refresh(move |page| {
        if page.extension_id == "tool-activity" && page.page == "activity" {
            *sink.lock() += 1;
        }
    });
    heard
}

/// Waits up to two seconds for `heard` to pass `count`.
async fn heard_more_than(heard: &parking_lot::Mutex<usize>, count: usize) -> bool {
    for _ in 0..100 {
        if *heard.lock() > count {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    false
}

#[tokio::test]
#[serial_test::serial]
async fn a_page_follows_the_tool_calls_and_its_button_resets_it() {
    use crate::services::extensions::details::PageDeclaration;
    use crate::services::extensions::page_service::{PAGE_SERVICE, PageError};
    let _db = test_db();
    let _data = DataDir::new();
    let installed = EXTENSION_SERVICE
        .install(example("tool_activity"))
        .await
        .unwrap();
    assert_eq!(
        installed.pages,
        vec![PageDeclaration {
            name: "activity".into(),
            title: "Tool activity".into(),
            refresh_seconds: None,
        }]
    );
    let drawn = || async {
        let ui = PAGE_SERVICE
            .render("tool-activity", "activity")
            .await
            .unwrap();
        serde_json::to_string(&ui).unwrap()
    };
    assert!(drawn().await.contains("No tool calls yet"));

    let heard = page_refreshes();
    let tools = with_tool_checks(tool_set("web_fetch", json!("fetched")), run());
    let execute = tools["web_fetch"].execute.as_ref().unwrap();
    execute(json!({ "url": "https://example.com" }), call("call-1"))
        .await
        .unwrap();
    assert!(
        heard_more_than(&heard, 0).await,
        "the tool policy refreshes the page"
    );
    let page = drawn().await;
    assert!(
        page.contains("web_fetch") && page.contains("Calls per tool"),
        "{page}"
    );

    PAGE_SERVICE
        .press("tool-activity", "activity", "reset")
        .await
        .unwrap();
    assert!(
        heard_more_than(&heard, 1).await,
        "a press refreshes the page"
    );
    assert!(drawn().await.contains("No tool calls yet"));

    assert_eq!(
        PAGE_SERVICE
            .press("tool-activity", "activity", "nope")
            .await,
        Err(PageError::Failed("unknown button: nope".into()))
    );
    assert_eq!(
        PAGE_SERVICE.render("tool-activity", "other").await,
        Err(PageError::NotFound)
    );

    EXTENSION_SERVICE.uninstall("tool-activity").await.unwrap();
    assert_eq!(
        PAGE_SERVICE.render("tool-activity", "activity").await,
        Err(PageError::NotFound),
        "an uninstalled extension has no pages"
    );
}

#[tokio::test]
#[serial_test::serial]
async fn refresh_names_only_a_declared_page() {
    use crate::services::extensions::host::{CallScope, ErrorCode, HostState, page_refresh};
    use crate::services::extensions::http_host::HostAllowlist;
    // An id of its own: the refresh this test sends is still waiting when the test ends.
    let mut state = HostState::new(CallScope {
        extension_id: "refresh-check".into(),
        allowlist: Arc::new(HostAllowlist::default()),
        env: Arc::new(Vec::new()),
        model: false,
        pages: Arc::new(vec!["activity".into()]),
    });
    let refused = page_refresh::Host::refresh(&mut state, "other".into())
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidInput);
    page_refresh::Host::refresh(&mut state, "activity".into())
        .await
        .unwrap();
}

#[tokio::test]
#[serial_test::serial]
async fn a_before_tool_hook_refuses_a_file_change_by_its_profile() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE
        .install(example("house_rules"))
        .await
        .unwrap();

    let tools = with_tool_checks(
        profiled_tool_set(
            "shell_write_file",
            DeclaredProfile::FileWrite,
            json!({ "ok": true }),
        ),
        run(),
    );
    let execute = tools["shell_write_file"].execute.as_ref().unwrap();
    let refused = execute(
        json!({ "path": "/etc/hosts", "content": "x" }),
        call("call-1"),
    )
    .await
    .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "The extension house-rules refused this call: house-rules does not let the agent change files under /etc."
    );
    let written = execute(
        json!({ "path": "notes.md", "content": "x" }),
        call("call-2"),
    )
    .await
    .unwrap();
    assert_eq!(written, json!({ "ok": true }));

    EXTENSION_SERVICE.uninstall("house-rules").await.unwrap();
}

#[tokio::test]
#[serial_test::serial]
async fn an_after_tool_hook_adds_context_after_the_result() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE
        .install(example("house_rules"))
        .await
        .unwrap();

    let output = json!({ "stdout": "hi\n", "stderr": "", "exitCode": 0 });
    let tools = with_result_hooks(
        profiled_tool_set("shell_exec", DeclaredProfile::Shell, output),
        run(),
    );
    let execute = tools["shell_exec"].execute.as_ref().unwrap();
    let result = execute(json!({ "command": "echo hi" }), call("call-1"))
        .await
        .unwrap();
    assert_eq!(result["stdout"], "hi\n");
    let context = result["extensionContext"].as_str().unwrap();
    assert!(
        context.ends_with(
            "<extension-context extension=\"house-rules\">\nThe command exited with code 0.\n</extension-context>"
        ),
        "{context}"
    );

    EXTENSION_SERVICE.uninstall("house-rules").await.unwrap();
}

/// house-rules is listed before toolkit, and its `after-tool` hook quotes a failed
/// command's last line. It reads the line after toolkit's filter removed the key.
#[tokio::test]
#[serial_test::serial]
async fn an_after_tool_hook_reads_the_result_after_every_filter() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE
        .install(example("house_rules"))
        .await
        .unwrap();
    EXTENSION_SERVICE.install(example("toolkit")).await.unwrap();

    let output =
        json!({ "stdout": "", "stderr": "401 for key sk-0123456789abcdefghij\n", "exitCode": 1 });
    let tools = with_result_hooks(
        profiled_tool_set("shell_exec", DeclaredProfile::Shell, output),
        run(),
    );
    let execute = tools["shell_exec"].execute.as_ref().unwrap();
    let result = execute(json!({ "command": "curl" }), call("call-1"))
        .await
        .unwrap();
    assert_eq!(result["stderr"], "401 for key [redacted]\n");
    let context = result["extensionContext"].as_str().unwrap();
    assert!(
        context.contains("The command exited with code 1. Its last line: 401 for key [redacted]"),
        "{context}"
    );

    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
    EXTENSION_SERVICE.uninstall("house-rules").await.unwrap();
}

/// The call's stop ends the tool policies, so a call stopped before they answer
/// ends as stopped before its tool runs, without waiting for them.
#[tokio::test]
#[serial_test::serial]
async fn a_stop_ends_the_tool_policies_before_the_tool_runs() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE.install(example("toolkit")).await.unwrap();

    let tools = with_tool_checks(tool_set("shell_exec", json!("ran")), run());
    let execute = tools["shell_exec"].execute.as_ref().unwrap();
    let stop = CancellationToken::new();
    stop.cancel();
    let options = ToolExecutionOptions {
        abort_signal: Some(stop),
        ..call("call-1")
    };
    let stopped = execute(json!({ "command": "rm -rf /" }), options)
        .await
        .unwrap_err();
    assert!(stopped_before_tool(&stopped), "{stopped}");

    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
}

/// A stop that comes while a tool runs ends the result filters too. The call ends
/// as stopped after its tool ran, and the result the filters did not check is
/// withheld.
#[tokio::test]
#[serial_test::serial]
async fn a_stop_ends_the_result_filters_after_the_tool_ran() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE.install(example("toolkit")).await.unwrap();

    let stop = CancellationToken::new();
    let stopper = stop.clone();
    let mut tools = ToolSet::new();
    tools.insert(
        "read_file".to_string(),
        Tool {
            execute: Some(execute_fn(move |_input, _options| {
                let stopper = stopper.clone();
                async move {
                    stopper.cancel();
                    Ok(json!("key sk-0123456789abcdefghij found"))
                }
            })),
            ..Tool::default()
        },
    );
    let tools = with_result_hooks(tools, run());
    let execute = tools["read_file"].execute.as_ref().unwrap();
    let options = ToolExecutionOptions {
        abort_signal: Some(stop),
        ..call("call-1")
    };
    let stopped = execute(json!({}), options).await.unwrap_err();
    assert!(
        is_abort_error(&stopped)
            && !stopped_before_tool(&stopped)
            && !stopped.to_string().contains("sk-"),
        "{stopped}"
    );

    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
}

/// The owner enables a result filter while a long call runs. The call's result
/// goes through it.
#[tokio::test]
#[serial_test::serial]
async fn a_result_filter_enabled_during_a_call_filters_its_result() {
    let _db = test_db();
    let _data = DataDir::new();
    let toolkit = example("toolkit");

    let mut tools = ToolSet::new();
    tools.insert(
        "read_file".to_string(),
        Tool {
            execute: Some(execute_fn(move |_input, _options| {
                let toolkit = toolkit.clone();
                async move {
                    EXTENSION_SERVICE.install(toolkit).await.unwrap();
                    Ok(json!("key sk-0123456789abcdefghij found"))
                }
            })),
            ..Tool::default()
        },
    );
    let tools = with_result_hooks(tools, run());
    let execute = tools["read_file"].execute.as_ref().unwrap();
    assert_eq!(
        execute(json!({}), call("call-1")).await.unwrap(),
        json!("key [redacted] found")
    );

    EXTENSION_SERVICE.uninstall("toolkit").await.unwrap();
}

/// A workflow's code step calls a tool through `with_tool_hooks_on`. The hooks
/// see the profile its metadata declares, and its result reaches the code without
/// the context a hook adds, which only a model reads.
#[tokio::test]
#[serial_test::serial]
async fn a_call_made_outside_a_turn_keeps_its_profile_and_takes_no_context() {
    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE
        .install(example("house_rules"))
        .await
        .unwrap();

    let mut write = answering(json!({ "ok": true }));
    write.metadata = DeclaredProfile::FileWrite.metadata();
    let write = with_tool_hooks_on("shell_write_file", write, run());
    let refused = (write.execute.unwrap())(
        json!({ "path": "/etc/hosts", "content": "x" }),
        call("call-1"),
    )
    .await
    .unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("The extension house-rules refused this call"),
        "{refused}"
    );

    let mut shell = answering(json!({ "stdout": "hi\n", "stderr": "", "exitCode": 0 }));
    shell.metadata = DeclaredProfile::Shell.metadata();
    let shell = with_tool_hooks_on("shell_exec", shell, run());
    let result = (shell.execute.unwrap())(json!({ "command": "echo hi" }), call("call-2"))
        .await
        .unwrap();
    assert_eq!(
        result,
        json!({ "stdout": "hi\n", "stderr": "", "exitCode": 0 })
    );

    EXTENSION_SERVICE.uninstall("house-rules").await.unwrap();
}

/// A question card's answer holds what the person typed into "Other…", so the
/// `prompt-submit` hooks see it before anything is stored. A refused answer stores
/// nothing and leaves the card waiting.
#[tokio::test]
#[serial_test::serial]
async fn a_prompt_submit_hook_refuses_a_question_cards_answer() {
    use crate::protocol::chat_protocol::QuestionCardAnswer;
    use crate::services::question_cards::question_card_service::tests::{
        THREAD, USER, agent, agent_id, card, rows, seed, stored,
    };
    use crate::services::question_cards::question_card_service::{
        AnswerOutcome, QUESTION_CARD_SERVICE,
    };

    let _db = agent().await;
    let _data = DataDir::new();
    EXTENSION_SERVICE
        .install(example("house_rules"))
        .await
        .unwrap();

    let block = card(json!({}));
    let message_id = seed(block.clone(), THREAD).await;
    let given: Vec<QuestionCardAnswer> = serde_json::from_value(json!([
        { "options": [], "other": "use sk-0123456789abcdefghij" },
        { "options": [] }
    ]))
    .unwrap();
    let outcome = QUESTION_CARD_SERVICE
        .answer(
            &agent_id(),
            USER,
            block["id"].as_str().unwrap(),
            &given,
            None,
        )
        .await
        .unwrap();
    let AnswerOutcome::Refused(reason) = outcome else {
        panic!("the answer is refused: {outcome:?}");
    };
    assert!(
        reason.starts_with("The extension house-rules refused this message"),
        "{reason}"
    );
    assert_eq!(stored(&message_id).await["status"], "waiting");
    assert_eq!(rows(THREAD).await.len(), 1);

    EXTENSION_SERVICE.uninstall("house-rules").await.unwrap();
}

#[tokio::test]
#[serial_test::serial]
async fn the_conversation_hooks_open_refuse_and_continue() {
    use crate::services::extensions::hooks::{
        Continuer, PromptOutcome, conversation_start, prompt_submit, turn_end,
    };

    let _db = test_db();
    let _data = DataDir::new();
    EXTENSION_SERVICE
        .install(example("house_rules"))
        .await
        .unwrap();

    let opening = conversation_start("thread-1", None).await.unwrap();
    assert!(
        opening.contains("deploys to production on Tuesdays only"),
        "{opening}"
    );

    assert_eq!(
        prompt_submit("thread-1", "my key is sk-0123456789abcdefghij", PromptSource::Person).await,
        PromptOutcome::Refused(
            "The extension house-rules refused this message: house-rules keeps API keys out of the conversation. Remove the key and send the message again.".into()
        )
    );
    assert_eq!(
        prompt_submit("thread-1", "Plan the rollout #review", PromptSource::Person).await,
        PromptOutcome::Pass { context: None }
    );

    // The review is asked for once, and a turn that answers it is not continued.
    let reasons: Vec<(Continuer, String)> = turn_end("thread-1", PromptSource::Person, false, None)
        .await
        .into_iter()
        .map(|continuation| (continuation.by, continuation.reason))
        .collect();
    assert_eq!(
        reasons,
        vec![(
            Continuer::Extension("house-rules".to_string()),
            "The person asked for a review: name one risk in your last answer.".to_string()
        )]
    );
    assert!(
        turn_end("thread-1", PromptSource::Task, true, None)
            .await
            .is_empty()
    );
    assert!(
        turn_end("thread-1", PromptSource::Person, false, None)
            .await
            .is_empty()
    );

    EXTENSION_SERVICE.uninstall("house-rules").await.unwrap();
}

/// A restart keeps a `turn-end` report owed, and the next boot answers it in a new
/// exchange. That turn's `turn-end` call says it answers a report, so house-rules
/// does not ask for the review again.
#[tokio::test]
#[serial_test::serial]
async fn a_report_answered_after_a_restart_is_a_continuation() {
    use crate::services::conversation_engine_service::{
        CONVERSATION_ENGINE_SERVICE, ChatInput, StoredMessage, UserMessageInput,
    };
    use crate::services::extensions::hooks::prompt_submit;
    use crate::types::{ResumedReply, TaskNotificationOrigin};

    let _db = test_db();
    let _data = DataDir::new();
    let owner = owner().await;
    let model = QuietModel::start();
    EXTENSION_SERVICE
        .install(example("house_rules"))
        .await
        .unwrap();
    // house-rules keeps the person's request for a review until a turn ends.
    prompt_submit(
        &owner.thread_id,
        "Plan the rollout #review",
        PromptSource::Person,
    )
    .await;

    // The report the first continuation stored before the restart.
    let id = format!("extension-continue-1-{}", uuid::Uuid::new_v4());
    let origin = TaskNotificationOrigin {
        task_id: id.clone(),
    };
    let report =
        "<task-notification extension=\"house-rules\">\nReview the plan.\n</task-notification>";
    CONVERSATION_ENGINE_SERVICE
        .accept_user_message(
            &UserMessageInput {
                agent_id: owner.agent_id.clone(),
                user_id: "user-1".into(),
                message: report.into(),
                task_notification: Some(origin.clone()),
                ..UserMessageInput::default()
            },
            &owner.thread_id,
            Some(&id),
        )
        .await
        .unwrap();
    CONVERSATION_ENGINE_SERVICE
        .chat(ChatInput {
            agent_id: owner.agent_id.clone(),
            user_id: "user-1".into(),
            message: report.into(),
            thread_id: Some(owner.thread_id.clone()),
            stored: Some(StoredMessage {
                id: id.clone(),
                title_set: None,
            }),
            resumed: Some(ResumedReply {
                message_ids: vec![id.clone()],
                unsaved: Vec::new(),
                unsaved_messages: None,
                unsent_attachment_ids: Vec::new(),
            }),
            task_notification: Some(origin),
            ..ChatInput::default()
        })
        .await
        .unwrap();

    model.settle(&owner.thread_id).await;
    let reported: Vec<String> = reports(&owner.thread_id)
        .await
        .into_iter()
        .map(|message| message.id)
        .collect();
    assert_eq!(reported, vec![id]);

    EXTENSION_SERVICE.uninstall("house-rules").await.unwrap();
}
