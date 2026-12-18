//! The `prism:extension` world as wasmtime bindings, and the host side of every
//! import: the log, the key-value store, outbound HTTP and WebSocket connections,
//! the agent's model, the conversation of the call and the refresh of a page.
//! WASI gives an extension its declared environment variables, clocks and random
//! numbers, and nothing that reaches files, processes or sockets.

use std::sync::Arc;
use std::time::Duration;

use wasmtime::ResourceLimiter;
use wasmtime::component::{Resource, ResourceTable};
use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

use super::http_host::{self, HostAllowlist, HttpResponse, OutboundRequest};
use super::page_service::PAGE_SERVICE;
use super::websocket_host::{self, WsConnection, WsMessage};
use super::{conversation_host, kv_store, model_host};
use crate::services::task_notification_service::TaskNotificationTarget;
use crate::{log_debug, log_error, log_info, log_warn};

wasmtime::component::bindgen!({
    path: "../extensions/wit",
    world: "extension",
    imports: { default: async },
    exports: { default: async },
    with: {
        "prism:extension/http.response": crate::services::extensions::http_host::HttpResponse,
        "prism:extension/websocket.connection": crate::services::extensions::websocket_host::WsConnection,
    },
});

pub use exports::prism::extension::{
    commands, embeddings, hooks, llm, pages, realtime, tool_policy, tools, triggers, worker,
};
pub use prism::extension::types::{Error as ExtensionError, ErrorCode};
pub use prism::extension::{conversation, model, page_refresh};

/// A provider call's error as the model-call layer reads it. `rate-limited` and
/// `unavailable` become a retryable `ApiCallError`, so the call backs off and retries
/// as a built-in vendor's does.
pub fn provider_error(kind: &str, provider: &str, err: ExtensionError) -> anyhow::Error {
    let message = format!(
        "the extension's {kind} provider failed ({:?}): {}",
        err.code, err.message
    );
    let status = match err.code {
        ErrorCode::RateLimited => 429,
        ErrorCode::Unavailable => 503,
        _ => return anyhow::anyhow!(message),
    };
    crate::ai::errors::ApiCallError::new(
        message,
        format!("{}{provider}", crate::config::EXTENSION_PROVIDER_PREFIX),
        serde_json::Value::Null,
        Some(status),
        None,
        None,
    )
    .into()
}

/// The most memory one instance may grow to, all its linear memories together.
pub const MEMORY_LIMIT_BYTES: usize = 64 * 1024 * 1024;

/// The most core instances, tables and memories one component instance may create.
/// A component built with `cargo component` or `wasm32-wasip2` creates a few of each.
const INSTANCES_LIMIT: usize = 100;

/// The most elements one table may grow to.
const TABLE_ELEMENTS_LIMIT: usize = 100_000;

/// How much of an instance's standard error a failure report keeps.
const STDERR_CAPACITY: usize = 4096;

/// What one call into an extension can reach.
#[derive(Clone)]
pub struct CallScope {
    pub extension_id: String,
    pub allowlist: Arc<HostAllowlist>,
    /// The declared environment variables that are set.
    pub env: Arc<Vec<(String, String)>>,
    /// The details declare access to the agent's model.
    pub model: bool,
    /// The names of the pages the details declare.
    pub pages: Arc<Vec<String>>,
}

/// The data of one store: one instance of one extension.
pub struct HostState {
    scope: CallScope,
    /// The conversation Prism handed the extension in this call, the only one
    /// `conversation` may reach.
    conversation: Option<TaskNotificationTarget>,
    wasi: WasiCtx,
    table: ResourceTable,
    limits: TotalMemoryLimiter,
    stderr: MemoryOutputPipe,
}

/// Limits a store by the memory of all its linear memories together, since a
/// component can define more than one.
#[derive(Default)]
pub struct TotalMemoryLimiter {
    used: usize,
}

impl ResourceLimiter for TotalMemoryLimiter {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let total = self.used - current + desired;
        if total > MEMORY_LIMIT_BYTES {
            return Ok(false);
        }
        self.used = total;
        Ok(true)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= TABLE_ELEMENTS_LIMIT)
    }

    fn instances(&self) -> usize {
        INSTANCES_LIMIT
    }

    fn tables(&self) -> usize {
        INSTANCES_LIMIT
    }

    fn memories(&self) -> usize {
        INSTANCES_LIMIT
    }
}

impl HostState {
    pub fn new(scope: CallScope) -> Self {
        let stderr = MemoryOutputPipe::new(STDERR_CAPACITY);
        let mut builder = WasiCtx::builder();
        builder.envs(
            &scope
                .env
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str()))
                .collect::<Vec<_>>(),
        );
        builder.stderr(stderr.clone());
        Self {
            scope,
            conversation: None,
            wasi: builder.build(),
            table: ResourceTable::new(),
            limits: TotalMemoryLimiter::default(),
            stderr,
        }
    }

    pub fn limits(&mut self) -> &mut TotalMemoryLimiter {
        &mut self.limits
    }

    /// Hands the instance the conversation of the call it is about to run.
    pub fn set_conversation(&mut self, target: TaskNotificationTarget) {
        self.conversation = Some(target);
    }

    /// The call's conversation, when `conversation_id` names it.
    fn own_conversation(
        &self,
        conversation_id: &str,
    ) -> Result<TaskNotificationTarget, ExtensionError> {
        self.conversation
            .clone()
            .filter(|target| target.thread_id == conversation_id)
            .ok_or_else(|| ExtensionError {
                code: ErrorCode::InvalidInput,
                message: "the conversation is not the one this call runs in".into(),
            })
    }

    /// What the instance wrote to standard error, such as a panic message.
    pub fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.stderr.contents())
            .trim()
            .to_string()
    }
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

impl prism::extension::types::Host for HostState {}

impl model::Host for HostState {
    async fn complete(&mut self, request: model::Request) -> Result<String, ExtensionError> {
        if !self.scope.model {
            return Err(ExtensionError {
                code: ErrorCode::Unauthorized,
                message: "the extension's details do not declare model access".into(),
            });
        }
        model_host::complete(&self.scope.extension_id, request)
            .await
            .map_err(|err| ExtensionError {
                code: ErrorCode::Unavailable,
                message: format!("{err:#}"),
            })
    }
}

impl conversation::Host for HostState {
    async fn notify(
        &mut self,
        conversation_id: String,
        text: String,
    ) -> Result<(), ExtensionError> {
        let target = self.own_conversation(&conversation_id)?;
        conversation_host::notify(&target, &self.scope.extension_id, &text).await
    }

    async fn show_ui(
        &mut self,
        conversation_id: String,
        spec: String,
    ) -> Result<(), ExtensionError> {
        let target = self.own_conversation(&conversation_id)?;
        conversation_host::show_ui(&target, &spec).await
    }
}

impl page_refresh::Host for HostState {
    async fn refresh(&mut self, page: String) -> Result<(), ExtensionError> {
        if !self.scope.pages.contains(&page) {
            return Err(ExtensionError {
                code: ErrorCode::InvalidInput,
                message: format!("the details declare no page `{page}`"),
            });
        }
        PAGE_SERVICE.refresh(&self.scope.extension_id, &page);
        Ok(())
    }
}

impl prism::extension::log::Host for HostState {
    async fn write(&mut self, level: prism::extension::log::Level, message: String) {
        use prism::extension::log::Level;
        let id = &self.scope.extension_id;
        match level {
            Level::Debug => log_debug!("[Extension {id}] {message}"),
            Level::Info => log_info!("[Extension {id}] {message}"),
            Level::Warn => log_warn!("[Extension {id}] {message}"),
            Level::Error => log_error!("[Extension {id}] {message}"),
        }
    }
}

impl prism::extension::store::Host for HostState {
    async fn get(&mut self, key: String) -> Option<Vec<u8>> {
        kv_store::get(&self.scope.extension_id, &key)
            .await
            .unwrap_or_else(|err| {
                log_warn!(
                    "[Extension {}] store read failed: {err}",
                    self.scope.extension_id
                );
                None
            })
    }

    async fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        kv_store::set(&self.scope.extension_id, &key, value)
            .await
            .map_err(|err| err.to_string())
    }

    async fn delete(&mut self, key: String) {
        if let Err(err) = kv_store::delete(&self.scope.extension_id, &key).await {
            log_warn!(
                "[Extension {}] store delete failed: {err}",
                self.scope.extension_id
            );
        }
    }

    async fn keys(&mut self, prefix: String) -> Vec<String> {
        kv_store::keys(&self.scope.extension_id, &prefix)
            .await
            .unwrap_or_else(|err| {
                log_warn!(
                    "[Extension {}] store read failed: {err}",
                    self.scope.extension_id
                );
                Vec::new()
            })
    }
}

impl prism::extension::http::Host for HostState {
    async fn send(
        &mut self,
        request: prism::extension::http::Request,
    ) -> Result<Resource<HttpResponse>, String> {
        let outbound = OutboundRequest {
            method: request.method,
            url: request.url,
            headers: request
                .headers
                .into_iter()
                .map(|h| (h.name, h.value))
                .collect(),
            body: request.body,
            timeout_ms: request.timeout_ms,
        };
        let response = http_host::send(&self.scope.allowlist, outbound)
            .await
            .map_err(|err| format!("{err:#}"))?;
        self.table.push(response).map_err(|err| err.to_string())
    }
}

impl prism::extension::http::HostResponse for HostState {
    async fn status(&mut self, response: Resource<HttpResponse>) -> u16 {
        self.table.get(&response).map(|r| r.status).unwrap_or(0)
    }

    async fn headers(
        &mut self,
        response: Resource<HttpResponse>,
    ) -> Vec<prism::extension::http::Header> {
        let Ok(response) = self.table.get(&response) else {
            return Vec::new();
        };
        response
            .headers
            .iter()
            .map(|(name, value)| prism::extension::http::Header {
                name: name.clone(),
                value: value.clone(),
            })
            .collect()
    }

    async fn read(&mut self, response: Resource<HttpResponse>) -> Result<Option<Vec<u8>>, String> {
        let response = self
            .table
            .get_mut(&response)
            .map_err(|err| err.to_string())?;
        response.read().await.map_err(|err| format!("{err:#}"))
    }

    async fn drop(&mut self, response: Resource<HttpResponse>) -> wasmtime::Result<()> {
        self.table.delete(response)?;
        Ok(())
    }
}

/// The longest one `receive` waits, whatever the extension asks.
const MAX_RECEIVE_WAIT: Duration = Duration::from_secs(60);

impl prism::extension::websocket::Host for HostState {
    async fn connect(
        &mut self,
        url: String,
        headers: Vec<prism::extension::http::Header>,
    ) -> Result<Resource<WsConnection>, String> {
        let headers = headers.into_iter().map(|h| (h.name, h.value)).collect();
        let connection = websocket_host::connect(&self.scope.allowlist, &url, headers)
            .await
            .map_err(|err| format!("{err:#}"))?;
        self.table.push(connection).map_err(|err| err.to_string())
    }
}

impl prism::extension::websocket::HostConnection for HostState {
    async fn send(
        &mut self,
        connection: Resource<WsConnection>,
        message: prism::extension::websocket::Message,
    ) -> Result<(), String> {
        let connection = self
            .table
            .get_mut(&connection)
            .map_err(|err| err.to_string())?;
        let message = match message {
            prism::extension::websocket::Message::Text(text) => WsMessage::Text(text),
            prism::extension::websocket::Message::Binary(bytes) => WsMessage::Binary(bytes),
        };
        connection
            .send(message)
            .await
            .map_err(|err| format!("{err:#}"))
    }

    async fn receive(
        &mut self,
        connection: Resource<WsConnection>,
        timeout_ms: u32,
    ) -> Result<Option<prism::extension::websocket::Message>, String> {
        let connection = self
            .table
            .get_mut(&connection)
            .map_err(|err| err.to_string())?;
        let wait = Duration::from_millis(timeout_ms.into()).min(MAX_RECEIVE_WAIT);
        let message = connection
            .receive(wait)
            .await
            .map_err(|err| format!("{err:#}"))?;
        Ok(message.map(|message| match message {
            WsMessage::Text(text) => prism::extension::websocket::Message::Text(text),
            WsMessage::Binary(bytes) => prism::extension::websocket::Message::Binary(bytes),
        }))
    }

    async fn close(&mut self, connection: Resource<WsConnection>) {
        if let Ok(connection) = self.table.get_mut(&connection) {
            connection.close().await;
        }
    }

    async fn drop(&mut self, connection: Resource<WsConnection>) -> wasmtime::Result<()> {
        let mut connection = self.table.delete(connection)?;
        connection.close().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_every_memory_toward_one_limit() {
        let mut limiter = TotalMemoryLimiter::default();
        let forty_mib = 40 * 1024 * 1024;
        assert!(limiter.memory_growing(0, forty_mib, None).unwrap());
        assert!(!limiter.memory_growing(0, forty_mib, None).unwrap());
        assert!(
            limiter
                .memory_growing(forty_mib, MEMORY_LIMIT_BYTES, None)
                .unwrap()
        );
    }
}
