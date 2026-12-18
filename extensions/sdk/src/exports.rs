//! The generated `Guest` traits, implemented over an [`Extension`].

use std::cell::RefCell;
use std::marker::PhantomData;

use crate::bindings::exports::prism::extension::{
    commands, embeddings, hooks, llm, pages, realtime, tool_policy, tools, triggers, worker,
};
use crate::sessions::{DictationSession, VoiceSession};
use crate::{Error, Extension};

/// One model call's events, read one at a time when Prism asks for the next.
pub struct ChatStream(RefCell<Box<dyn Iterator<Item = Result<llm::ChatEvent, Error>>>>);

impl ChatStream {
    /// A stream over `events`. Its last event is a `finish` event.
    pub fn new(events: impl Iterator<Item = Result<llm::ChatEvent, Error>> + 'static) -> Self {
        Self(RefCell::new(Box::new(events)))
    }
}

impl llm::GuestChatStream for ChatStream {
    fn next(&self) -> Result<Option<llm::ChatEvent>, Error> {
        self.0.borrow_mut().next().transpose()
    }
}

/// The type that [`export!`](crate::export) hands to `wit-bindgen`.
pub struct Exports<E>(PhantomData<E>);

impl<E: Extension> commands::Guest for Exports<E> {
    fn list() -> Vec<commands::Command> {
        E::commands()
    }

    fn run(invocation: commands::Invocation) -> Result<commands::Outcome, Error> {
        E::run_command(invocation)
    }
}

impl<E: Extension> llm::Guest for Exports<E> {
    type ChatStream = ChatStream;

    fn providers() -> Vec<llm::Provider> {
        E::llm_providers()
    }

    fn chat(request: llm::ChatRequest) -> Result<llm::ChatStream, Error> {
        E::chat(request).map(llm::ChatStream::new)
    }
}

impl<E: Extension> embeddings::Guest for Exports<E> {
    fn providers() -> Vec<embeddings::Provider> {
        E::embedding_providers()
    }

    fn embed(request: embeddings::EmbedRequest) -> Result<embeddings::EmbedResponse, Error> {
        E::embed(request)
    }
}

impl<E: Extension> realtime::Guest for Exports<E> {
    type VoiceSession = VoiceSession;
    type DictationSession = DictationSession;

    fn providers() -> Vec<realtime::Provider> {
        E::realtime_providers()
    }

    fn open_voice(config: realtime::VoiceConfig) -> Result<realtime::VoiceSession, Error> {
        E::open_voice(config).map(realtime::VoiceSession::new)
    }

    fn open_dictation(
        config: realtime::DictationConfig,
    ) -> Result<realtime::DictationSession, Error> {
        E::open_dictation(config).map(realtime::DictationSession::new)
    }
}

impl<E: Extension> tools::Guest for Exports<E> {
    fn call(
        tool: String,
        arguments: String,
        context: tools::CallContext,
    ) -> Result<tools::ToolResult, Error> {
        E::call_tool(tool, arguments, context)
    }
}

impl<E: Extension> tool_policy::Guest for Exports<E> {
    fn check(call: tool_policy::ToolCall) -> tool_policy::Decision {
        E::check_tool_call(call)
    }

    fn filter(tool: String, conversation_id: String, text: String) -> Option<String> {
        E::filter_tool_result(tool, conversation_id, text)
    }
}

impl<E: Extension> triggers::Guest for Exports<E> {
    fn poll(trigger: String, cursor: Option<String>) -> Result<triggers::Batch, Error> {
        E::poll_trigger(trigger, cursor)
    }

    fn verify(
        trigger: String,
        request: triggers::WebhookRequest,
    ) -> Result<Vec<triggers::Event>, Error> {
        E::verify_trigger(trigger, request)
    }
}

impl<E: Extension> worker::Guest for Exports<E> {
    fn step() -> Result<u32, Error> {
        E::worker_step()
    }
}

impl<E: Extension> hooks::Guest for Exports<E> {
    fn conversation_start(conversation_id: String) -> Option<String> {
        E::conversation_start(conversation_id)
    }

    fn prompt_submit(
        conversation_id: String,
        text: String,
        source: hooks::Source,
    ) -> hooks::PromptDecision {
        E::prompt_submit(conversation_id, text, source)
    }

    fn before_tool(call: hooks::ToolCall) -> hooks::ToolDecision {
        E::before_tool(call)
    }

    fn after_tool(call: hooks::ToolCall, result: String, is_error: bool) -> hooks::ResultAction {
        E::after_tool(call, result, is_error)
    }

    fn turn_end(
        conversation_id: String,
        source: hooks::Source,
        continuation: bool,
    ) -> Option<String> {
        E::turn_end(conversation_id, source, continuation)
    }
}

impl<E: Extension> pages::Guest for Exports<E> {
    fn render(page: String) -> Result<String, Error> {
        E::render_page(page)
    }

    fn press(page: String, element_id: String) -> Result<(), Error> {
        E::press_page(page, element_id)
    }
}

/// Makes a type that implements [`Extension`] the component's exports, and
/// writes the extension details into the `prism-extension` custom section.
///
/// ```ignore
/// prism_extension::export!(
///     MyExtension,
///     name = "Display name",
///     hosts = ["api.example.com", "$EXAMPLE_URL"],
///     env = ["EXAMPLE_URL", "EXAMPLE_API_KEY"],
///     model = true,
///     tool_policy = true,
///     result_filter = true,
///     prompt = "Use the example tool when the person asks for an example.",
///     tools = TOOLS,
///     triggers = TRIGGERS,
///     pages = PAGES,
///     hooks = [Hook::PromptSubmit, Hook::BeforeTool],
/// );
/// ```
///
/// Every argument after the type is optional, and the arguments come in this
/// order:
///
/// - `name`: the display name. The default is the package name, which is
///   also the extension's id.
/// - `hosts`: the hosts that HTTP and WebSocket calls may reach. `$NAME`
///   stands for the host of the URL in the variable `NAME`.
/// - `env`: the environment variables the extension reads.
/// - `model`: `true` to call [`model::complete`](crate::model::complete).
/// - `tool_policy`: `true` to check every tool call with
///   [`Extension::check_tool_call`].
/// - `result_filter`: `true` to see every tool result with
///   [`Extension::filter_tool_result`].
/// - `prompt`: a section of the system prompt, at most 4000 characters.
/// - `tools`: a `&[ToolSpec]` of the tools that
///   [`Extension::call_tool`] runs.
/// - `triggers`: a `&[TriggerSpec]` of the triggers that
///   [`Extension::poll_trigger`] and [`Extension::verify_trigger`] serve.
/// - `pages`: a `&[PageSpec]` of the web UI pages that
///   [`Extension::render_page`] draws.
/// - `worker`: set to true to run [`Extension::worker_step`] in the background.
/// - `hooks`: the [`Hook`]s Prism calls, each by its method on [`Extension`].
///
/// The version, authors, license, repository and description come from
/// `Cargo.toml`.
///
/// [`ToolSpec`]: crate::ToolSpec
/// [`TriggerSpec`]: crate::TriggerSpec
/// [`PageSpec`]: crate::PageSpec
/// [`Hook`]: crate::Hook
#[macro_export]
macro_rules! export {
    (
        $extension:ty
        $(, name = $name:expr)?
        $(, hosts = [$($host:expr),* $(,)?])?
        $(, env = [$($env:expr),* $(,)?])?
        $(, model = $model:expr)?
        $(, tool_policy = $tool_policy:expr)?
        $(, result_filter = $result_filter:expr)?
        $(, prompt = $prompt:expr)?
        $(, tools = $tools:expr)?
        $(, triggers = $triggers:expr)?
        $(, pages = $pages:expr)?
        $(, worker = $worker:expr)?
        $(, hooks = [$($hook:expr),* $(,)?])?
        $(,)?
    ) => {
        const _: () = {
            const DETAILS: $crate::Details<'static> = $crate::Details {
                id: ::core::env!("CARGO_PKG_NAME"),
                name: {
                    let name: &str = ::core::env!("CARGO_PKG_NAME");
                    $(let name: &str = $name;)?
                    name
                },
                version: ::core::env!("CARGO_PKG_VERSION"),
                authors: ::core::env!("CARGO_PKG_AUTHORS"),
                license: ::core::env!("CARGO_PKG_LICENSE"),
                source: ::core::env!("CARGO_PKG_REPOSITORY"),
                description: ::core::env!("CARGO_PKG_DESCRIPTION"),
                hosts: &[$($($host),*)?],
                env: &[$($($env),*)?],
                model: {
                    let model = false;
                    $(let model: bool = $model;)?
                    model
                },
                tool_policy: {
                    let tool_policy = false;
                    $(let tool_policy: bool = $tool_policy;)?
                    tool_policy
                },
                result_filter: {
                    let result_filter = false;
                    $(let result_filter: bool = $result_filter;)?
                    result_filter
                },
                prompt: {
                    let prompt: &str = "";
                    $(let prompt: &str = $prompt;)?
                    prompt
                },
                tools: {
                    let tools: &[$crate::ToolSpec] = &[];
                    $(let tools: &[$crate::ToolSpec] = $tools;)?
                    tools
                },
                triggers: {
                    let triggers: &[$crate::TriggerSpec] = &[];
                    $(let triggers: &[$crate::TriggerSpec] = $triggers;)?
                    triggers
                },
                worker: {
                    let worker = false;
                    $(let worker: bool = $worker;)?
                    worker
                },
                hooks: &[$($($hook),*)?],
                pages: {
                    let pages: &[$crate::PageSpec] = &[];
                    $(let pages: &[$crate::PageSpec] = $pages;)?
                    pages
                },
            };
            const LEN: usize = {
                DETAILS.check();
                DETAILS.write_json(&mut [])
            };
            #[cfg_attr(target_family = "wasm", unsafe(link_section = "prism-extension"))]
            #[used]
            static DETAILS_SECTION: [u8; LEN] = {
                let mut out = [0; LEN];
                DETAILS.write_json(&mut out);
                out
            };

            type PrismExtensionExports = $crate::Exports<$extension>;
            $crate::bindings::__export_extension_world!(PrismExtensionExports with_types_in $crate::bindings);
        };
    };
}
