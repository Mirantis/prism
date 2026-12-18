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
pub mod conversation;
mod details;
mod error;
mod exports;
pub mod http;
pub mod log;
pub mod model;
pub mod pages;
mod sessions;
pub mod store;
pub mod websocket;

#[doc(hidden)]
pub use details::Details;
pub use details::{Hook, INTERFACE, PageSpec, Schedule, ToolSpec, TriggerSpec};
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

/// Tools the agent can call. [`ToolSpec`] declares each one.
pub mod tools {
    pub use crate::bindings::exports::prism::extension::tools::{CallContext, Image, ToolResult};
}

/// Checks of the agent's tool calls and their results.
pub mod tool_policy {
    pub use crate::bindings::exports::prism::extension::tool_policy::{
        Decision, PromptSource, ToolCall,
    };
}

/// The hooks around the agent's work. [`Hook`] names each one.
pub mod hooks {
    pub use crate::bindings::exports::prism::extension::hooks::{
        PromptDecision, ResultAction, Source, ToolCall, ToolDecision, ToolProfile,
    };
}

/// Outside events that start agent work. [`TriggerSpec`] declares each
/// trigger.
pub mod triggers {
    pub use crate::bindings::exports::prism::extension::triggers::{Batch, Event, WebhookRequest};
    pub use crate::http::Header;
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

    /// Runs one of the tools that [`export!`] declares. `arguments` is a JSON
    /// object that matches the tool's parameters. An error reaches the model
    /// as the tool's error.
    fn call_tool(
        tool: String,
        arguments: String,
        context: tools::CallContext,
    ) -> Result<tools::ToolResult, Error> {
        let _ = (arguments, context);
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown tool: {tool}"),
        ))
    }

    /// Checks a tool call before it runs. Prism calls it for every call the
    /// agent makes when [`export!`] declares `tool_policy = true`.
    fn check_tool_call(call: tool_policy::ToolCall) -> tool_policy::Decision {
        let _ = call;
        tool_policy::Decision::Pass
    }

    /// The text to store in place of a tool result's text, or `None` to keep
    /// it. Prism calls it for every result when [`export!`] declares
    /// `result_filter = true`.
    fn filter_tool_result(tool: String, conversation_id: String, text: String) -> Option<String> {
        let _ = (tool, conversation_id, text);
        None
    }

    /// Text the model reads before the first model request of a new
    /// conversation. Prism calls it when [`export!`] lists
    /// [`Hook::ConversationStart`].
    fn conversation_start(conversation_id: String) -> Option<String> {
        let _ = conversation_id;
        None
    }

    /// Checks a message from the person or from another agent before Prism
    /// stores it. Prism calls it when [`export!`] lists [`Hook::PromptSubmit`].
    fn prompt_submit(
        conversation_id: String,
        text: String,
        source: hooks::Source,
    ) -> hooks::PromptDecision {
        let _ = (conversation_id, text, source);
        hooks::PromptDecision::Pass
    }

    /// Checks a tool call before it runs. Prism calls it when [`export!`]
    /// lists [`Hook::BeforeTool`].
    fn before_tool(call: hooks::ToolCall) -> hooks::ToolDecision {
        let _ = call;
        hooks::ToolDecision::Pass
    }

    /// Sees a tool's result, as JSON, before Prism stores it. Prism calls it
    /// when [`export!`] lists [`Hook::AfterTool`].
    fn after_tool(call: hooks::ToolCall, result: String, is_error: bool) -> hooks::ResultAction {
        let _ = (call, result, is_error);
        hooks::ResultAction::Pass
    }

    /// A reason for the agent to continue after a turn, or `None` to let it
    /// stop. Prism calls it when [`export!`] lists [`Hook::TurnEnd`].
    fn turn_end(
        conversation_id: String,
        source: hooks::Source,
        continuation: bool,
    ) -> Option<String> {
        let _ = (conversation_id, source, continuation);
        None
    }

    /// The events of a polled trigger since `cursor`, the cursor of the last
    /// batch. `cursor` is `None` on the first poll.
    fn poll_trigger(trigger: String, cursor: Option<String>) -> Result<triggers::Batch, Error> {
        let _ = cursor;
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown trigger: {trigger}"),
        ))
    }

    /// Checks a request to a webhook trigger's URL and reads its events. An
    /// error answers the sender 401.
    fn verify_trigger(
        trigger: String,
        request: triggers::WebhookRequest,
    ) -> Result<Vec<triggers::Event>, Error> {
        let _ = request;
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown trigger: {trigger}"),
        ))
    }

    /// Runs on the same instance while enabled. Return the delay in milliseconds
    /// until the next step. An error restarts the worker on a fresh instance.
    fn worker_step() -> Result<u32, Error> {
        Err(Error::new(ErrorCode::Internal, "Implement worker_step"))
    }

    /// Draws one of the pages that [`export!`] declares: a UI spec as JSON,
    /// `{"root": "<id>", "elements": {"<id>": {...}}}`, in the catalog of the
    /// agent's `show_ui` tool. Prism calls it when the page opens and after
    /// each [`pages::refresh`] and at the interval in [`PageSpec::refresh_seconds`].
    fn render_page(page: String) -> Result<String, Error> {
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown page: {page}"),
        ))
    }

    /// Handles the press of the button `element_id` on `page`. The page draws
    /// again afterwards.
    fn press_page(page: String, element_id: String) -> Result<(), Error> {
        let _ = element_id;
        Err(Error::new(
            ErrorCode::InvalidInput,
            format!("unknown page: {page}"),
        ))
    }
}
