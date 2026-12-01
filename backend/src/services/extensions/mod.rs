//! Prism Extensions: WebAssembly components that add slash commands, LLM providers
//! embedding providers and realtime providers. `extensions/wit/extension.wit` is the interface and
//! `docs/extension-api.md` describes it. Extensions run only in this process.

pub mod details;
pub mod embedding_adapter;
pub mod engine;
pub mod extension_service;
pub mod host;
pub mod http_host;
pub mod kv_store;
pub mod llm_adapter;
pub mod realtime_adapter;
pub mod state_store;
pub mod websocket_host;
