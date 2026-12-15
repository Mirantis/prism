//! OpenCode provider: an OpenCode Go subscription or an OpenCode Console
//! pay-as-you-go workspace, on one Console API key.
//!
//! Console serves every model on the OpenAI Responses API, so the provider object
//! comes from `openai_compatible`. What is OpenCode's own lives here:
//!
//!  - **The endpoint.** `CONFIG.opencode_endpoint` is `{root}/openai/v1`, where the
//!    root is `OPENCODE_BASE_URL` or Go's `https://opencode.ai/inference/go`. Direct
//!    only: no gateway mount serves OpenCode.
//!  - **The client's identity.** OpenCode Go asks a client to name itself and to
//!    send `x-opencode-session` with one stable value per conversation, which also
//!    routes the request to its prompt cache. `opencode_fetch` sets both on every
//!    request, after the SDK has built the headers.
//!  - **The model check.** Model ids are whatever the Console model list serves, so
//!    the startup check reads that list, records the context window of each model on
//!    it, and names the list when a configured id is not on it.
//!
//! Auth: `OPENCODE_API_KEY`, sent as a bearer header, read verbatim so it may be a
//! `__nexus_cred:<uuid>__` sentinel the proxy rewrites on the wire.

use std::sync::Arc;
use std::time::Duration;

use futures::FutureExt;
use serde_json::{Value, json};

use crate::ai::providers::openai::api::{FetchFunction, FetchRequest, default_fetch};
use crate::config::{CONFIG, Config};
use crate::lib::context_window::set_discovered_context_window;
use crate::lib::llm_providers::llm_provider::LlmProvider;
use crate::lib::llm_providers::openai_compatible::{
    OpenAiCompatibleOptions, create_open_ai_compatible_provider,
};
use crate::lib::llm_providers::served_models::{
    PROBE_TIMEOUT_MS, probe_client, served_model_entries, unserved_model_warnings,
};
use crate::lib::log_redaction::err_json;
use crate::lib::spend_context::{SpendContext, current_spend_context};
use crate::{log_info, log_warn};

const VENDOR_LABEL: &str = "OpenCode";

pub fn create_opencode_provider(base_url: &str) -> LlmProvider {
    create_opencode_provider_for(&CONFIG, base_url, default_fetch())
}

fn create_opencode_provider_for(
    config: &Config,
    base_url: &str,
    inner: FetchFunction,
) -> LlmProvider {
    log_info!(json!({ "routing": "direct" }), "Creating OpenCode provider");
    let user_agent = opencode_user_agent(&config.app_version);
    let mut provider = create_open_ai_compatible_provider(OpenAiCompatibleOptions {
        api_key: Some(opencode_api_key(config)),
        base_url: Some(base_url.to_string()),
        fetch: Some(opencode_fetch(inner, true, user_agent.clone())),
        headers: None,
        middleware: Vec::new(),
    });
    let models_url = config.opencode_models_url.clone();
    let checks = configured_models(config);
    provider.startup_check = Some(Arc::new(move || {
        check_models(models_url.clone(), user_agent.clone(), checks.clone()).boxed()
    }));
    provider
}

/// The key the SDK sends. Never `None`: given none, the SDK sends
/// `OPENAI_API_KEY`, another vendor's credential, to OpenCode.
pub(crate) fn opencode_api_key(config: &Config) -> String {
    config.opencode_api_key.clone().unwrap_or_default()
}

/// `Prism-Agent/<version>`, or `Prism-Agent` when the build has no version.
pub(crate) fn opencode_user_agent(app_version: &str) -> String {
    if app_version.is_empty() {
        "Prism-Agent".to_string()
    } else {
        format!("Prism-Agent/{app_version}")
    }
}

/// Sends each request through `inner` with `user_agent` and, when `with_session`,
/// the OpenCode session of the work the request belongs to. The SDK lowercases
/// header names before `fetch`, so each insert replaces the SDK's value.
pub(crate) fn opencode_fetch(
    inner: FetchFunction,
    with_session: bool,
    user_agent: String,
) -> FetchFunction {
    Arc::new(move |mut request: FetchRequest| {
        request
            .headers
            .insert("user-agent".to_string(), user_agent.clone());
        if with_session {
            request.headers.insert(
                "x-opencode-session".to_string(),
                opencode_session(
                    CONFIG.agent_id().as_deref(),
                    current_spend_context().as_ref(),
                ),
            );
        }
        inner(request)
    })
}

/// `ses_` and the conversation the work runs in. Work outside a conversation gets
/// `ses_<agent>_` and the scheduled task, goal or webhook that started it, else the
/// kind of work, else `runtime`, so the value is stable per agent and differs
/// between agents. Only ASCII letters, digits and `_` are kept, so a UUID gives 32
/// hex digits.
fn opencode_session(agent_id: Option<&str>, context: Option<&SpendContext>) -> String {
    let thread = context.and_then(|context| context.thread_id.clone());
    let key = thread.unwrap_or_else(|| {
        let source = context.and_then(|context| context.source.as_ref());
        let purpose = source
            .and_then(|source| source.id.clone())
            .or_else(|| source.map(|source| source.kind.as_str().to_string()))
            .unwrap_or_else(|| "runtime".to_string());
        format!("{}_{purpose}", agent_id.unwrap_or_default())
    });
    let key: String = key
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    format!("ses_{key}")
}

/// The configured model ids the startup check confirms, by variable name.
fn configured_models(config: &Config) -> Vec<(&'static str, String)> {
    vec![
        ("OPENCODE_MODEL_ID", config.opencode_model_id.clone()),
        (
            "OPENCODE_CLASSIFICATION_MODEL_ID",
            config.opencode_classification_model_id.clone(),
        ),
    ]
}

/// Record the context window of each model OpenCode serves, then warn when a
/// configured model is not one of them, naming the ones it does. The list needs
/// no key.
async fn check_models(models_url: String, user_agent: String, checks: Vec<(&'static str, String)>) {
    let request = probe_client()
        .get(&models_url)
        .timeout(Duration::from_millis(PROBE_TIMEOUT_MS))
        .header("user-agent", user_agent);
    let entries = match served_model_entries(request).await {
        Ok(entries) => entries,
        Err(err) => {
            log_warn!(
                json!({ "err": err_json(&err) }),
                "[Startup] could not read the OpenCode model list; the configured models are unchecked"
            );
            return;
        }
    };
    let served = record_context_windows(&entries);
    for (fields, message) in unserved_model_warnings(&served, &checks, VENDOR_LABEL, |_, _| false) {
        log_warn!(fields, "{}", message);
    }
}

/// Records each listed model's `limit.context`, and returns the listed ids. The
/// bundled catalog lists few of OpenCode's models, so their windows come from here.
fn record_context_windows(entries: &[Value]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| {
            let id = entry.get("id").and_then(Value::as_str)?;
            let context = entry.pointer("/limit/context").and_then(Value::as_i64);
            set_discovered_context_window(id, context);
            Some(id.to_string())
        })
        .collect()
}

/// The settings OpenCode still needs, by variable name; empty when it can serve
/// requests.
pub fn missing_opencode_settings() -> Vec<String> {
    missing_opencode_settings_in(&CONFIG)
}

fn missing_opencode_settings_in(config: &Config) -> Vec<String> {
    if opencode_api_key(config).is_empty() {
        vec!["OPENCODE_API_KEY".to_string()]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use parking_lot::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;
    use crate::ai::provider::Headers;
    use crate::ai::providers::openai::api::FetchResponse;
    use crate::ai::{GenerateTextOptions, Prompt, generate_text};
    use crate::config::test_config;
    use crate::lib::context_window::discovered_context_window;
    use crate::lib::spend_context::{SpendSource, SpendSourceKind, with_spend_context};

    const GO: &str = "https://opencode.ai/inference/go/openai/v1";
    const KEY: (&str, &str) = ("OPENCODE_API_KEY", "oc_sk_test");
    const THREAD_A: &str = "0b9c6f1e-2d4a-4c1b-9e7f-3a5d8c2b1f00";
    const THREAD_B: &str = "7e1d2c3b-4a5f-4e6d-8c9b-0a1f2e3d4c5b";

    /// A fetch that records each request's headers and answers 400.
    fn recording() -> (FetchFunction, Arc<Mutex<Vec<Headers>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let sink = sent.clone();
        let fetch: FetchFunction = Arc::new(move |request| {
            sink.lock().push(request.headers);
            let response = FetchResponse {
                status: 400,
                status_text: "Bad Request".to_string(),
                headers: Default::default(),
                body: Bytes::from_static(b"{}"),
            };
            Box::pin(async move { Ok(response) })
        });
        (fetch, sent)
    }

    async fn chat(provider: &LlmProvider) {
        let mut options = GenerateTextOptions::new(provider.model("kimi-k3").unwrap());
        options.prompt = Some(Prompt::Text("hi".into()));
        options.max_retries = Some(0);
        assert!(generate_text(options).await.is_err());
    }

    fn turn(thread_id: &str) -> SpendContext {
        SpendContext {
            request_id: "message-1".into(),
            thread_id: Some(thread_id.into()),
            source: Some(SpendSource::of(SpendSourceKind::Chat)),
        }
    }

    #[tokio::test]
    async fn every_chat_request_names_its_conversation_and_prism() {
        let (fetch, sent) = recording();
        let config = test_config(&[KEY, ("SERVICE_VERSION", "v2026.12.14")]);
        let provider = create_opencode_provider_for(&config, GO, fetch);
        with_spend_context(turn(THREAD_A), async {
            chat(&provider).await;
            chat(&provider).await;
        })
        .await;
        with_spend_context(turn(THREAD_B), chat(&provider)).await;

        let sent = sent.lock();
        let sessions: Vec<&str> = sent
            .iter()
            .map(|headers| headers["x-opencode-session"].as_str())
            .collect();
        assert_eq!(
            sessions,
            [
                "ses_0b9c6f1e2d4a4c1b9e7f3a5d8c2b1f00",
                "ses_0b9c6f1e2d4a4c1b9e7f3a5d8c2b1f00",
                "ses_7e1d2c3b4a5f4e6d8c9b0a1f2e3d4c5b",
            ]
        );
        for headers in sent.iter() {
            assert_eq!(headers["user-agent"], "Prism-Agent/v2026.12.14");
            assert_eq!(headers["authorization"], "Bearer oc_sk_test");
        }
    }

    #[test]
    fn work_without_a_conversation_has_a_session_per_purpose_and_agent() {
        let agent = Some("0b6e2a4c-0000-4000-8000-00000000000a");
        assert_eq!(
            opencode_session(agent, None),
            "ses_0b6e2a4c00004000800000000000000a_runtime"
        );
        let heartbeat = SpendContext {
            request_id: "run-1".into(),
            thread_id: None,
            source: Some(SpendSource::of(SpendSourceKind::Heartbeat)),
        };
        assert_eq!(
            opencode_session(agent, Some(&heartbeat)),
            "ses_0b6e2a4c00004000800000000000000a_heartbeat"
        );
        assert_ne!(
            opencode_session(
                Some("1c7f3b5d-0000-4000-8000-00000000000b"),
                Some(&heartbeat)
            ),
            opencode_session(agent, Some(&heartbeat))
        );
        let cron = SpendContext {
            source: Some(SpendSource {
                kind: SpendSourceKind::Cron,
                id: Some("5f0c1d2e-0000-4000-8000-000000000001".into()),
            }),
            ..heartbeat
        };
        assert_eq!(
            opencode_session(agent, Some(&cron)),
            "ses_0b6e2a4c00004000800000000000000a_5f0c1d2e000040008000000000000001"
        );
    }

    #[tokio::test]
    async fn a_request_without_the_session_still_names_prism() {
        let (fetch, sent) = recording();
        let fetch = opencode_fetch(fetch, false, opencode_user_agent(""));
        let request = FetchRequest {
            url: format!("{GO}/embeddings"),
            headers: Headers::from([(
                "user-agent".to_string(),
                "ai/7.0.137 ai-sdk-provider-utils/5.0.65".to_string(),
            )]),
            body: "{}".to_string(),
        };
        with_spend_context(turn(THREAD_A), fetch(request))
            .await
            .unwrap();
        let sent = sent.lock();
        assert_eq!(sent[0]["user-agent"], "Prism-Agent");
        assert!(!sent[0].contains_key("x-opencode-session"));
    }

    #[test]
    fn an_unset_key_is_never_left_to_the_sdks_openai_fallback() {
        assert_eq!(opencode_api_key(&test_config(&[])), "");
        assert_eq!(opencode_api_key(&test_config(&[KEY])), "oc_sk_test");
    }

    #[test]
    fn declares_the_model_check() {
        let provider = create_opencode_provider_for(&test_config(&[KEY]), GO, default_fetch());
        assert!(provider.startup_check.is_some());
    }

    /// Serves one request with `body`, and returns the base URL and the request's head.
    async fn serve_once(body: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let root = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).await.unwrap();
                head.push(byte[0]);
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&head).to_string()
        });
        (root, handle)
    }

    #[tokio::test]
    async fn the_model_check_reads_the_list_as_prism_without_the_key() {
        let (root, server) =
            serve_once(r#"{"object":"list","data":[{"id":"kimi-k3"},{"id":"gpt-6-luna"}]}"#).await;
        let config = test_config(&[KEY, ("OPENCODE_BASE_URL", root.as_str())]);
        check_models(
            config.opencode_models_url.clone(),
            opencode_user_agent("v2026.12.14"),
            configured_models(&config),
        )
        .await;
        let head = server.await.unwrap().to_lowercase();
        assert!(head.starts_with("get /v1/models http/1.1"), "{head}");
        assert!(
            head.contains("\r\nuser-agent: prism-agent/v2026.12.14\r\n"),
            "{head}"
        );
        assert!(!head.contains("oc_sk_test"), "{head}");
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn the_model_check_records_the_window_of_each_listed_model() {
        let (root, server) = serve_once(
            r#"{"object":"list","data":[{"id":"oc-test-windowed","limit":{"context":1048576,"output":1048576}},{"id":"oc-test-bare"}]}"#,
        )
        .await;
        let config = test_config(&[KEY, ("OPENCODE_BASE_URL", root.as_str())]);
        check_models(
            config.opencode_models_url.clone(),
            opencode_user_agent(""),
            configured_models(&config),
        )
        .await;
        server.await.unwrap();
        assert_eq!(
            discovered_context_window("oc-test-windowed"),
            Some(1_048_576)
        );
        assert_eq!(discovered_context_window("oc-test-bare"), None);
        set_discovered_context_window("oc-test-windowed", None);
    }

    #[test]
    fn names_the_variable_and_the_served_models_for_an_unserved_id() {
        let served = vec!["kimi-k3".to_string(), "glm-5.4".to_string()];
        let checks = configured_models(&test_config(&[KEY]));
        let warnings = unserved_model_warnings(&served, &checks, VENDOR_LABEL, |_, _| false);
        assert_eq!(
            warnings,
            [(
                json!({
                    "variable": "OPENCODE_CLASSIFICATION_MODEL_ID",
                    "model": "gpt-6-luna",
                    "served": ["kimi-k3", "glm-5.4"],
                    "servedCount": 2,
                }),
                "[Startup] OpenCode does not serve gpt-6-luna; set OPENCODE_CLASSIFICATION_MODEL_ID to one of the models it serves".to_string(),
            )]
        );
    }

    #[test]
    fn needs_only_the_key() {
        assert!(missing_opencode_settings_in(&test_config(&[KEY])).is_empty());
        assert_eq!(
            missing_opencode_settings_in(&test_config(&[])),
            ["OPENCODE_API_KEY"]
        );
    }
}
