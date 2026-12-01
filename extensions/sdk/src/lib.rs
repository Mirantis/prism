//! Build a Prism Extension in Rust.
//!
//! Implement [`Extension`] for a type, then name the type in [`export!`]:
//!
//! ```ignore
//! use prism_extension::commands::{Command, Invocation, Outcome};
//! use prism_extension::{Error, Extension};
//!
//! struct Hello;
//!
//! impl Extension for Hello {
//!     fn commands() -> Vec<Command> {
//!         vec![Command {
//!             name: "hello".into(),
//!             description: "Greets someone".into(),
//!             argument_hint: Some("[name]".into()),
//!         }]
//!     }
//!
//!     fn run_command(invocation: Invocation) -> Result<Outcome, Error> {
//!         Ok(Outcome::Reply(format!("Hello, {}!", invocation.arguments)))
//!     }
//! }
//!
//! prism_extension::export!(Hello, name = "Hello command");
//! ```
//!
//! Build it with `cargo build --release --target wasm32-wasip2`.

pub mod bindings;
mod details;
mod error;
mod exports;
pub mod http;
pub mod log;
mod sessions;
pub mod store;
pub mod websocket;

#[doc(hidden)]
pub use details::Details;
pub use details::INTERFACE;
pub use error::require_env;
#[doc(hidden)]
pub use exports::Exports;

pub use bindings::prism::extension::types::{Error, ErrorCode};

/// Slash commands.
pub mod commands {
    pub use crate::bindings::exports::prism::extension::commands::{Command, Invocation, Outcome};
}

/// LLM providers.
pub mod llm {
    pub use crate::bindings::exports::prism::extension::llm::{
        ChatEvent, ChatRequest, File, Finish, FinishReason, JsonFormat, Message, Part, Provider,
        ReasoningEffort, ResponseFormat, Role, Tool, ToolCall, ToolChoice, ToolResult, Usage,
    };
    pub use crate::exports::ChatStream;
}

/// Embedding providers.
pub mod embeddings {
    pub use crate::bindings::exports::prism::extension::embeddings::{
        EmbedRequest, EmbedResponse, Provider,
    };
}

/// Realtime voice and dictation providers.
pub mod realtime {
    pub use crate::bindings::exports::prism::extension::realtime::{
        DictationConfig, DictationEvent, DictationInput, DictationResult, Function, FunctionCall,
        FunctionResult, Provider, Usage, VoiceConfig, VoiceEvent, VoiceInput,
    };
    pub use crate::sessions::{DictationHandler, DictationSession, VoiceHandler, VoiceSession};
}

/// What an extension provides. Implement only the methods for what it
/// provides; the others report that the extension has none.
pub trait Extension {
    /// The slash commands. Prism calls it once per load.
    fn commands() -> Vec<commands::Command> {
        Vec::new()
    }

    /// Runs one of the slash commands.
    fn run_command(invocation: commands::Invocation) -> Result<commands::Outcome, Error> {
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown command: {}", invocation.name),
        ))
    }

    /// The LLM providers. Prism calls it once per load.
    fn llm_providers() -> Vec<llm::Provider> {
        Vec::new()
    }

    /// Starts one model call.
    fn chat(request: llm::ChatRequest) -> Result<llm::ChatStream, Error> {
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown LLM provider: {}", request.provider),
        ))
    }

    /// The embedding providers. Prism calls it once per load.
    fn embedding_providers() -> Vec<embeddings::Provider> {
        Vec::new()
    }

    /// Embeds the inputs.
    fn embed(request: embeddings::EmbedRequest) -> Result<embeddings::EmbedResponse, Error> {
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown embedding provider: {}", request.provider),
        ))
    }

    /// The realtime providers. Prism calls it once per load.
    fn realtime_providers() -> Vec<realtime::Provider> {
        Vec::new()
    }

    /// Opens one voice session.
    fn open_voice(config: realtime::VoiceConfig) -> Result<realtime::VoiceSession, Error> {
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown realtime provider: {}", config.provider),
        ))
    }

    /// Opens one dictation.
    fn open_dictation(
        config: realtime::DictationConfig,
    ) -> Result<realtime::DictationSession, Error> {
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown realtime provider: {}", config.provider),
        ))
    }
}
