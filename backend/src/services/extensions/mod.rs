//! Prism Extensions: WebAssembly components that add slash commands, LLM providers
//! embedding providers, realtime providers, web UI pages and hooks.
//! `extensions/wit/extension.wit` is the interface and `docs/extension-api.md`
//! describes it. Extensions run only in this process.

pub mod conversation_host;
pub mod details;
pub mod embedding_adapter;
pub mod engine;
pub mod extension_service;
pub mod extension_tools;
pub mod hooks;
pub mod host;
pub mod http_host;
pub mod kv_store;
pub mod llm_adapter;
pub mod model_host;
pub mod page_service;
pub mod realtime_adapter;
pub mod state_store;
pub mod tool_hooks;
pub mod tool_profiles;
pub mod trigger_service;
pub mod websocket_host;
mod worker;
