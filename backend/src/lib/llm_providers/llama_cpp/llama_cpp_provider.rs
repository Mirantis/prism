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

use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::FutureExt;
use indexmap::IndexSet;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use url::Url;

use crate::ai::providers::anthropic::{AnthropicProviderSettings, create_anthropic};
use crate::ai::{
    LanguageModel, LanguageModelMiddleware, LanguageModelV4CallOptions,
    LanguageModelV4GenerateResult, WrapLanguageModelOptions, with_llm_cache, wrap_language_model,
};
use crate::config::{CONFIG, Config};
use crate::lib::context_window::{discovered_context_window, set_discovered_context_window};
use crate::lib::llm_providers::llm_provider::{
    ANTHROPIC_THINKING_OFF, CacheTtl, ClassificationSamplingParams, LlmProvider, NO_CACHE_POINT,
    provider_options,
};
use crate::lib::llm_providers::served_models::{
    PROBE_TIMEOUT_MS, probe_client, read_served_models, unserved_model_warnings,
};
use crate::lib::log_redaction::err_json;
use crate::lib::model_catalog::MIN_PLAUSIBLE_CONTEXT;
use crate::{log_info, log_warn};

/// How long an on-demand `/props` probe waits after a successful turn.
const LAZY_PROBE_TIMEOUT_MS: u64 = 2_000;
/// Minimum interval between failed on-demand `/props` attempts for one model.
const PROPS_RETRY_COOLDOWN: Duration = Duration::from_secs(60);
/// Decoy credential sent to the Anthropic SDK when `LLAMA_CPP_API_KEY` is unset,
/// preventing fallback to `ANTHROPIC_API_KEY`.
const DECOY_API_KEY: &str = "no-key";
/// Default model id used for single-model `llama-server` instances.
const DEFAULT_MODEL_ID: &str = "default";
const VENDOR_LABEL: &str = "llama-server";

/// Earliest instant to retry on-demand `/props` discovery after a failed attempt,
/// keyed by `(base_url, model_id)`.
static PROPS_RETRY_AFTER: LazyLock<Mutex<HashMap<(String, String), Instant>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Endpoints whose startup `/models` probe saw exactly one served model, mapped
/// to that model's id so request-time `/props` discovery can probe it and fall
/// back to bare `/props` regardless of the configured `LLAMA_CPP_MODEL_ID`.
static SINGLE_MODEL_ENDPOINTS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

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

/// Translate `thinking: { type: "disabled" }` into the controls `llama-server`'s
/// `/v1/messages` converter enforces: `output_config.effort = "none"` (mapped to
/// `reasoning_effort = "none"`, disabling chat-template thinking) and
/// `extra_params.reasoning_budget_tokens = 0` (capping reasoning tokens at zero).
/// Requests that do not disable thinking pass through unchanged.
fn translate_disabled_thinking(mut args: Value, _betas: &IndexSet<String>) -> Value {
    let Some(obj) = args.as_object_mut() else {
        return args;
    };
    let is_disabled = obj
        .get("thinking")
        .and_then(|t| t.get("type"))
        .and_then(Value::as_str)
        == Some("disabled");
    if !is_disabled {
        return args;
    }
    obj.remove("thinking");
    let output_config = obj
        .entry("output_config")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(config) = output_config.as_object_mut() {
        config.insert("effort".to_string(), Value::String("none".to_string()));
    }
    let extra_params = obj
        .entry("extra_params")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(extra) = extra_params.as_object_mut() {
        extra.insert("reasoning_budget_tokens".to_string(), json!(0));
    }
    args
}

/// Discovers the model's context window from `/props` after a successful call
/// when startup discovery has not populated it yet (for example when
/// `llama-server` finished loading after Prism booted, or when a per-agent
/// override selects another model).
struct DiscoverContextWindow {
    base_url: String,
    api_key: Option<String>,
    model_id: String,
}

#[async_trait]
impl LanguageModelMiddleware for DiscoverContextWindow {
    async fn wrap_generate(
        &self,
        params: LanguageModelV4CallOptions,
        model: &Arc<dyn LanguageModel>,
    ) -> anyhow::Result<LanguageModelV4GenerateResult> {
        let result = model.do_generate(params).await?;
        if CONFIG.context_window_tokens.is_none()
            && discovered_context_window(&self.model_id).is_none()
        {
            let key = (self.base_url.clone(), self.model_id.clone());
            let should_probe = {
                let now = Instant::now();
                let mut map = PROPS_RETRY_AFTER.lock();
                match map.get(&key) {
                    Some(&until) if now < until => false,
                    _ => {
                        map.insert(key.clone(), now + PROPS_RETRY_COOLDOWN);
                        true
                    }
                }
            };
            if should_probe {
                let single_model = SINGLE_MODEL_ENDPOINTS.lock().get(&self.base_url).cloned();
                let response_model = result
                    .response
                    .as_ref()
                    .and_then(|r| r.model_id.as_deref())
                    .filter(|m| !m.is_empty());
                let query_model = single_model
                    .as_deref()
                    .or(response_model)
                    .or(Some(self.model_id.as_str()));
                // Allow bare `/props` fallback when the server is known to serve
                // a single model (either from startup `/models` or because it
                // ignored the requested model id in its response) or when using
                // the single-model `default` placeholder before startup probed.
                let allow_bare_fallback = single_model.is_some()
                    || self.model_id == DEFAULT_MODEL_ID
                    || response_model.is_some_and(|m| m != self.model_id);
                match read_server_context_window_with_fallback(
                    &self.base_url,
                    self.api_key.as_deref(),
                    query_model,
                    allow_bare_fallback,
                    LAZY_PROBE_TIMEOUT_MS,
                )
                .await
                {
                    Ok(Some(n_ctx)) => {
                        set_discovered_context_window(&self.model_id, Some(n_ctx));
                        for alias in [single_model.as_deref(), response_model]
                            .into_iter()
                            .flatten()
                        {
                            if alias != self.model_id {
                                set_discovered_context_window(alias, Some(n_ctx));
                            }
                        }
                        PROPS_RETRY_AFTER.lock().remove(&key);
                        log_info!(
                            json!({ "model": self.model_id, "contextWindowTokens": n_ctx }),
                            "[llama-cpp] discovered llama-server context window"
                        );
                    }
                    Ok(None) => {
                        log_warn!(
                            json!({ "model": self.model_id }),
                            "[llama-cpp] llama-server /props reported no usable n_ctx; set CONTEXT_WINDOW_TOKENS to enable the context indicator"
                        );
                    }
                    Err(err) => {
                        log_warn!(
                            json!({ "err": err_json(&err), "model": self.model_id }),
                            "[llama-cpp] could not read llama-server /props; set CONTEXT_WINDOW_TOKENS to enable the context indicator"
                        );
                    }
                }
            }
        }
        Ok(result)
    }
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
        transform_request_body: Some(Arc::new(translate_disabled_thinking)),
        ..Default::default()
    }));

    let dispatch_base_url = base_url.to_string();
    let dispatch_key = configured_api_key(config);
    let mut provider = LlmProvider::new(
        Arc::new(
            move |model_id: &str| -> anyhow::Result<Arc<dyn LanguageModel>> {
                let model = wrap_language_model(WrapLanguageModelOptions {
                    model: anthropic.language_model(model_id),
                    middleware: Arc::new(DiscoverContextWindow {
                        base_url: dispatch_base_url.clone(),
                        api_key: dispatch_key.clone(),
                        model_id: model_id.to_string(),
                    }),
                });
                Ok(with_llm_cache(model))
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
    // Classification gates allow small output budgets; disabling thinking here
    // (translated to llama-server's controls above) keeps reasoning models from
    // spending the budget before emitting a verdict while preserving chat thinking.
    provider.classification_provider_options = Some(ANTHROPIC_THINKING_OFF.clone());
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

/// Build the `/props` URL, appending a URL-encoded `model` query parameter when
/// probing a specific model (required by `llama-server` router mode).
fn props_url(base_url: &str, model_id: Option<&str>) -> anyhow::Result<String> {
    let mut url = Url::parse(&format!("{}/props", server_root(base_url)))?;
    if let Some(model) = model_id.filter(|m| !m.is_empty()) {
        url.query_pairs_mut().append_pair("model", model);
    }
    Ok(url.into())
}

/// Which `(query_model, record_under)` pairs to probe for context windows given
/// the models `llama-server` serves and the configured model ids.
///
/// A single-model server (`served.len() == 1`) ignores the configured model id,
/// so probe the one served model once and record the window under every
/// configured id plus the served id. Router mode probes each configured model
/// that appears in `served`.
fn context_window_probe_targets(
    served: &[String],
    checks: &[(&'static str, String)],
) -> Vec<(Option<String>, Vec<String>)> {
    if served.len() == 1 {
        if checks.is_empty() {
            return Vec::new();
        }
        let actual = &served[0];
        let mut aliases: IndexSet<String> = checks.iter().map(|(_, m)| m.clone()).collect();
        aliases.insert(actual.clone());
        return vec![(Some(actual.clone()), aliases.into_iter().collect())];
    }

    let mut seen: IndexSet<String> = IndexSet::new();
    let mut targets = Vec::new();
    for (_, model) in checks {
        if served.contains(model) && seen.insert(model.clone()) {
            targets.push((Some(model.clone()), vec![model.clone()]));
        }
    }
    targets
}

/// Probe `llama-server` once at startup: check served models and discover each
/// configured model's active per-slot context window (`n_ctx`) from `/props`.
async fn probe_server(
    base_url: String,
    api_key: Option<String>,
    checks: Vec<(&'static str, String)>,
) {
    let served = match read_served_models(&base_url, api_key.as_deref()).await {
        Ok(served) => {
            if served.len() == 1 {
                SINGLE_MODEL_ENDPOINTS
                    .lock()
                    .insert(base_url.clone(), served[0].clone());
            } else {
                SINGLE_MODEL_ENDPOINTS.lock().remove(&base_url);
            }
            for (fields, message) in llama_cpp_unserved_model_warnings(&served, &checks) {
                log_warn!(fields, "{}", message);
            }
            served
        }
        Err(err) => {
            log_warn!(
                json!({ "err": err_json(&err) }),
                "[Startup] could not reach llama-server for model validation or context-window discovery; verify LLAMA_CPP_BASE_URL (context discovery will retry on requests)"
            );
            return;
        }
    };

    for (query_model, aliases) in context_window_probe_targets(&served, &checks) {
        let fetched = read_server_context_window_with_fallback(
            &base_url,
            api_key.as_deref(),
            query_model.as_deref(),
            served.len() == 1,
            PROBE_TIMEOUT_MS,
        )
        .await;
        match fetched {
            Ok(Some(n_ctx)) => {
                for alias in &aliases {
                    set_discovered_context_window(alias, Some(n_ctx));
                }
                log_info!(
                    json!({ "model": query_model, "contextWindowTokens": n_ctx }),
                    "[Startup] discovered llama-server context window"
                );
            }
            Ok(None) => {
                log_warn!(
                    json!({ "model": query_model }),
                    "[Startup] llama-server /props reported no usable n_ctx; set CONTEXT_WINDOW_TOKENS or wait for request-time discovery"
                );
            }
            Err(err) => {
                log_warn!(
                    json!({ "err": err_json(&err), "model": query_model }),
                    "[Startup] could not read llama-server /props; context discovery will retry on requests (or set CONTEXT_WINDOW_TOKENS)"
                );
            }
        }
    }
}

/// Read `/props` for `query_model`, falling back to bare `/props` when
/// `allow_bare_fallback` is true (single-model servers that reject `?model=`).
async fn read_server_context_window_with_fallback(
    base_url: &str,
    api_key: Option<&str>,
    query_model: Option<&str>,
    allow_bare_fallback: bool,
    timeout_ms: u64,
) -> anyhow::Result<Option<i64>> {
    match read_server_context_window(base_url, api_key, query_model, timeout_ms).await {
        Ok(Some(n_ctx)) => Ok(Some(n_ctx)),
        Ok(None) | Err(_) if allow_bare_fallback && query_model.is_some() => {
            read_server_context_window(base_url, api_key, None, timeout_ms).await
        }
        other => other,
    }
}

/// `GET {root}/props[?model=...]`: read `default_generation_settings.n_ctx`
/// (the per-slot context window), or `None` when absent or below
/// `MIN_PLAUSIBLE_CONTEXT`.
async fn read_server_context_window(
    base_url: &str,
    api_key: Option<&str>,
    model_id: Option<&str>,
    timeout_ms: u64,
) -> anyhow::Result<Option<i64>> {
    let url = props_url(base_url, model_id)?;
    let mut req = probe_client()
        .get(url)
        .timeout(Duration::from_millis(timeout_ms));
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
/// serve. A single-model server ignores the model field, so any configured name
/// stays quiet when exactly one model is loaded.
fn llama_cpp_unserved_model_warnings(
    served: &[String],
    checks: &[(&'static str, String)],
) -> Vec<(Value, String)> {
    unserved_model_warnings(served, checks, VENDOR_LABEL, |served, _| served.len() == 1)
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
    use crate::lib::context_window::{clear_discovered_context_windows, discovered_context_window};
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
    fn declares_no_cache_point_json_tool_thinking_off_and_empty_gate_sampling() {
        let provider = create_llama_cpp_provider_for(&test_config(&[]), LOCAL);
        assert!(provider.cache_point("default", None).is_empty());
        assert_eq!(
            provider_options_json(provider.structured_output_options.as_ref().unwrap()),
            json!({ "anthropic": { "structuredOutputMode": "jsonTool" } })
        );
        assert_eq!(
            provider_options_json(provider.classification_provider_options.as_ref().unwrap()),
            json!({ "anthropic": { "thinking": { "type": "disabled" } } })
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
    fn derives_server_root_and_url_encodes_model_query_for_props() {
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
        assert_eq!(
            props_url("http://127.0.0.1:8080/v1", None).unwrap(),
            "http://127.0.0.1:8080/props"
        );
        assert_eq!(
            props_url("http://127.0.0.1:8080/v1", Some("hf.co/org/qwen3:Q4_K_M")).unwrap(),
            "http://127.0.0.1:8080/props?model=hf.co%2Forg%2Fqwen3%3AQ4_K_M"
        );
    }

    async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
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
        String::from_utf8_lossy(&raw).to_string()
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
            let raw = read_http_request(&mut socket).await;
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            raw
        });
        (base_url, handle)
    }

    fn request_body_json(raw: &str) -> Value {
        let (_, body) = raw.split_once("\r\n\r\n").expect("HTTP separator");
        serde_json::from_str(body).expect("JSON request body")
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
    async fn reads_context_window_from_props_with_encoded_model_query() {
        let (base_url, server) = serve_once(
            "200 OK",
            r#"{"default_generation_settings":{"n_ctx":32768},"total_slots":1}"#,
        )
        .await;
        let n_ctx =
            read_server_context_window(&base_url, None, Some("org/qwen3:Q4"), PROBE_TIMEOUT_MS)
                .await
                .unwrap();
        assert_eq!(n_ctx, Some(32768));
        let raw = server.await.unwrap();
        assert!(
            raw.starts_with("GET /props?model=org%2Fqwen3%3AQ4 HTTP/1.1"),
            "{raw}"
        );
    }

    #[tokio::test]
    async fn ignores_implausibly_small_props_context_window() {
        let (base_url, _server) =
            serve_once("200 OK", r#"{"default_generation_settings":{"n_ctx":256}}"#).await;
        assert_eq!(
            read_server_context_window(&base_url, None, None, PROBE_TIMEOUT_MS)
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn discovers_context_window_on_first_request_after_boot_probe_failed() {
        clear_discovered_context_windows();
        PROPS_RETRY_AFTER.lock().clear();

        // Simulate a failed boot probe before llama-server starts listening.
        probe_server(
            "http://127.0.0.1:1/v1".to_string(),
            None,
            checks("default", "default"),
        )
        .await;
        assert_eq!(discovered_context_window("default"), None);

        // Once llama-server starts, the first successful turn discovers n_ctx
        // via /props?model=<response.model>, and the second turn does not probe
        // /props again.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!(
            "http://127.0.0.1:{}/v1",
            listener.local_addr().unwrap().port()
        );
        let server = tokio::spawn(async move {
            let mut paths = Vec::new();
            for _ in 0..3 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let raw = read_http_request(&mut socket).await;
                let path = raw
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                let body = match path.as_str() {
                    "/v1/messages" => {
                        r#"{"id":"msg_1","type":"message","role":"assistant","content":[{"type":"text","text":"ok"}],"model":"qwen3-32b","stop_reason":"end_turn","stop_sequence":null,"usage":{"cache_read_input_tokens":0,"input_tokens":10,"output_tokens":2}}"#
                    }
                    "/props?model=qwen3-32b" => {
                        r#"{"default_generation_settings":{"n_ctx":32768}}"#
                    }
                    _ => r#"{"default_generation_settings":{"n_ctx":0}}"#,
                };
                paths.push(path);
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            paths
        });

        let provider = create_llama_cpp_provider_for(&test_config(&[]), &base_url);
        for _ in 0..2 {
            let mut options = GenerateTextOptions::new(provider.model("default").unwrap());
            options.prompt = Some(Prompt::Text("hi".into()));
            options.max_retries = Some(0);
            assert_eq!(generate_text(options).await.unwrap().text(), "ok");
        }

        let paths = server.await.unwrap();
        assert_eq!(
            paths,
            ["/v1/messages", "/props?model=qwen3-32b", "/v1/messages"]
        );
        assert_eq!(discovered_context_window("default"), Some(32_768));
        assert_eq!(discovered_context_window("qwen3-32b"), Some(32_768));
        clear_discovered_context_windows();
        PROPS_RETRY_AFTER.lock().clear();
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn router_mode_probe_queries_props_per_model_and_records_each_window() {
        clear_discovered_context_windows();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!(
            "http://127.0.0.1:{}/v1",
            listener.local_addr().unwrap().port()
        );
        let server = tokio::spawn(async move {
            let mut paths = Vec::new();
            for _ in 0..3 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let raw = read_http_request(&mut socket).await;
                let path = raw
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                let body = match path.as_str() {
                    "/v1/models" => {
                        r#"{"object":"list","data":[{"id":"qwen3-32b","object":"model"},{"id":"qwen3-4b","object":"model"}]}"#
                    }
                    "/props?model=qwen3-32b" => {
                        r#"{"default_generation_settings":{"n_ctx":65536}}"#
                    }
                    "/props?model=qwen3-4b" => r#"{"default_generation_settings":{"n_ctx":16384}}"#,
                    _ => r#"{"default_generation_settings":{"n_ctx":0}}"#,
                };
                paths.push(path);
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            paths
        });

        probe_server(base_url, None, checks("qwen3-32b", "qwen3-4b")).await;
        let paths = server.await.unwrap();
        assert_eq!(
            paths,
            [
                "/v1/models",
                "/props?model=qwen3-32b",
                "/props?model=qwen3-4b"
            ]
        );
        assert_eq!(discovered_context_window("qwen3-32b"), Some(65_536));
        assert_eq!(discovered_context_window("qwen3-4b"), Some(16_384));
        assert_eq!(discovered_context_window("other-model"), None);
        clear_discovered_context_windows();
    }

    #[tokio::test]
    async fn parses_a_llama_server_anthropic_messages_response_and_preserves_chat_reasoning() {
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
        let body = request_body_json(&raw);
        assert!(body.get("output_config").is_none(), "{body}");
        assert!(body.get("extra_params").is_none(), "{body}");
    }

    #[tokio::test]
    async fn disables_reasoning_on_classification_requests_and_returns_a_verdict() {
        let (base_url, server) = serve_once(
            "200 OK",
            r#"{"id":"msg_gate","type":"message","role":"assistant","content":[{"type":"text","text":"ALLOW"}],"model":"qwen3-32b","stop_reason":"end_turn","stop_sequence":null,"usage":{"cache_read_input_tokens":0,"input_tokens":20,"output_tokens":1}}"#,
        )
        .await;
        let provider = create_llama_cpp_provider_for(&test_config(&[]), &base_url);
        let mut options = GenerateTextOptions::new(provider.model("default").unwrap());
        options.prompt = Some(Prompt::Text("ALLOW or DENY".into()));
        options.max_output_tokens = Some(16);
        options.provider_options = provider.classification_provider_options.clone();
        options.max_retries = Some(0);
        let result = generate_text(options).await.unwrap();
        assert_eq!(result.text(), "ALLOW");

        let raw = server.await.unwrap();
        let body = request_body_json(&raw);
        assert!(body.get("thinking").is_none(), "{body}");
        assert_eq!(body["output_config"]["effort"], json!("none"));
        assert_eq!(body["extra_params"]["reasoning_budget_tokens"], json!(0));
        assert_eq!(body["max_tokens"], json!(16));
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
    fn single_model_server_accepts_any_configured_id_and_probes_the_served_model() {
        let served = served(&["qwen3-32b.gguf"]);
        assert!(
            llama_cpp_unserved_model_warnings(&served, &checks("default", "default")).is_empty()
        );
        assert!(
            llama_cpp_unserved_model_warnings(&served, &checks("qwen3", "qwen3-fast")).is_empty()
        );

        let targets = context_window_probe_targets(&served, &checks("qwen3", "qwen3"));
        assert_eq!(
            targets,
            vec![(
                Some("qwen3-32b.gguf".to_string()),
                vec!["qwen3".to_string(), "qwen3-32b.gguf".to_string()],
            )]
        );
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn single_model_lazy_probe_falls_back_to_bare_props_for_custom_model_id() {
        clear_discovered_context_windows();
        PROPS_RETRY_AFTER.lock().clear();
        SINGLE_MODEL_ENDPOINTS.lock().clear();

        // Boot sees one served model (`qwen3-32b.gguf`), but `/props` fails at
        // boot (e.g. still loading). Later, the first chat turn with
        // `LLAMA_CPP_MODEL_ID=qwen3` triggers lazy discovery, which tries
        // `/props?model=qwen3-32b.gguf`, gets 404, and falls back to bare
        // `/props` because startup saw a single-model server.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!(
            "http://127.0.0.1:{}/v1",
            listener.local_addr().unwrap().port()
        );
        let server = tokio::spawn(async move {
            let mut paths = Vec::new();
            for step in 0..6 {
                let (mut socket, _) = listener.accept().await.unwrap();
                let raw = read_http_request(&mut socket).await;
                let path = raw
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                let (status, body) = match (step, path.as_str()) {
                    (0, "/v1/models") => (
                        "200 OK",
                        r#"{"object":"list","data":[{"id":"qwen3-32b.gguf","object":"model"}]}"#,
                    ),
                    // Boot probe fails both `/props?model=...` and bare `/props`.
                    (1 | 2, _) => ("503 Service Unavailable", r#"{"error":"loading"}"#),
                    (3, "/v1/messages") => (
                        "200 OK",
                        r#"{"id":"msg_1","type":"message","role":"assistant","content":[{"type":"text","text":"ok"}],"model":"qwen3-32b.gguf","stop_reason":"end_turn","stop_sequence":null,"usage":{"cache_read_input_tokens":0,"input_tokens":10,"output_tokens":2}}"#,
                    ),
                    // Lazy probe refuses `?model=` and answers bare `/props`.
                    (4, "/props?model=qwen3-32b.gguf") => ("404 Not Found", r#"{"error":"nope"}"#),
                    (5, "/props") => (
                        "200 OK",
                        r#"{"default_generation_settings":{"n_ctx":49152}}"#,
                    ),
                    _ => ("500 Internal Server Error", r#"{}"#),
                };
                paths.push(path);
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
            paths
        });

        probe_server(base_url.clone(), None, checks("qwen3", "qwen3")).await;
        assert_eq!(discovered_context_window("qwen3"), None);

        let provider = create_llama_cpp_provider_for(&test_config(&[]), &base_url);
        let mut options = GenerateTextOptions::new(provider.model("qwen3").unwrap());
        options.prompt = Some(Prompt::Text("hi".into()));
        options.max_retries = Some(0);
        assert_eq!(generate_text(options).await.unwrap().text(), "ok");

        let paths = server.await.unwrap();
        assert_eq!(
            paths,
            [
                "/v1/models",
                "/props?model=qwen3-32b.gguf",
                "/props",
                "/v1/messages",
                "/props?model=qwen3-32b.gguf",
                "/props",
            ]
        );
        assert_eq!(discovered_context_window("qwen3"), Some(49_152));
        assert_eq!(discovered_context_window("qwen3-32b.gguf"), Some(49_152));
        clear_discovered_context_windows();
        PROPS_RETRY_AFTER.lock().clear();
        SINGLE_MODEL_ENDPOINTS.lock().clear();
    }

    #[test]
    fn warns_in_router_mode_when_configured_models_are_not_served() {
        let served = served(&["qwen3-32b", "qwen3-4b"]);
        let warnings = llama_cpp_unserved_model_warnings(&served, &checks("default", "qwen3-4b"));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0["variable"], "LLAMA_CPP_MODEL_ID");
        assert_eq!(warnings[0].0["servedCount"], 2);

        let warnings =
            llama_cpp_unserved_model_warnings(&served, &checks("other-model", "qwen3-4b"));
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0["model"], "other-model");
    }

    #[test]
    fn names_at_most_50_served_models_with_the_full_count() {
        let ids: Vec<String> = (0..80).map(|i| format!("model-{i}")).collect();
        let warnings = llama_cpp_unserved_model_warnings(&ids, &checks("missing", "missing"));
        assert_eq!(warnings[0].0["served"], json!(ids[..50]));
        assert_eq!(warnings[0].0["servedCount"], 80);
    }
}
