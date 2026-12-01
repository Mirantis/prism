//! The generated `Guest` traits, implemented over an [`Extension`].

use std::cell::RefCell;
use std::marker::PhantomData;

use crate::bindings::exports::prism::extension::{commands, embeddings, llm, realtime};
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

/// Makes a type that implements [`Extension`] the component's exports, and
/// writes the extension details into the `prism-extension` custom section.
///
/// ```ignore
/// prism_extension::export!(
///     MyExtension,
///     name = "Display name",
///     hosts = ["api.example.com", "$EXAMPLE_URL"],
///     env = ["EXAMPLE_URL", "EXAMPLE_API_KEY"],
/// );
/// ```
///
/// `name`, `hosts` and `env` are optional and come in this order. `name`
/// defaults to the package name, which is also the extension's id. The
/// version, authors, license, repository and description come from
/// `Cargo.toml`.
#[macro_export]
macro_rules! export {
    (
        $extension:ty
        $(, name = $name:expr)?
        $(, hosts = [$($host:expr),* $(,)?])?
        $(, env = [$($env:expr),* $(,)?])?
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
