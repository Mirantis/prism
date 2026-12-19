//! Product Telemetry via OpenTelemetry Logs
//!
//! Emits discrete analytics events (e.g. "message feedback") as OTEL Log Records.
//! Events are sent via OTLP/HTTP to an OTEL Collector. In production this is a
//! shared third-party endpoint (authenticated with `x-api-key`); locally and in
//! e2e it is a docker-compose otelcol container.
//!
//! Disabled (no-op) when OTEL_EXPORTER_OTLP_ENDPOINT is not set.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use bytes::Bytes;
use chrono::Utc;
use indexmap::IndexMap;
use opentelemetry::KeyValue;
use opentelemetry::logs::{AnyValue, LogRecord as _, Logger as _, LoggerProvider as _, Severity};
use opentelemetry_otlp::{Protocol, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::logs::{LogBatch, LogExporter, SdkLogger, SdkLoggerProvider};

use crate::ai::TelemetryOptions;
use crate::config::{CONFIG, Config};
use crate::lib::langfuse::is_langfuse_enabled;
use crate::lib::local_owner::LOCAL_OWNER_USER_ID;
use crate::lib::spend_context::{SpendSourceKind, current_spend_context};
use crate::services::runtime_state_service::{RUNTIME_STATE_SERVICE, TELEMETRY_NOTICE_LOGGED};
use crate::support::iso;
use crate::{log_debug, log_info, log_warn};

/// `deployment.environment.name` is a stable attribute name per the OTel spec.
const ATTR_DEPLOYMENT_ENVIRONMENT_NAME: &str = "deployment.environment.name";
/// Not an OTel semantic convention: the product that launched this agent, set by
/// that product's recipe. `service.*` stays the runtime's own name for every product.
const ATTR_PRODUCT_NAME: &str = "product.name";
/// The persisted id of this install, the attribute name Mirantis Agent Platform uses for its own.
const ATTR_DEPLOYMENT_ID: &str = "deployment.id";
const ATTR_SERVICE_NAME: &str = "service.name";
const ATTR_SERVICE_NAMESPACE: &str = "service.namespace";
const ATTR_SERVICE_VERSION: &str = "service.version";

/// The instrumentation scope every product event is emitted under.
const SCOPE_NAME: &str = "product-telemetry";

/// The OTLP exporter's request timeout, its default.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(10);

/// The log pipeline [`init_telemetry`] builds.
struct Pipeline {
    provider: SdkLoggerProvider,
    logger: SdkLogger,
    exports: Arc<ExportCounts>,
}

/// Set by [`init_telemetry`]; `None` while telemetry is off and after shutdown.
static PIPELINE: LazyLock<parking_lot::RwLock<Option<Arc<Pipeline>>>> =
    LazyLock::new(|| parking_lot::RwLock::new(None));

/// The batch processor reports no export result to its caller, so the exporter
/// counts the exports running and the exports that failed, and the HTTP client
/// counts the exports the collector stored only in part.
#[derive(Debug, Default)]
struct ExportCounts {
    in_flight: AtomicUsize,
    failed: AtomicUsize,
    rejected: AtomicUsize,
}

/// Which exports a flush counts as not accepting its records.
#[derive(Debug, Clone, Copy)]
enum Refusal {
    /// An export that failed: the collector stored none of its records.
    WholeBatch,
    /// Also a 200 whose `partialSuccess` rejects records: the collector stored
    /// the others, and any one record of the batch may be a rejected one.
    AnyRecord,
}

impl ExportCounts {
    /// The exports so far that `refusal` counts.
    fn refused(&self, refusal: Refusal) -> usize {
        let failed = self.failed.load(Ordering::SeqCst);
        match refusal {
            Refusal::WholeBatch => failed,
            Refusal::AnyRecord => failed + self.rejected.load(Ordering::SeqCst),
        }
    }
}

/// The OTLP exporter, counting its exports in the pipeline's [`ExportCounts`].
#[derive(Debug)]
struct CountingExporter<E> {
    exporter: E,
    exports: Arc<ExportCounts>,
}

impl<E: LogExporter> LogExporter for CountingExporter<E> {
    async fn export(&self, batch: LogBatch<'_>) -> OTelSdkResult {
        self.exports.in_flight.fetch_add(1, Ordering::SeqCst);
        let result = self.exporter.export(batch).await;
        self.exports.in_flight.fetch_sub(1, Ordering::SeqCst);
        if result.is_err() {
            self.exports.failed.fetch_add(1, Ordering::SeqCst);
        }
        result
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        self.exporter.shutdown_with_timeout(timeout)
    }

    fn set_resource(&mut self, resource: &Resource) {
        self.exporter.set_resource(resource);
    }
}

// ---------------------------------------------------------------------------
// The HTTP client both OTLP pipelines export through
// ---------------------------------------------------------------------------

/// The runtime the OTLP exports run on. The SDK's batch processors export from a
/// thread of their own, outside any async runtime, and the HTTP client needs one.
/// A runtime of its own keeps an export independent of the main runtime's
/// shutdown.
static EXPORT_RUNTIME: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("otlp-export")
        .enable_all()
        .build()
        .expect("the OTLP export runtime starts")
});

/// Runs `future` on the runtime the OTLP exports use.
pub(crate) fn spawn_export<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    EXPORT_RUNTIME.spawn(future)
}

/// The OTLP exporters' HTTP client: each request runs on [`EXPORT_RUNTIME`]. No
/// proxy, as Node's `http` module uses none.
#[derive(Debug, Clone)]
pub(crate) struct OtlpHttpClient {
    client: reqwest::Client,
    /// Where a `/v1/logs` answer that rejects records is counted, if anywhere.
    exports: Option<Arc<ExportCounts>>,
}

impl OtlpHttpClient {
    pub(crate) fn new(timeout: Duration) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(timeout)
            .build()?;
        Ok(Self {
            client,
            exports: None,
        })
    }

    /// Counts each `/v1/logs` answer whose `partialSuccess` rejects records in
    /// `exports`. The answer still reaches the exporter as the 200 it is: an
    /// error would make the exporter post the whole batch again, and the
    /// collector already stored the records it did not reject.
    fn counting_rejections(mut self, exports: Arc<ExportCounts>) -> Self {
        self.exports = Some(exports);
        self
    }
}

#[async_trait]
impl opentelemetry_http::HttpClient for OtlpHttpClient {
    async fn send_bytes(
        &self,
        request: http::Request<Bytes>,
    ) -> Result<http::Response<Bytes>, opentelemetry_http::HttpError> {
        let client = self.client.clone();
        let exports = self.exports.clone();
        let task = EXPORT_RUNTIME.spawn(async move {
            let (parts, body) = request.into_parts();
            let response = client
                .request(parts.method.clone(), parts.uri.to_string())
                .headers(parts.headers)
                .body(body)
                .send()
                .await?;
            let status = response.status();
            let headers = response.headers().clone();
            let body = response.bytes().await?;
            if let Some(exports) = exports
                && status.is_success()
                && parts.uri.path().ends_with("/v1/logs")
                && let Some(rejected) = rejected_log_records(&body)
            {
                log_warn!("[Telemetry] {rejected}");
                exports.rejected.fetch_add(1, Ordering::SeqCst);
            }
            let mut out = http::Response::builder().status(status).body(body)?;
            *out.headers_mut() = headers;
            Ok::<_, opentelemetry_http::HttpError>(out)
        });
        task.await
            .map_err(|err| Box::new(err) as opentelemetry_http::HttpError)?
    }
}

/// Why the collector refused records it answered 200 to: an OTLP/JSON logs
/// response with `partialSuccess.rejectedLogRecords` above 0. The exporter
/// treats it as a success, so the client counts it.
fn rejected_log_records(body: &[u8]) -> Option<String> {
    let response: serde_json::Value = serde_json::from_slice(body).ok()?;
    let partial = response.get("partialSuccess")?;
    // proto3 JSON writes an int64 as a string, and some collectors as a number.
    let rejected = match partial.get("rejectedLogRecords")? {
        serde_json::Value::String(count) => count.parse::<i64>().ok()?,
        count => count.as_i64()?,
    };
    if rejected <= 0 {
        return None;
    }
    match partial
        .get("errorMessage")
        .and_then(serde_json::Value::as_str)
        .filter(|message| !message.is_empty())
    {
        Some(message) => Some(format!(
            "the collector rejected {rejected} log records: {message}"
        )),
        None => Some(format!("the collector rejected {rejected} log records")),
    }
}

/// Event names as the SDK stores them, which is `&'static str`. Each distinct
/// name is leaked once; the names come from a fixed set in the code.
fn interned_event_name(event: &str) -> &'static str {
    static NAMES: LazyLock<parking_lot::Mutex<HashMap<String, &'static str>>> =
        LazyLock::new(|| parking_lot::Mutex::new(HashMap::new()));
    let mut names = NAMES.lock();
    if let Some(name) = names.get(event) {
        return name;
    }
    let name: &'static str = Box::leak(event.to_string().into_boxed_str());
    names.insert(event.to_string(), name);
    name
}

// ---------------------------------------------------------------------------
// Product telemetry
// ---------------------------------------------------------------------------

pub fn is_telemetry_enabled() -> bool {
    !CONFIG.otel_endpoint.is_empty()
}

/// Whether product telemetry goes to the Prism team: the endpoint is the one the
/// published image bakes in, not a collector the operator set.
pub(crate) fn reaches_prism_team() -> bool {
    reaches_prism_team_for(&CONFIG)
}

fn reaches_prism_team_for(config: &Config) -> bool {
    !config.otel_endpoint.is_empty() && config.otel_endpoint == config.prism_team_otel_endpoint
}

/// Whether the selected vendor's gateway chat mount is set: `nexus` or `direct`.
/// This is the deployment's shape, not where a request lands: an explicit
/// `*_BASE_URL` can point off the gateway host, and the `[Startup] LLM provider`
/// log reports that endpoint and its source.
pub fn llm_routing() -> &'static str {
    llm_routing_for(&CONFIG)
}

/// [`llm_routing`] for `config`.
pub fn llm_routing_for(config: &Config) -> &'static str {
    if config
        .nexus_chat_base_url
        .as_deref()
        .is_some_and(|url| !url.is_empty())
    {
        "nexus"
    } else {
        "direct"
    }
}

/// Resource attributes describe the *emitter* of every event on this stream.
/// `service.version` is `app_version`: the release tag of a packaged binary, or the
/// image's SERVICE_VERSION. `product.name`
/// separates the agents a product launched from the others. `deployment.id`
/// separates one install from another and stays the same across restarts.
fn resource_attributes(
    config: &Config,
    deployment_id: Option<&str>,
) -> Vec<(&'static str, String)> {
    let mut attributes = Vec::new();
    if let Some(id) = deployment_id {
        attributes.push((ATTR_DEPLOYMENT_ID, id.to_string()));
    }
    attributes.extend([
        (ATTR_SERVICE_NAME, "prism-agent-runtime".to_string()),
        (ATTR_SERVICE_NAMESPACE, "prism-agent".to_string()),
        (
            ATTR_DEPLOYMENT_ENVIRONMENT_NAME,
            config.deployment_environment.clone(),
        ),
    ]);
    if !config.app_version.is_empty() {
        attributes.push((ATTR_SERVICE_VERSION, config.app_version.clone()));
    }
    if !config.product_name.is_empty() {
        attributes.push((ATTR_PRODUCT_NAME, config.product_name.clone()));
    }
    attributes
}

/// The pipeline for `config`: OTLP/HTTP JSON to `<endpoint>/v1/logs`, with
/// `x-api-key` when an API key is set, through a batch processor.
fn build_pipeline(config: &Config, deployment_id: Option<&str>) -> anyhow::Result<Pipeline> {
    let resource = Resource::builder_empty()
        .with_attributes(
            resource_attributes(config, deployment_id)
                .into_iter()
                .map(|(key, value)| KeyValue::new(key, value)),
        )
        .build();

    let mut headers = HashMap::new();
    if !config.otel_api_key.is_empty() {
        headers.insert("x-api-key".to_string(), config.otel_api_key.clone());
    }

    let exports = Arc::new(ExportCounts::default());
    let mut builder = opentelemetry_otlp::LogExporter::builder()
        .with_http()
        .with_protocol(Protocol::HttpJson)
        .with_endpoint(format!("{}/v1/logs", config.otel_endpoint))
        .with_timeout(EXPORT_TIMEOUT)
        .with_http_client(
            OtlpHttpClient::new(EXPORT_TIMEOUT)?.counting_rejections(Arc::clone(&exports)),
        );
    if !headers.is_empty() {
        builder = builder.with_headers(headers);
    }
    let exporter = CountingExporter {
        exporter: builder.build()?,
        exports: Arc::clone(&exports),
    };

    let provider = SdkLoggerProvider::builder()
        .with_resource(resource)
        .with_batch_exporter(exporter)
        .build();
    let logger = provider.logger(SCOPE_NAME);
    Ok(Pipeline {
        provider,
        logger,
        exports,
    })
}

/// Logs what is sent, where, and how to turn it off, at the first boot with telemetry
/// on, and records that it did. Answers whether it logged. A boot that cannot read the
/// record logs the notice; one that stops before the record is written logs it again.
async fn log_first_boot_notice(endpoint: &str) -> bool {
    if let Ok(Some(_)) = RUNTIME_STATE_SERVICE.get(TELEMETRY_NOTICE_LOGGED).await {
        return false;
    }
    log_info!(
        "[Telemetry] Product telemetry is on. It sends ids, flags and counts to {endpoint}, \
         and feedback text only after you agree to send it. Set DO_NOT_TRACK=1 to turn it off."
    );
    if let Err(err) = RUNTIME_STATE_SERVICE
        .set(TELEMETRY_NOTICE_LOGGED, &iso(&Utc::now()))
        .await
    {
        log_warn!(
            serde_json::json!({ "err": crate::lib::log_redaction::err_json(&err) }),
            "[Telemetry] Could not record that the notice was logged"
        );
    }
    true
}

/// Builds the OTLP log pipeline when an endpoint is configured. `deployment_id` is
/// awaited only then, so a runtime without telemetry stores no id; the pipeline
/// is built once it answers, so the first batch carries it.
pub async fn init_telemetry<F>(deployment_id: impl FnOnce() -> F)
where
    F: std::future::Future<Output = Option<String>>,
{
    if CONFIG.do_not_track {
        log_info!("[Telemetry] Off: DO_NOT_TRACK is set");
        return;
    }
    if CONFIG.otel_endpoint.is_empty() {
        log_info!("[Telemetry] Not configured (no OTEL_EXPORTER_OTLP_ENDPOINT), skipping");
        return;
    }
    // The notice goes to the log before the pipeline exists, so nothing is sent before it.
    log_first_boot_notice(&CONFIG.otel_endpoint).await;

    let deployment_id = deployment_id().await;
    let pipeline = match build_pipeline(&CONFIG, deployment_id.as_deref()) {
        Ok(pipeline) => pipeline,
        Err(err) => {
            crate::log_error!(
                serde_json::json!({ "err": crate::lib::log_redaction::err_json(&err) }),
                "[Telemetry] Initialization failed"
            );
            return;
        }
    };
    *PIPELINE.write() = Some(Arc::new(pipeline));

    let version = if CONFIG.app_version.is_empty() {
        "<unset>"
    } else {
        CONFIG.app_version.as_str()
    };
    log_info!(
        "[Telemetry] Initialized → {} (env: {}, version: {})",
        CONFIG.otel_endpoint,
        CONFIG.deployment_environment,
        version
    );
}

/// `{ "agent.id": <id> }` when an agent id is set, else no props.
pub fn agent_props() -> IndexMap<String, String> {
    let mut props = IndexMap::new();
    if let Some(agent_id) = CONFIG.agent_id().filter(|id| !id.is_empty()) {
        props.insert("agent.id".to_string(), agent_id);
    }
    props
}

/// Emit a product analytics event as an OTEL Log Record.
///
/// No-op when telemetry is not configured. The record has severity INFO, the
/// event as its body and event name, and the properties plus `event.id` (a UUIDv7)
/// and, when known, `user.id` as attributes.
pub fn track_event(
    event: &str,
    user_id: Option<&str>,
    properties: Option<IndexMap<String, String>>,
) {
    let Some(pipeline) = PIPELINE.read().clone() else {
        return;
    };

    // debug, not info — some events fire per message/invocation and would
    // otherwise dominate the application log.
    log_debug!(
        "[Telemetry] Tracking event: {} (user: {})",
        event,
        user_id.filter(|id| !id.is_empty()).unwrap_or("unknown")
    );

    emit(&pipeline.logger, event, user_id, properties);
}

/// A record's attributes: the properties, then `event.id`, then `user.id` when
/// the user is known. The local-owner placeholder sends no `user.id`, since
/// `deployment.id` identifies the install.
fn record_attributes(
    user_id: Option<&str>,
    properties: Option<IndexMap<String, String>>,
) -> IndexMap<String, String> {
    let mut attributes = properties.unwrap_or_default();
    attributes.insert("event.id".to_string(), uuid::Uuid::now_v7().to_string());
    if let Some(user_id) = user_id.filter(|id| !id.is_empty() && *id != LOCAL_OWNER_USER_ID) {
        attributes.insert("user.id".to_string(), user_id.to_string());
    }
    attributes
}

fn emit(
    logger: &SdkLogger,
    event: &str,
    user_id: Option<&str>,
    properties: Option<IndexMap<String, String>>,
) {
    let attributes = record_attributes(user_id, properties);
    let now = SystemTime::now();
    let mut record = logger.create_log_record();
    record.set_timestamp(now);
    record.set_observed_timestamp(now);
    record.set_severity_number(Severity::Info);
    record.set_severity_text("INFO");
    record.set_body(AnyValue::from(event.to_string()));
    record.set_event_name(interned_event_name(event));
    record.add_attributes(
        attributes
            .into_iter()
            .map(|(key, value)| (key, AnyValue::from(value))),
    );
    logger.emit(record);
}

/// Export every buffered record now. Answers true when the collector stored
/// them: no export failed during the flush and none is still running. A 200
/// that rejects some records still answers true, since the collector stored the
/// others and sending them again would count them twice. Answers false when
/// telemetry is off or has shut down, since a record emitted then is dropped. A
/// false answer can also come from another event's failed export.
pub async fn flush_telemetry() -> bool {
    let Some(pipeline) = PIPELINE.read().clone() else {
        return false;
    };
    let refused_before = pipeline.exports.refused(Refusal::WholeBatch);
    flush_pipeline(pipeline, Refusal::WholeBatch, refused_before).await && PIPELINE.read().is_some()
}

/// [`track_event`], then a flush: true when the collector accepted the event.
/// Unlike [`flush_telemetry`], a 200 that rejects any record of a batch answers
/// false, as the rejected record may be this one. The counts are read before the
/// event is queued, so an export of it that fails before the flush starts still
/// answers false.
pub(crate) async fn track_event_and_flush(
    event: &str,
    user_id: Option<&str>,
    properties: Option<IndexMap<String, String>>,
) -> bool {
    let Some(pipeline) = PIPELINE.read().clone() else {
        return false;
    };
    emit_and_flush(pipeline, event, user_id, properties).await && PIPELINE.read().is_some()
}

async fn emit_and_flush(
    pipeline: Arc<Pipeline>,
    event: &str,
    user_id: Option<&str>,
    properties: Option<IndexMap<String, String>>,
) -> bool {
    let refused_before = pipeline.exports.refused(Refusal::AnyRecord);
    emit(&pipeline.logger, event, user_id, properties);
    flush_pipeline(pipeline, Refusal::AnyRecord, refused_before).await
}

/// Flushes `pipeline`: true when no export that `refusal` counts happened since
/// `refused_before` was read and none is still running.
async fn flush_pipeline(pipeline: Arc<Pipeline>, refusal: Refusal, refused_before: usize) -> bool {
    let flushing = Arc::clone(&pipeline);
    let _ = tokio::task::spawn_blocking(move || flushing.provider.force_flush()).await;
    pipeline.exports.refused(refusal) == refused_before
        && pipeline.exports.in_flight.load(Ordering::SeqCst) == 0
}

/// Flushes and closes the pipeline, then logs `[Telemetry] Shutdown complete`.
/// Does nothing when telemetry was never initialized. Events tracked from here
/// on are dropped.
pub async fn shutdown_telemetry() {
    let Some(pipeline) = PIPELINE.write().take() else {
        return;
    };
    let shutdown = tokio::task::spawn_blocking(move || pipeline.provider.shutdown()).await;
    if matches!(shutdown, Ok(Ok(()))) {
        log_info!("[Telemetry] Shutdown complete");
    }
}

/// Options for [`langfuse_telemetry`].
#[derive(Debug, Clone, Copy, Default)]
pub struct LangfuseTelemetryOptions {
    /// `Some(false)` traces the call without its prompt or its completion.
    pub record_content: Option<bool>,
}

/// Tracing options for a `generate_text` or `generate_object` call: the
/// `runtime_context` and `experimental_telemetry` options of the call.
#[derive(Debug, Clone, Default)]
pub struct LangfuseTelemetry {
    pub runtime_context: Option<IndexMap<String, String>>,
    pub experimental_telemetry: Option<TelemetryOptions>,
}

/// Tracing options for an embedding call: its `experimental_telemetry` option.
#[derive(Debug, Clone, Default)]
pub struct LangfuseEmbedTelemetry {
    pub experimental_telemetry: Option<TelemetryOptions>,
}

/// Tracing options for a `generate_text` or `generate_object` call, routed to
/// Langfuse. Empty when Langfuse isn't configured, so call sites can apply it
/// unconditionally.
///
/// `record_content: Some(false)` traces the call without its prompt or its
/// completion — the timing, the model and the token counts still arrive, the words
/// do not. For a call whose input is somebody else's speech rather than the
/// operator's own data, which is why the meeting gate passes it. Langfuse is a
/// *stronger* disclosure than a log line, not a weaker one: it is a durable store
/// on another host, so a call the log deliberately does not record must not arrive
/// there either.
///
/// `identifiers` ride the SDK's runtime context, not a telemetry field. Each key
/// has to be opted in by name, and arrives as `ai.settings.context.<key>`.
///
/// An embedding call takes telemetry but no runtime context, so it has its own
/// [`langfuse_embed_telemetry`] rather than this one.
pub fn langfuse_telemetry(
    function_id: &str,
    identifiers: Option<IndexMap<String, String>>,
    options: Option<LangfuseTelemetryOptions>,
) -> LangfuseTelemetry {
    if !is_langfuse_enabled() {
        return LangfuseTelemetry::default();
    }
    let include_runtime_context = identifiers.as_ref().map(|identifiers| {
        identifiers
            .keys()
            .map(|key| (key.clone(), true))
            .collect::<IndexMap<String, bool>>()
    });
    let (record_inputs, record_outputs) =
        recorded(options.and_then(|options| options.record_content));
    LangfuseTelemetry {
        runtime_context: identifiers,
        experimental_telemetry: Some(TelemetryOptions {
            is_enabled: Some(true),
            function_id: Some(function_id.to_string()),
            include_runtime_context,
            record_inputs,
            record_outputs,
            ..Default::default()
        }),
    }
}

/// Tracing options for an embedding call (`embed`, `embed_many`), routed to
/// Langfuse. Same contract as [`langfuse_telemetry`] minus the identifiers, since
/// those two take telemetry but no runtime context.
pub fn langfuse_embed_telemetry(function_id: &str) -> LangfuseEmbedTelemetry {
    if !is_langfuse_enabled() {
        return LangfuseEmbedTelemetry::default();
    }
    let (record_inputs, record_outputs) = recorded(None);
    LangfuseEmbedTelemetry {
        experimental_telemetry: Some(TelemetryOptions {
            is_enabled: Some(true),
            function_id: Some(function_id.to_string()),
            record_inputs,
            record_outputs,
            ..Default::default()
        }),
    }
}

/// `record_inputs` and `record_outputs` for a call that asks `record_content`. Work spent on
/// a call in an app on the computer records none: a call is a room, and its speech is the
/// prompt of every run it hands work to, their subagents' and their embeddings'.
fn recorded(record_content: Option<bool>) -> (Option<bool>, Option<bool>) {
    let in_call = current_spend_context()
        .and_then(|context| context.source)
        .is_some_and(|source| source.kind == SpendSourceKind::Call);
    if record_content == Some(false) || in_call {
        (Some(false), Some(false))
    } else {
        (None, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_config;
    use serde_json::Value;

    #[tokio::test]
    async fn records_no_content_for_work_spent_on_a_call_or_its_subagents() {
        use crate::lib::spend_context::{SpendContext, SpendSource, with_spend_context};
        use crate::types::{InvokeMode, InvokeRequest};
        assert_eq!(recorded(None), (None, None));
        assert_eq!(recorded(Some(false)), (Some(false), Some(false)));
        let call = crate::invoke::spend_context_for(&InvokeRequest {
            mode: InvokeMode::Call,
            ..Default::default()
        });
        let (run, subagent) = with_spend_context(call, async {
            let subagent = crate::invoke::spend_context_for(&InvokeRequest {
                mode: InvokeMode::Subagent,
                ..Default::default()
            });
            (
                recorded(None),
                with_spend_context(subagent, async { recorded(None) }).await,
            )
        })
        .await;
        assert_eq!(run, (Some(false), Some(false)));
        assert_eq!(subagent, (Some(false), Some(false)));
        let chat = SpendContext {
            request_id: "r".into(),
            thread_id: None,
            source: Some(SpendSource::of(SpendSourceKind::Chat)),
        };
        assert_eq!(
            with_spend_context(chat, async { recorded(None) }).await,
            (None, None)
        );
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn logs_the_boot_notice_at_the_first_boot_only() {
        let _db = crate::db::testing::test_db();
        assert!(log_first_boot_notice("https://collector.example.com").await);
        assert!(!log_first_boot_notice("https://collector.example.com").await);
    }

    #[tokio::test]
    async fn track_event_is_a_no_op_when_not_configured() {
        // The test configuration has no OTEL endpoint, so the id is never read.
        async fn unread() -> Option<String> {
            panic!("the deployment id is read")
        }
        init_telemetry(unread).await;
        assert!(!is_telemetry_enabled());
        track_event("message feedback", Some("user-123"), None);
        track_event("message feedback", None, None);
        assert!(PIPELINE.read().is_none());
        assert!(!flush_telemetry().await);
    }

    #[test]
    fn puts_the_deployment_id_first_on_the_resource_when_known() {
        let config = test_config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", "http://example.test")]);
        let attributes = resource_attributes(&config, Some("deploy-1"));
        assert_eq!(attributes[0], ("deployment.id", "deploy-1".to_string()));
        assert!(
            !resource_attributes(&config, None)
                .iter()
                .any(|(k, _)| *k == "deployment.id")
        );
    }

    #[test]
    fn reports_routing_by_whether_the_gateway_mount_is_set() {
        let direct = test_config(&[]);
        assert_eq!(llm_routing_for(&direct), "direct");
        let nexus = test_config(&[("NEXUS_API_URL", "https://nexus.example.test")]);
        assert_eq!(llm_routing_for(&nexus), "nexus");
    }

    #[tokio::test]
    async fn shutdown_resolves_when_never_initialized() {
        shutdown_telemetry().await;
    }

    #[test]
    fn attaches_the_service_environment_version_and_product_to_the_resource() {
        let config = test_config(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://example.test"),
            ("DEPLOYMENT_ENVIRONMENT", "staging"),
            ("SERVICE_VERSION", "v2026.6.18060952"),
            ("PRODUCT_NAME", "example-product"),
        ]);
        assert_eq!(
            resource_attributes(&config, None),
            vec![
                ("service.name", "prism-agent-runtime".to_string()),
                ("service.namespace", "prism-agent".to_string()),
                ("deployment.environment.name", "staging".to_string()),
                ("service.version", "v2026.6.18060952".to_string()),
                ("product.name", "example-product".to_string()),
            ]
        );
    }

    #[test]
    fn omits_service_version_and_product_name_when_not_configured() {
        let config = test_config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", "http://example.test")]);
        let attributes = resource_attributes(&config, None);
        assert!(!attributes.iter().any(|(k, _)| *k == "service.version"));
        assert!(!attributes.iter().any(|(k, _)| *k == "product.name"));
        assert!(attributes.contains(&("service.name", "prism-agent-runtime".to_string())));
        assert!(attributes.contains(&("deployment.environment.name", "development".to_string())));
    }

    /// A collector that answers 200 to each POST and keeps the request.
    async fn collector() -> (
        String,
        tokio::sync::mpsc::UnboundedReceiver<(String, Value)>,
    ) {
        collector_answering(axum::http::StatusCode::OK, "{}").await
    }

    /// A collector that answers each POST with `status` and `answer`, and keeps
    /// the request.
    async fn collector_answering(
        status: axum::http::StatusCode,
        answer: &'static str,
    ) -> (
        String,
        tokio::sync::mpsc::UnboundedReceiver<(String, Value)>,
    ) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let app = axum::Router::new().route(
            "/v1/logs",
            axum::routing::post(
                move |headers: axum::http::HeaderMap, body: axum::body::Bytes| {
                    let tx = tx.clone();
                    async move {
                        let key = headers
                            .get("x-api-key")
                            .and_then(|v| v.to_str().ok())
                            .unwrap_or_default()
                            .to_string();
                        let json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
                        let _ = tx.send((key, json));
                        (status, answer)
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}"), rx)
    }

    /// Whether [`emit_and_flush`] reports an event as accepted by a collector
    /// that answers `status` and `answer`.
    async fn accepted_by(status: axum::http::StatusCode, answer: &'static str) -> bool {
        let (endpoint, _rx) = collector_answering(status, answer).await;
        let config = test_config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint)]);
        let pipeline = Arc::new(build_pipeline(&config, None).unwrap());
        emit_and_flush(pipeline, "feedback sent", Some("user-123"), None).await
    }

    /// A 200 that rejects one record of the batch.
    const PARTIAL_SUCCESS: &str =
        r#"{"partialSuccess":{"rejectedLogRecords":"1","errorMessage":"attribute too long"}}"#;

    /// Emits one event to a collector that answers [`PARTIAL_SUCCESS`] and
    /// flushes it counting `refusal`: whether the flush reports it accepted, and
    /// how many requests the collector got.
    async fn flush_partial_success(refusal: Refusal) -> (bool, usize) {
        let (endpoint, mut rx) =
            collector_answering(axum::http::StatusCode::OK, PARTIAL_SUCCESS).await;
        let config = test_config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint)]);
        let pipeline = Arc::new(build_pipeline(&config, None).unwrap());
        let refused_before = pipeline.exports.refused(refusal);
        emit(&pipeline.logger, "llm usage aggregated", None, None);
        let accepted = flush_pipeline(pipeline, refusal, refused_before).await;
        let mut requests = 0;
        while rx.try_recv().is_ok() {
            requests += 1;
        }
        (accepted, requests)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_event_the_collector_accepts_is_reported_accepted() {
        assert!(accepted_by(axum::http::StatusCode::OK, "{}").await);
        assert!(
            accepted_by(
                axum::http::StatusCode::OK,
                r#"{"partialSuccess":{"rejectedLogRecords":"0"}}"#
            )
            .await
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_event_the_collector_refuses_is_reported_not_accepted() {
        assert!(!accepted_by(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "{}").await);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_partial_success_that_rejects_records_is_reported_not_accepted() {
        assert!(!accepted_by(axum::http::StatusCode::OK, PARTIAL_SUCCESS).await);
        assert!(
            !accepted_by(
                axum::http::StatusCode::OK,
                r#"{"partialSuccess":{"rejectedLogRecords":1}}"#
            )
            .await
        );
        // The collector stored the batch's other records, so it is not sent again.
        assert_eq!(flush_partial_success(Refusal::AnyRecord).await, (false, 1));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_partial_success_counts_as_stored_for_a_whole_batch_flush() {
        // `usage_telemetry` moves its mark on this answer, and does not send the
        // records the collector stored again.
        assert_eq!(flush_partial_success(Refusal::WholeBatch).await, (true, 1));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_export_that_fails_before_the_flush_starts_is_still_reported() {
        let (endpoint, _rx) =
            collector_answering(axum::http::StatusCode::INTERNAL_SERVER_ERROR, "{}").await;
        let config = test_config(&[("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint)]);
        let pipeline = Arc::new(build_pipeline(&config, None).unwrap());
        // The count is read before the event is queued, as `emit_and_flush` does.
        let refused_before = pipeline.exports.refused(Refusal::AnyRecord);
        emit(&pipeline.logger, "feedback sent", None, None);
        // The batch processor exports, and fails, before the flush starts.
        let exporting = Arc::clone(&pipeline);
        let _ = tokio::task::spawn_blocking(move || exporting.provider.force_flush()).await;
        assert!(pipeline.exports.refused(Refusal::AnyRecord) > refused_before);
        assert!(!flush_pipeline(pipeline, Refusal::AnyRecord, refused_before).await);
    }

    #[test]
    fn reaches_the_prism_team_only_through_the_baked_in_endpoint() {
        let team = "https://otel.example.com";
        let config = |endpoint: &str| {
            test_config(&[
                ("OTEL_EXPORTER_OTLP_ENDPOINT", endpoint),
                ("PRISM_TEAM_OTLP_ENDPOINT", team),
            ])
        };
        assert!(reaches_prism_team_for(&config(team)));
        assert!(!reaches_prism_team_for(&config(
            "https://collector.operator.example"
        )));
        assert!(!reaches_prism_team_for(&config("")));
        assert!(!reaches_prism_team_for(&test_config(&[])));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn exports_an_event_as_an_otlp_json_log_record() {
        let (endpoint, mut rx) = collector().await;
        let config = test_config(&[
            ("OTEL_EXPORTER_OTLP_ENDPOINT", &endpoint),
            ("OTEL_EXPORTER_OTLP_API_KEY", "key-1"),
            ("DEPLOYMENT_ENVIRONMENT", "staging"),
        ]);
        let pipeline = build_pipeline(&config, Some("deploy-1")).unwrap();
        let mut props = IndexMap::new();
        props.insert("feedback.rating".to_string(), "up".to_string());
        emit(
            &pipeline.logger,
            "message feedback",
            Some("user-123"),
            Some(props),
        );
        tokio::task::spawn_blocking(move || pipeline.provider.shutdown())
            .await
            .unwrap()
            .unwrap();

        let (api_key, body) = rx.recv().await.expect("one export");
        assert_eq!(api_key, "key-1");
        let resource_logs = &body["resourceLogs"][0];
        let resource: HashMap<String, Value> = resource_logs["resource"]["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| (a["key"].as_str().unwrap().to_string(), a["value"].clone()))
            .collect();
        assert_eq!(
            resource["service.name"],
            serde_json::json!({ "stringValue": "prism-agent-runtime" })
        );
        assert_eq!(
            resource["deployment.environment.name"],
            serde_json::json!({ "stringValue": "staging" })
        );
        assert_eq!(
            resource["deployment.id"],
            serde_json::json!({ "stringValue": "deploy-1" })
        );
        let scope_logs = &resource_logs["scopeLogs"][0];
        assert_eq!(scope_logs["scope"]["name"], "product-telemetry");
        let record = &scope_logs["logRecords"][0];
        assert_eq!(record["eventName"], "message feedback");
        assert_eq!(
            record["body"],
            serde_json::json!({ "stringValue": "message feedback" })
        );
        assert_eq!(record["severityNumber"], 9);
        assert_eq!(record["severityText"], "INFO");
        let keys: Vec<&str> = record["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["key"].as_str().unwrap())
            .collect();
        assert_eq!(keys, vec!["feedback.rating", "event.id", "user.id"]);
        assert_eq!(
            record["attributes"][2]["value"],
            serde_json::json!({ "stringValue": "user-123" })
        );
    }

    #[test]
    fn omits_user_id_when_unknown() {
        for user in [None, Some(""), Some(LOCAL_OWNER_USER_ID)] {
            let attributes = record_attributes(user, None);
            let keys: Vec<&str> = attributes.keys().map(String::as_str).collect();
            assert_eq!(keys, vec!["event.id"]);
        }
    }

    #[test]
    fn event_ids_are_uuid_v7() {
        let attributes = record_attributes(Some("user-1"), None);
        let id = uuid::Uuid::parse_str(&attributes["event.id"]).unwrap();
        assert_eq!(id.get_version_num(), 7);
    }

    #[test]
    fn interns_each_event_name_once() {
        let a = interned_event_name("update available");
        let b = interned_event_name(&String::from("update available"));
        assert!(std::ptr::eq(a, b));
    }

    #[test]
    fn langfuse_options_are_empty_while_langfuse_is_off() {
        let options = langfuse_telemetry("probe", None, None);
        assert!(options.runtime_context.is_none());
        assert!(options.experimental_telemetry.is_none());
        assert!(
            langfuse_embed_telemetry("probe")
                .experimental_telemetry
                .is_none()
        );
    }
}
