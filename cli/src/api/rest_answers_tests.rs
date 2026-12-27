//! Reads the REST answers that the backend's tests recorded, with the terminal UI's own client.

use std::collections::HashMap;

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::ApiClient;

const ANSWERS: &str = include_str!("../../../backend/src/protocol/fixtures/rest-answers.json");
const THREAD: &str = "7f0c1a52-1111-4a6b-9c1d-000000000003";

/// A runtime that answers each path with its recorded answer.
async fn runtime(routes: &[(&str, &str)]) -> ApiClient {
    let answers: Value = serde_json::from_str(ANSWERS).unwrap();
    let routes: HashMap<String, String> = routes
        .iter()
        .map(|(path, name)| (path.to_string(), answers[name].to_string()))
        .collect();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let mut head = vec![0; 16 * 1024];
            let size = tcp.read(&mut head).await.unwrap_or(0);
            let head = String::from_utf8_lossy(&head[..size]).into_owned();
            let target = head.split(' ').nth(1).unwrap_or_default();
            let path = target.split('?').next().unwrap_or_default();
            let (status, body) = match routes.get(path) {
                Some(body) => ("200 OK", body.as_str()),
                None => ("404 Not Found", "{}"),
            };
            let answer = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            tcp.write_all(answer.as_bytes()).await.ok();
        }
    });
    ApiClient::new(&url)
}

#[tokio::test]
async fn reads_the_agent_and_its_settings() {
    let api = runtime(&[
        ("/agents/details", "details"),
        ("/agents/model", "model"),
        ("/agents/llm-provider", "provider"),
        ("/agents/model-selection", "modelSelection"),
        ("/agents/heartbeat/status", "heartbeatStatus"),
        ("/agents/update/status", "updateStatus"),
        ("/agents/me", "me"),
    ])
    .await;
    let details = api.get_details().await.unwrap();
    assert_eq!(details.name, "Ada");
    assert_eq!(details.doc("soulMd"), "# Soul");
    assert_eq!(details.timezone, "UTC");
    assert!(details.heartbeat_interval_ms > 0.0);
    assert!(api.get_model().await.unwrap().is_some());
    assert_eq!(api.get_llm_provider().await.unwrap().provider, "bedrock");
    let selection = api.get_model_selection().await.unwrap();
    assert_eq!(selection.effective_mode, "fixed");
    assert_eq!(selection.tiers.len(), 3);
    assert!(!api.get_heartbeat_status().await.unwrap().is_running);
    assert!(api.update_status().await.unwrap().reason.is_some());
    assert!(api.runtime_info().await.is_some());
}

#[tokio::test]
async fn reads_conversations_and_goals() {
    let context = format!("/agents/threads/{THREAD}/context");
    let goal = format!("/agents/threads/{THREAD}/goal");
    let api = runtime(&[
        ("/threads", "terminalThreads"),
        ("/messages", "terminalMessages"),
        (&context, "threadContext"),
        (&goal, "threadGoal"),
        ("/agents/goals", "goals"),
    ])
    .await;
    let threads = api.list_threads(None).await.unwrap();
    assert_eq!(threads[0].id, THREAD);
    assert_eq!(threads[0].title.as_deref(), Some("State of the build"));
    assert_eq!(api.load_history(THREAD, 50).await.unwrap().len(), 2);
    let context = api.thread_context(THREAD).await.unwrap();
    assert!(
        context
            .categories
            .iter()
            .any(|part| part.id == "tools" && part.tokens > 0)
    );
    let goal = api.get_thread_goal(THREAD).await.unwrap().unwrap();
    assert_eq!(
        (goal.objective.as_str(), goal.status.as_str()),
        ("Get the build green", "paused")
    );
    assert_eq!(goal.max_turns, 50.0);
    assert_eq!(api.list_goals().await.unwrap().len(), 1);
}

#[tokio::test]
async fn reads_tasks_webhooks_and_what_is_installed() {
    let api = runtime(&[
        ("/agents/cron-tasks", "tasks"),
        ("/agents/webhook-subscriptions", "webhooks"),
        ("/agents/slack-channel-mappings", "slackChannels"),
        ("/agents/skills", "skills"),
        ("/agents/plugins", "plugins"),
        ("/agents/coding-agents", "codingAgents"),
        ("/agents/extensions", "extensions"),
        ("/agents/extensions/commands", "extensionCommands"),
    ])
    .await;
    let task = &api.list_cron_tasks().await.unwrap()[0];
    assert_eq!(
        (task.name.as_str(), task.schedule.as_str()),
        ("Morning brief", "0 9 * * 1-5")
    );
    assert!(task.recurring && task.is_active && task.next_run_at.is_some());
    let webhook = &api.list_webhook_subscriptions().await.unwrap()[0];
    assert_eq!(
        (webhook.name.as_str(), webhook.deliver_to.as_str()),
        ("deploys", "all")
    );
    assert!(webhook.is_active);
    assert!(api.list_slack_channels().await.unwrap().is_empty());
    assert_eq!(api.list_skills(None).await.unwrap()[0].source, "global");
    assert_eq!(api.list_plugins().await.unwrap()[0].id, "example-plugin");
    assert_eq!(api.coding_agents().await.unwrap().len(), 2);
    assert!(api.list_extensions().await.unwrap().is_empty());
    assert!(api.list_extension_commands().await.unwrap().is_empty());
}
