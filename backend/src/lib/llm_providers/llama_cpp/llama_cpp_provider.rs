//! llama.cpp (`llama-server`) provider — local or self-hosted GGUF inference.
//!
//! `llama-server` serves the Anthropic Messages API at `/v1/messages`, so this
//! provider points the Anthropic SDK at `LLAMA_CPP_BASE_URL` (default
//! `http://127.0.0.1:8080/v1`). Model ids pass through unchanged: single-model
//! servers ignore the model field, and router-mode servers route by id.
//!
//! Auth: `LLAMA_CPP_API_KEY` is optional (`--api-key` on `llama-server`). When
//! unset, a decoy key goes to the Anthropic SDK so it never falls back to
//! `ANTHROPIC_API_KEY` from the process environment.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures::FutureExt;
use serde_json::{Value, json};

use crate::ai::providers::anthropic::{AnthropicProviderSettings, create_anthropic};
use crate::ai::{LanguageModel, with_llm_cache};
use crate::config::{CONFIG, Config};
use crate::lib::context_window::set_discovered_context_window;
use crate::lib::llm_providers::llm_provider::{
    CacheTtl, ClassificationSamplingParams, LlmProvider, NO_CACHE_POINT, provider_options,
};
use crate::lib::log_redaction::err_json;
use crate::lib::model_catalog::MIN_PLAUSIBLE_CONTEXT;
use crate::{log_debug, log_info, log_warn};

/// How long startup probes wait for `llama-server`.
const PROBE_TIMEOUT_MS: u64 = 10_000;
/// How many served model ids a startup warning names.
const LISTED_MODELS: usize = 50;
/// Decoy credential sent to the Anthropic SDK when `LLAMA_CPP_API_KEY` is unset,
/// preventing fallback to `ANTHROPIC_API_KEY`.
const DECOY_API_KEY: &str = "no-key";
/// Default model id used for single-model `llama-server` instances.
const DEFAULT_MODEL_ID: &str = "default";

static PROBE_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("the llama-server probe client builds")
});

/// Configured `LLAMA_CPP_API_KEY`, if non-empty.
fn configured_api_key(config: &Config) -> Option<String> {
    config
        .llama_cpp_api_key
        .clone()
        .filter(|key| !key.is_empty())
}

/// Key handed to the Anthropic SDK: `LLAMA_CPP_API_KEY`, else a decoy so the
/// SDK never reads `ANTHROPIC_API_KEY` from the environment.
fn sdk_api_key(config: &Config) -> String {
    configured_api_key(config).unwrap_or_else(|| DECOY_API_KEY.to_string())
}

pub fn create_llama_cpp_provider(base_url: &str) -> LlmProvider {
    create_llama_cpp_provider_for(&CONFIG, base_url)
}

fn create_llama_cpp_provider_for(config: &Config, base_url: &str) -> LlmProvider {
    log_info!(
        json!({ "routing": "direct" }),
        "Creating llama.cpp provider"
    );

    let anthropic = Arc::new(create_anthropic(AnthropicProviderSettings {
        api_key: Some(sdk_api_key(config)),
        base_url: Some(base_url.to_string()),
        ..Default::default()
    }));

    let mut provider = LlmProvider::new(
        Arc::new(
            move |model_id: &str| -> anyhow::Result<Arc<dyn LanguageModel>> {
                Ok(with_llm_cache(anthropic.language_model(model_id)))
            },
        ),
        // llama-server reuses the KV cache per slot automatically; Anthropic
        // cache_control breakpoints are unnecessary.
        Arc::new(|_model_id: &str, _ttl: Option<CacheTtl>| NO_CACHE_POINT),
    );
    // Forced tool use works across local GGUF models regardless of whether the
    // model name looks like Claude.
    provider.structured_output_options = Some(provider_options(
        json!({ "anthropic": { "structuredOutputMode": "jsonTool" } }),
    ));
    // Omit gate temperature so the server's configured sampling settings apply.
    provider.classification_sampling_params = Some(ClassificationSamplingParams::default());

    let probe_base_url = base_url.to_string();
    let probe_key = configured_api_key(config);
    let checks = configured_models(config);
    provider.startup_check = Some(Arc::new(move || {
        probe_server(probe_base_url.clone(), probe_key.clone(), checks.clone()).boxed()
    }));
    provider
}

/// Configured model variables checked at startup.
fn configured_models(config: &Config) -> Vec<(&'static str, String)> {
    vec![
        ("LLAMA_CPP_MODEL_ID", config.llama_cpp_model_id.clone()),
        (
            "LLAMA_CPP_CLASSIFICATION_MODEL_ID",
            config.llama_cpp_classification_model_id.clone(),
        ),
    ]
}

/// Strip the trailing `/v1` segment from `base_url` to build root endpoints such
/// as `/props`.
fn server_root(base_url: &str) -> &str {
    let trimmed = base_url.trim_end_matches('/');
    trimmed.strip_suffix("/v1").unwrap_or(trimmed)
}

/// Probe `llama-server` once at startup: check served models and discover the
/// active per-slot context window (`n_ctx`) from `/props`.
async fn probe_server(
    base_url: String,
    api_key: Option<String>,
    checks: Vec<(&'static str, String)>,
) {
    match read_served_models(&base_url, api_key.as_deref()).await {
        Ok(served) => {
            for (fields, message) in unserved_model_warnings(&served, &checks) {
                log_warn!(fields, "{}", message);
            }
        }
        Err(err) => {
            log_warn!(
                json!({ "err": err_json(&err) }),
                "[Startup] could not read the llama-server model list; verify LLAMA_CPP_BASE_URL and that llama-server is running"
            );
            return;
        }
    }

    match read_server_context_window(&base_url, api_key.as_deref()).await {
        Ok(Some(n_ctx)) => {
            set_discovered_context_window(Some(n_ctx));
            log_info!(
                json!({ "contextWindowTokens": n_ctx }),
                "[Startup] discovered llama-server context window"
            );
        }
        Ok(None) => {}
        Err(err) => {
            log_debug!(
                json!({ "err": err_json(&err) }),
                "[Startup] could not read llama-server /props; set CONTEXT_WINDOW_TOKENS to enable the context indicator"
            );
        }
    }
}

/// `GET {base_url}/models`: the ids of the models `llama-server` serves.
async fn read_served_models(base_url: &str, api_key: Option<&str>) -> anyhow::Result<Vec<String>> {
    let mut req = PROBE_CLIENT
        .get(format!("{base_url}/models"))
        .timeout(Duration::from_millis(PROBE_TIMEOUT_MS));
    if let Some(key) = api_key {
        req = req.header("x-api-key", key);
    }
    let response = req.send().await?;
    if !response.status().is_success() {
        anyhow::bail!("GET /models answered {}", response.status().as_u16());
    }
    let body: Value = response.json().await?;
    let data = body
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("GET /models response has no data array"))?;
    Ok(data
        .iter()
        .filter_map(|model| model.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect())
}

/// `GET {root}/props`: read `default_generation_settings.n_ctx` (the per-slot
/// context window), or `None` when absent or below `MIN_PLAUSIBLE_CONTEXT`.
async fn read_server_context_window(
    base_url: &str,
    api_key: Option<&str>,
) -> anyhow::Result<Option<i64>> {
    let root = server_root(base_url);
    let mut req = PROBE_CLIENT
        .get(format!("{root}/props"))
        .timeout(Duration::from_millis(PROBE_TIMEOUT_MS));
    if let Some(key) = api_key {
        req = req.header("x-api-key", key);
    }
    let response = req.send().await?;
    if !response.status().is_success() {
        anyhow::bail!("GET /props answered {}", response.status().as_u16());
    }
    let body: Value = response.json().await?;
    let n_ctx = body
        .get("default_generation_settings")
        .and_then(|s| s.get("n_ctx"))
        .and_then(Value::as_i64)
        .filter(|&n| n >= MIN_PLAUSIBLE_CONTEXT);
    Ok(n_ctx)
}

/// Warning fields and messages for configured models `llama-server` does not
/// serve. A single-model server ignores the model field, so the `"default"`
/// placeholder stays quiet when exactly one model is loaded.
fn unserved_model_warnings(
    served: &[String],
    checks: &[(&'static str, String)],
) -> Vec<(Value, String)> {
    checks
        .iter()
        .filter(|(_, model)| {
            if served.len() == 1 && model == DEFAULT_MODEL_ID {
                return false;
            }
            !served.contains(model)
        })
        .map(|(variable, model)| {
            (
                json!({
                    "variable": variable,
                    "model": model,
                    "served": &served[..served.len().min(LISTED_MODELS)],
                    "servedCount": served.len(),
                }),
                format!(
                    "[Startup] llama-server does not serve {model}; set {variable} to one of the models it serves"
                ),
            )
        })
        .collect()
}

/// Settings `llama-cpp` still needs. Always empty because `LLAMA_CPP_BASE_URL`
/// defaults to `http://127.0.0.1:8080/v1` and `LLAMA_CPP_API_KEY` is optional.
pub fn missing_llama_cpp_settings() -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{GenerateTextOptions, Prompt, generate_text};
    use crate::config::test_config;
    use crate::lib::llm_providers::llm_provider::provider_options_json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const LOCAL: &str = "http://127.0.0.1:8080/v1";

    #[test]
    fn sends_requests_over_anthropic_messages_with_optional_key() {
        let with_key = test_config(&[("LLAMA_CPP_API_KEY", "local-secret")]);
        assert_eq!(sdk_api_key(&with_key), "local-secret");

        let without_key = test_config(&[("ANTHROPIC_API_KEY", "sk-ant-do-not-leak")]);
        assert_eq!(sdk_api_key(&without_key), DECOY_API_KEY);
        assert_eq!(configured_api_key(&without_key), None);

        let provider = create_llama_cpp_provider_for(&without_key, LOCAL);
        let model = provider.model("qwen3-32b").unwrap();
        assert_eq!(model.provider(), "anthropic.messages");
        assert_eq!(model.model_id(), "qwen3-32b");
    }

    #[test]
    fn declares_no_cache_point_json_tool_and_empty_gate_sampling() {
        let provider = create_llama_cpp_provider_for(&test_config(&[]), LOCAL);
        assert!(provider.cache_point("default", None).is_empty());
        assert_eq!(
            provider_options_json(provider.structured_output_options.as_ref().unwrap()),
            json!({ "anthropic": { "structuredOutputMode": "jsonTool" } })
        );
        assert_eq!(
            serde_json::to_value(provider.classification_sampling_params.unwrap()).unwrap(),
            json!({})
        );
        assert!(provider.startup_check.is_some());
    }

    #[test]
    fn requires_no_settings_because_endpoint_has_a_default_and_key_is_optional() {
        assert!(missing_llama_cpp_settings().is_empty());
    }

    #[test]
    fn derives_server_root_by_stripping_trailing_v1() {
        assert_eq!(
            server_root("http://127.0.0.1:8080/v1"),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            server_root("http://127.0.0.1:8080/v1/"),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            server_root("http://127.0.0.1:8080/prefix/v1"),
            "http://127.0.0.1:8080/prefix"
        );
    }

    async fn serve_once(
        status: &str,
        body: &'static str,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!(
            "http://127.0.0.1:{}/v1",
            listener.local_addr().unwrap().port()
        );
        let status = status.to_string();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut buf = [0u8; 4096];
            let header_end = loop {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break raw.len();
                }
                raw.extend_from_slice(&buf[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            };
            let head = String::from_utf8_lossy(&raw[..header_end]).to_string();
            let content_length: usize = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().ok())
                        .flatten()
                })
                .unwrap_or(0);
            while raw.len() < header_end + content_length {
                let n = socket.read(&mut buf).await.unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&raw).to_string()
        });
        (base_url, handle)
    }

    #[tokio::test]
    async fn reads_served_models_without_and_with_an_api_key() {
        let (base_url, server) = serve_once(
            "200 OK",
            r#"{"object":"list","data":[{"id":"qwen3-32b.gguf","object":"model"}]}"#,
        )
        .await;
        let served = read_served_models(&base_url, None).await.unwrap();
        assert_eq!(served, ["qwen3-32b.gguf"]);
        let raw = server.await.unwrap();
        assert!(raw.starts_with("GET /v1/models HTTP/1.1"), "{raw}");
        assert!(!raw.to_lowercase().contains("\r\nx-api-key:"), "{raw}");

        let (base_url, server) = serve_once(
            "200 OK",
            r#"{"object":"list","data":[{"id":"qwen3-32b.gguf","object":"model"}]}"#,
        )
        .await;
        let served = read_served_models(&base_url, Some("secret")).await.unwrap();
        assert_eq!(served, ["qwen3-32b.gguf"]);
        let raw = server.await.unwrap();
        assert!(
            raw.to_lowercase().contains("\r\nx-api-key: secret\r\n"),
            "{raw}"
        );
    }

    #[tokio::test]
    async fn reads_context_window_from_props() {
        let (base_url, server) = serve_once(
            "200 OK",
            r#"{"default_generation_settings":{"n_ctx":32768},"total_slots":1}"#,
        )
        .await;
        let n_ctx = read_server_context_window(&base_url, None).await.unwrap();
        assert_eq!(n_ctx, Some(32768));
        let raw = server.await.unwrap();
        assert!(raw.starts_with("GET /props HTTP/1.1"), "{raw}");
    }

    #[tokio::test]
    async fn ignores_implausibly_small_props_context_window() {
        let (base_url, _server) =
            serve_once("200 OK", r#"{"default_generation_settings":{"n_ctx":256}}"#).await;
        assert_eq!(
            read_server_context_window(&base_url, None).await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn parses_a_llama_server_anthropic_messages_response() {
        // Observed llama-server `to_json_anthropic()` payload: thinking block
        // with empty signature, text block, and cache_read_input_tokens.
        let (base_url, server) = serve_once(
            "200 OK",
            r#"{"id":"msg_1","type":"message","role":"assistant","content":[{"type":"thinking","thinking":"step 1","signature":""},{"type":"text","text":"pong"}],"model":"qwen3-32b","stop_reason":"end_turn","stop_sequence":null,"usage":{"cache_read_input_tokens":12,"input_tokens":8,"output_tokens":5}}"#,
        )
        .await;
        let provider = create_llama_cpp_provider_for(&test_config(&[]), &base_url);
        let mut options = GenerateTextOptions::new(provider.model("default").unwrap());
        options.prompt = Some(Prompt::Text("ping".into()));
        options.max_retries = Some(0);
        let result = generate_text(options).await.unwrap();
        assert_eq!(result.text(), "pong");
        assert_eq!(
            result.usage().input_token_details.cache_read_tokens,
            Some(12)
        );
        assert_eq!(result.usage().input_token_details.no_cache_tokens, Some(8));
        assert_eq!(result.usage().output_tokens, Some(5));

        let raw = server.await.unwrap();
        assert!(raw.starts_with("POST /v1/messages HTTP/1.1"), "{raw}");
        assert!(
            raw.to_lowercase().contains("\r\nx-api-key: no-key\r\n"),
            "{raw}"
        );
    }

    fn served(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    fn checks(chat: &str, classification: &str) -> Vec<(&'static str, String)> {
        vec![
            ("LLAMA_CPP_MODEL_ID", chat.to_string()),
            (
                "LLAMA_CPP_CLASSIFICATION_MODEL_ID",
                classification.to_string(),
            ),
        ]
    }

    #[test]
    fn is_quiet_for_default_model_on_a_single_model_server() {
        let served = served(&["qwen3-32b-q4_k_m.gguf"]);
        assert!(unserved_model_warnings(&served, &checks("default", "default")).is_empty());
    }

    #[test]
    fn warns_when_an_explicit_model_differs_from_the_loaded_model() {
        let served = served(&["qwen3-32b-q4_k_m.gguf"]);
        let warnings = unserved_model_warnings(&served, &checks("other-model", "default"));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0["variable"], "LLAMA_CPP_MODEL_ID");
        assert_eq!(warnings[0].0["model"], "other-model");
    }

    #[test]
    fn warns_in_router_mode_when_default_is_not_among_served_models() {
        let served = served(&["qwen3-32b", "qwen3-4b"]);
        let warnings = unserved_model_warnings(&served, &checks("default", "qwen3-4b"));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0["variable"], "LLAMA_CPP_MODEL_ID");
        assert_eq!(warnings[0].0["servedCount"], 2);
    }

    #[test]
    fn names_at_most_50_served_models_with_the_full_count() {
        let ids: Vec<String> = (0..80).map(|i| format!("model-{i}")).collect();
        let warnings = unserved_model_warnings(&ids, &checks("missing", "missing"));
        assert_eq!(warnings[0].0["served"], json!(ids[..50]));
        assert_eq!(warnings[0].0["servedCount"], 80);
    }
}
