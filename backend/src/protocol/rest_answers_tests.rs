//! Records the answer of each REST route that a client reads, in `fixtures/rest-answers.json`. The web, terminal and
//! Mac clients' tests decode that file, so a changed answer shows in each client in the same pull request.
//!
//! `RECORD_REST_ANSWERS=1 cargo test rest_answers` writes the file again.

use std::path::Path;

use diesel::prelude::*;
use serde_json::{Map, Value, json};

use crate::db::models::{
    MessageRole, MessageTrigger, NewAgentWorkspace, NewConversationMessage, NewConversationThread,
    NewGoal, NewLlmCall, NewWebhookRun,
};
use crate::db::schema::{
    agent_workspaces, conversation_messages, conversation_threads, goals, llm_calls, webhook_runs,
};
use crate::support::http::testing::call;

const AGENT: &str = "7f0c1a52-1111-4a6b-9c1d-000000000001";
const OWNER: &str = "7f0c1a52-1111-4a6b-9c1d-000000000002";
const THREAD: &str = "7f0c1a52-1111-4a6b-9c1d-000000000003";
const GOAL: &str = "7f0c1a52-1111-4a6b-9c1d-000000000004";
const RUN: &str = "7f0c1a52-1111-4a6b-9c1d-000000000005";
const QUESTION: &str = "7f0c1a52-1111-4a6b-9c1d-000000000006";
const REPLY: &str = "7f0c1a52-1111-4a6b-9c1d-000000000007";
const RECORDING: &str = "src/protocol/fixtures/rest-answers.json";

async fn answer(method: &str, uri: &str, body: Option<Value>) -> Value {
    let response = call(crate::server::api_routes(), method, uri, body).await;
    assert!(
        response.status < 300,
        "{method} {uri} answered {}: {}",
        response.status,
        response.text()
    );
    response.json()
}

/// A conversation with a tool call and a cost, a goal and a webhook run: what the list routes answer from.
fn seed() {
    crate::db::run_sync(|conn| {
        let mut agent = NewAgentWorkspace::new(OWNER, "# Soul", "# User", "# Memory", "# Heartbeat", "");
        agent.id = AGENT.into();
        agent.name = "Ada".into();
        diesel::insert_into(agent_workspaces::table).values(&agent).execute(conn)?;

        let mut thread = NewConversationThread::new(AGENT, OWNER);
        thread.id = THREAD.into();
        thread.title = Some("State of the build".into());
        diesel::insert_into(conversation_threads::table).values(&thread).execute(conn)?;

        let mut question = NewConversationMessage::new(THREAD, MessageRole::User, "How is the build?", MessageTrigger::UserInput);
        question.id = QUESTION.into();
        let mut reply = NewConversationMessage::new(THREAD, MessageRole::Agent, "It is green.", MessageTrigger::UserInput);
        reply.id = REPLY.into();
        reply.created_at = (question.created_at.0 + chrono::Duration::seconds(4)).into();
        reply.tool_calls = Some(json!([{
            "id": "call-1", "tool": "shell_exec", "input": "{\"command\":\"npm test\"}", "output": "412 passed",
            "success": true, "timestamp": "2026-01-05T09:00:00.000Z"
        }]));
        let mut call = NewLlmCall::new(AGENT, "chat", "example.large-model");
        call.thread_id = Some(THREAD.into());
        call.request_id = Some(question.id.clone());
        call.total_tokens = 5_320;
        call.input_tokens = 5_200;
        call.output_tokens = 120;
        call.cache_read_tokens = 4_000;
        call.no_cache_tokens = 1_200;
        call.cost_micro_usd = Some(12_500);
        call.cost_source = Some("priced".into());
        for message in [question, reply] {
            diesel::insert_into(conversation_messages::table).values(&message).execute(conn)?;
        }
        diesel::insert_into(llm_calls::table).values(&call).execute(conn)?;

        let mut goal = NewGoal::new(AGENT, OWNER, THREAD, "Get the build green", 50, "websocket");
        goal.id = GOAL.into();
        goal.status = "paused".into();
        diesel::insert_into(goals::table).values(&goal).execute(conn)?;

        let mut run = NewWebhookRun::new(RUN, AGENT, "deploys", "push", "failed");
        run.error = Some("The run stopped.".into());
        run.finished_at = Some(chrono::Utc::now());
        diesel::insert_into(webhook_runs::table).values(&run).execute(conn)?;
        // The process has one database, and the voice tests that run beside this one record their model calls in it.
        diesel::sql_query(
            "CREATE TRIGGER only_these_calls BEFORE INSERT ON llm_calls BEGIN SELECT RAISE(IGNORE); END",
        )
        .execute(conn)?;
        Ok(())
    })
    .expect("seed the database");
}

/// Every answer, under the request as a client writes it.
async fn answers() -> Map<String, Value> {
    let who = format!("agentId={AGENT}&userId={OWNER}");
    let range = "from=2000-01-01T00:00:00.000Z&to=2100-01-01T00:00:00.000Z";
    let mut answers = Map::new();
    let task = json!({ "name": "Morning brief", "schedule": "0 9 * * 1-5", "instruction": "Tell me what needs my attention." });
    let webhook = json!({ "name": "deploys", "description": "Deploys", "events": "push", "prompt": "Say what was deployed.", "authType": "none" });
    let steps: Vec<(&str, &str, String, Option<Value>)> = vec![
        ("me", "GET", "/agents/me".into(), None),
        ("details", "GET", "/agents/details".into(), None),
        (
            "threads",
            "GET",
            format!("/agents/threads?{who}&limit=50&threadSource=DATABASE"),
            None,
        ),
        (
            "thread",
            "GET",
            format!("/agents/threads/{THREAD}?{who}&limit=50"),
            None,
        ),
        ("terminalThreads", "GET", "/threads".into(), None),
        (
            "terminalMessages",
            "GET",
            format!("/messages?limit=50&threadId={THREAD}"),
            None,
        ),
        (
            "latestThread",
            "POST",
            "/agents/threads/get-or-create-latest".into(),
            Some(json!({ "agentId": AGENT, "userId": OWNER })),
        ),
        (
            "createThread",
            "POST",
            "/agents/threads".into(),
            Some(json!({ "agentId": AGENT, "userId": OWNER })),
        ),
        (
            "threadContext",
            "GET",
            format!("/agents/threads/{THREAD}/context"),
            None,
        ),
        (
            "threadGoal",
            "GET",
            format!("/agents/threads/{THREAD}/goal"),
            None,
        ),
        ("goals", "GET", "/agents/goals".into(), None),
        ("provider", "GET", "/agents/llm-provider".into(), None),
        ("model", "GET", "/agents/model".into(), None),
        (
            "heartbeatModel",
            "GET",
            "/agents/heartbeat-model".into(),
            None,
        ),
        ("cronModel", "GET", "/agents/cron-model".into(), None),
        (
            "modelSelection",
            "GET",
            "/agents/model-selection".into(),
            None,
        ),
        (
            "saveDocument",
            "PATCH",
            "/agents/documents/soulMd".into(),
            Some(json!({ "content": "# Soul\n\nBe brief.", "reason": "Shorter" })),
        ),
        (
            "documentHistory",
            "GET",
            "/agents/documents/soulMd/revisions".into(),
            None,
        ),
        (
            "heartbeatStatus",
            "GET",
            "/agents/heartbeat/status".into(),
            None,
        ),
        (
            "heartbeatDelivery",
            "GET",
            "/agents/heartbeat/delivery".into(),
            None,
        ),
        (
            "telemetryNotice",
            "GET",
            "/agents/telemetry/notice".into(),
            None,
        ),
        ("feedback", "GET", "/agents/feedback".into(), None),
        ("updateStatus", "GET", "/agents/update/status".into(), None),
        ("codingAgents", "GET", "/agents/coding-agents".into(), None),
        (
            "chatGptStatus",
            "GET",
            "/agents/chatgpt-auth/status".into(),
            None,
        ),
        (
            "createTask",
            "POST",
            "/agents/cron-tasks".into(),
            Some(task),
        ),
        ("tasks", "GET", "/agents/cron-tasks".into(), None),
        (
            "webhookReceiver",
            "GET",
            "/agents/webhooks/receiver".into(),
            None,
        ),
        (
            "createWebhook",
            "POST",
            "/agents/webhook-subscriptions".into(),
            Some(webhook),
        ),
        (
            "webhooks",
            "GET",
            "/agents/webhook-subscriptions".into(),
            None,
        ),
        (
            "slackWorkspaces",
            "GET",
            "/agents/slack/workspaces".into(),
            None,
        ),
        ("slackLink", "GET", "/agents/slack-link-status".into(), None),
        (
            "slackChannels",
            "GET",
            "/agents/slack-channel-mappings".into(),
            None,
        ),
        (
            "teamsWorkspaces",
            "GET",
            "/agents/teams/workspaces".into(),
            None,
        ),
        ("teamsLink", "GET", "/agents/teams-link-status".into(), None),
        (
            "teamsChannels",
            "GET",
            "/agents/teams-channel-mappings".into(),
            None,
        ),
        ("skills", "GET", "/agents/skills".into(), None),
        ("plugins", "GET", "/agents/plugins".into(), None),
        ("extensions", "GET", "/agents/extensions".into(), None),
        (
            "extensionCommands",
            "GET",
            "/agents/extensions/commands".into(),
            None,
        ),
        ("computers", "GET", "/agents/computers".into(), None),
        (
            "usage",
            "GET",
            "/agents/activity/llm-usage?hours=24".into(),
            None,
        ),
        (
            "toolCalls",
            "GET",
            "/agents/activity/tool-calls?limit=50".into(),
            None,
        ),
        (
            "webhookRuns",
            "GET",
            "/agents/activity/webhook-runs?limit=50".into(),
            None,
        ),
        (
            "webhookRun",
            "GET",
            format!("/agents/activity/webhook-runs/{RUN}"),
            None,
        ),
        ("spending", "GET", format!("/agents/spending?{range}"), None),
        (
            "spendingPeriods",
            "GET",
            "/agents/spending/periods?period=day&count=3".into(),
            None,
        ),
        (
            "spendingThreads",
            "GET",
            format!("/agents/spending/threads?{range}&limit=25&offset=0"),
            None,
        ),
        (
            "spendingThread",
            "GET",
            format!("/agents/spending/threads/{THREAD}"),
            None,
        ),
    ];
    for (name, method, uri, body) in steps {
        answers.insert(name.into(), answer(method, &uri, body).await);
    }
    let revision = answers["documentHistory"]["revisions"][0]["id"]
        .as_str()
        .expect("a revision")
        .to_string();
    answers.insert(
        "documentRevision".into(),
        answer(
            "GET",
            &format!("/agents/documents/soulMd/revisions/{revision}"),
            None,
        )
        .await,
    );
    // The name of the machine that records.
    answers["me"]["hostName"] = json!("example-host");
    // The answer depends on the AWS credentials of that machine.
    assert!(answers["provider"]["missingSettings"].is_array());
    answers["provider"]["missingSettings"] = json!(["AWS_BEARER_TOKEN_BEDROCK"]);
    // So does this one, on the command-line tools that it has.
    for agent in answers["codingAgents"]["agents"]
        .as_array_mut()
        .expect("the agents")
    {
        assert!(agent["available"].is_boolean());
        agent["available"] = json!(false);
    }
    answers
}

/// Gives the runtime a data folder with one skill and one plugin, in place of the person's own.
struct DataFolder {
    _folder: tempfile::TempDir,
    previous: Vec<(&'static str, Option<String>)>,
}

impl DataFolder {
    fn new() -> Self {
        let folder = tempfile::tempdir().expect("a folder");
        let write = |path: &str, text: &str| {
            let file = folder.path().join(path);
            std::fs::create_dir_all(file.parent().expect("a parent")).expect("a folder");
            std::fs::write(file, text).expect("a file");
        };
        write(
            "skills/release-notes/SKILL.md",
            "---\nname: release-notes\ndescription: Writes the notes of a release.\n---\nWrite them.\n",
        );
        write("plugins/example-plugin/plugin.json", PLUGIN);
        let previous = ["PRISM_DATA_DIR", "PRISM_SKILLS_DIR", "PRISM_PLUGINS_DIR"]
            .map(|key| (key, std::env::var(key).ok()))
            .to_vec();
        // SAFETY: the tests that touch the environment run serially.
        unsafe {
            std::env::set_var("PRISM_DATA_DIR", folder.path());
            std::env::remove_var("PRISM_SKILLS_DIR");
            std::env::remove_var("PRISM_PLUGINS_DIR");
        }
        forget_catalogs();
        DataFolder {
            _folder: folder,
            previous,
        }
    }
}

impl Drop for DataFolder {
    fn drop(&mut self) {
        for (key, value) in &self.previous {
            // SAFETY: the tests that touch the environment run serially.
            unsafe {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
        forget_catalogs();
    }
}

/// The catalogs trust their last look at the disk for a moment, which can be another test's folder.
fn forget_catalogs() {
    crate::services::plugin_catalog_service::PLUGIN_CATALOG_SERVICE.invalidate();
    crate::services::skill_catalog_service::SKILL_CATALOG_SERVICE.invalidate();
}

const PLUGIN: &str = r#"{
  "$schema": "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json",
  "name": "example-plugin", "version": "1.0.0", "description": "An example."
}"#;

/// What a client depends on: the fields, their types, and the words that are not of this run or this machine.
fn contract(value: &Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .map(|(name, value)| (name.clone(), contract(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(contract).collect()),
        Value::Number(_) => json!("a number"),
        Value::String(text) if uuid::Uuid::parse_str(text).is_ok() => json!("an id"),
        Value::String(text) if chrono::DateTime::parse_from_rfc3339(text).is_ok() => {
            json!("a time")
        }
        Value::String(text) if chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok() => {
            json!("a day")
        }
        other => other.clone(),
    }
}

#[tokio::test]
#[serial_test::serial]
async fn rest_answers_are_as_recorded() {
    let _folder = DataFolder::new();
    let _db = crate::db::testing::test_db();
    seed();
    crate::config::CONFIG.set_agent_id(Some(AGENT.into()));
    crate::config::CONFIG.set_owner_user_id(OWNER.into());
    let ours = answers().await;
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(RECORDING);
    if std::env::var("RECORD_REST_ANSWERS").is_ok() {
        let text = serde_json::to_string_pretty(&Value::Object(ours)).expect("JSON");
        std::fs::write(&file, text + "\n").expect("write the recording");
        return;
    }
    let recorded: Map<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(&file).expect("the recording"))
            .expect("JSON");
    assert_eq!(
        recorded.keys().collect::<Vec<_>>(),
        ours.keys().collect::<Vec<_>>()
    );
    for (name, answer) in &ours {
        assert_eq!(
            contract(answer),
            contract(&recorded[name]),
            "The answer of `{name}` changed. Record it again with RECORD_REST_ANSWERS=1, then make the web, terminal and Mac clients read it."
        );
    }
}
