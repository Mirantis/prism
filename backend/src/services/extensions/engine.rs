//! Compiles extensions and runs each call in a fresh instance, with a memory limit
//! and an execution budget. Streams, sessions and background workers keep their
//! instance between steps.

use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;

use wasmtime::component::{Component, InstancePre, Linker};
use wasmtime::{Config, Engine, Store};

use super::details::ExtensionDetails;

use super::host::{
    CallScope, Extension, HostState, commands, embeddings, hooks, llm, pages, realtime,
    tool_policy, tools, triggers, worker,
};

/// The WebAssembly instructions one call may run: about five seconds of CPU.
/// Time spent waiting on a host call costs nothing.
pub const CALL_FUEL: u64 = 5_000_000_000;

/// How often a long call yields to the async runtime.
const YIELD_INTERVAL: u64 = 10_000_000;

/// The wall-clock limit of the calls made when an extension loads, of a command and
/// of an embedding. Fuel counts no time spent waiting in a host call, so this is what
/// ends a call that waits on a host that never answers.
pub const CALL_DEADLINE: Duration = Duration::from_secs(120);

/// The wall-clock limit of one step of a streamed model call or a realtime session.
pub const STEP_DEADLINE: Duration = Duration::from_secs(600);

/// A call that ran past its wall-clock limit.
#[derive(Debug)]
struct DeadlinePassed(Duration);

impl std::fmt::Display for DeadlinePassed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the extension did not finish within {} seconds",
            self.0.as_secs()
        )
    }
}

impl std::error::Error for DeadlinePassed {}

/// `call`, failed when it runs longer than `limit`. A call that fails this way leaves
/// its instance unusable, so the caller drops the instance.
pub async fn within<T>(
    limit: Duration,
    call: impl Future<Output = wasmtime::Result<T>>,
) -> wasmtime::Result<T> {
    match tokio::time::timeout(limit, call).await {
        Ok(result) => result,
        Err(_) => Err(wasmtime::Error::new(DeadlinePassed(limit))),
    }
}

static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let mut config = Config::new();
    config.wasm_component_model(true);
    config.consume_fuel(true);
    Engine::new(&config).expect("the extension engine builds")
});

static LINKER: LazyLock<Linker<HostState>> = LazyLock::new(|| {
    let mut linker = Linker::new(&ENGINE);
    wasmtime_wasi::p2::add_to_linker_async(&mut linker).expect("WASI links");
    Extension::add_to_linker::<HostState, wasmtime::component::HasSelf<HostState>>(
        &mut linker,
        |state| state,
    )
    .expect("the extension world links");
    linker
});

/// A compiled component with its imports resolved and its exports found.
pub struct Prepared {
    pre: InstancePre<HostState>,
    exports: ExportIndices,
}

impl Prepared {
    /// Fails when `details` declare a feature whose interface the component does not
    /// export, so the extension is refused at load instead of failing every call.
    pub fn check_exports(&self, details: &ExtensionDetails) -> anyhow::Result<()> {
        let exports = &self.exports;
        let features = [
            ("tools", !details.tools.is_empty(), exports.tools.is_some()),
            (
                "tool-policy",
                details.tool_policy || details.result_filter,
                exports.tool_policy.is_some(),
            ),
            (
                "triggers",
                !details.triggers.is_empty(),
                exports.triggers.is_some(),
            ),
            ("worker", details.worker, exports.worker.is_some()),
            ("pages", !details.pages.is_empty(), exports.pages.is_some()),
            ("hooks", !details.hooks.is_empty(), exports.hooks.is_some()),
        ];
        for (interface, declared, exported) in features {
            if declared && !exported {
                anyhow::bail!(
                    "the extension declares {interface} but does not export the `{interface}` interface"
                );
            }
        }
        Ok(())
    }
}

/// Where each export is. The interfaces of 1.0.0 are required; the ones a later
/// minor version added are `None` in a component built before them. Name lookup is
/// semver-aware, so a 1.0.0 export satisfies a 1.1.0 interface it did not change.
struct ExportIndices {
    commands: commands::GuestIndices,
    llm: llm::GuestIndices,
    embeddings: embeddings::GuestIndices,
    realtime: realtime::GuestIndices,
    tools: Option<tools::GuestIndices>,
    tool_policy: Option<tool_policy::GuestIndices>,
    triggers: Option<triggers::GuestIndices>,
    worker: Option<worker::GuestIndices>,
    pages: Option<pages::GuestIndices>,
    hooks: Option<hooks::GuestIndices>,
}

impl ExportIndices {
    fn new(pre: &InstancePre<HostState>) -> wasmtime::Result<Self> {
        Ok(Self {
            commands: commands::GuestIndices::new(pre)?,
            llm: llm::GuestIndices::new(pre)?,
            embeddings: embeddings::GuestIndices::new(pre)?,
            realtime: realtime::GuestIndices::new(pre)?,
            tools: tools::GuestIndices::new(pre).ok(),
            tool_policy: tool_policy::GuestIndices::new(pre).ok(),
            triggers: triggers::GuestIndices::new(pre).ok(),
            worker: worker::GuestIndices::new(pre).ok(),
            pages: pages::GuestIndices::new(pre).ok(),
            hooks: hooks::GuestIndices::new(pre).ok(),
        })
    }

    fn load(
        &self,
        store: &mut Store<HostState>,
        instance: &wasmtime::component::Instance,
    ) -> wasmtime::Result<Bindings> {
        Ok(Bindings {
            commands: self.commands.load(&mut *store, instance)?,
            llm: self.llm.load(&mut *store, instance)?,
            embeddings: self.embeddings.load(&mut *store, instance)?,
            realtime: self.realtime.load(&mut *store, instance)?,
            tools: self
                .tools
                .as_ref()
                .map(|index| index.load(&mut *store, instance))
                .transpose()?,
            tool_policy: self
                .tool_policy
                .as_ref()
                .map(|index| index.load(&mut *store, instance))
                .transpose()?,
            triggers: self
                .triggers
                .as_ref()
                .map(|index| index.load(&mut *store, instance))
                .transpose()?,
            worker: self
                .worker
                .as_ref()
                .map(|index| index.load(&mut *store, instance))
                .transpose()?,
            pages: self
                .pages
                .as_ref()
                .map(|index| index.load(&mut *store, instance))
                .transpose()?,
            hooks: self
                .hooks
                .as_ref()
                .map(|index| index.load(&mut *store, instance))
                .transpose()?,
        })
    }
}

/// An instance's exports.
pub struct Bindings {
    commands: commands::Guest,
    llm: llm::Guest,
    embeddings: embeddings::Guest,
    realtime: realtime::Guest,
    tools: Option<tools::Guest>,
    tool_policy: Option<tool_policy::Guest>,
    triggers: Option<triggers::Guest>,
    worker: Option<worker::Guest>,
    pages: Option<pages::Guest>,
    hooks: Option<hooks::Guest>,
}

impl Bindings {
    pub fn prism_extension_commands(&self) -> &commands::Guest {
        &self.commands
    }

    pub fn prism_extension_llm(&self) -> &llm::Guest {
        &self.llm
    }

    pub fn prism_extension_embeddings(&self) -> &embeddings::Guest {
        &self.embeddings
    }

    pub fn prism_extension_realtime(&self) -> &realtime::Guest {
        &self.realtime
    }

    pub fn prism_extension_tools(&self) -> anyhow::Result<&tools::Guest> {
        self.tools.as_ref().ok_or_else(missing_export)
    }

    pub fn prism_extension_tool_policy(&self) -> anyhow::Result<&tool_policy::Guest> {
        self.tool_policy.as_ref().ok_or_else(missing_export)
    }

    pub fn prism_extension_triggers(&self) -> anyhow::Result<&triggers::Guest> {
        self.triggers.as_ref().ok_or_else(missing_export)
    }

    pub fn prism_extension_worker(&self) -> anyhow::Result<&worker::Guest> {
        self.worker.as_ref().ok_or_else(missing_export)
    }

    pub fn prism_extension_pages(&self) -> anyhow::Result<&pages::Guest> {
        self.pages.as_ref().ok_or_else(missing_export)
    }

    pub fn prism_extension_hooks(&self) -> anyhow::Result<&hooks::Guest> {
        self.hooks.as_ref().ok_or_else(missing_export)
    }
}

fn missing_export() -> anyhow::Error {
    anyhow::anyhow!("the extension was built for an interface without this feature")
}

/// Compiles `bytes` and resolves its imports, off the async threads. Fails for a
/// component that imports something this runtime does not provide.
pub async fn compile(bytes: Vec<u8>) -> anyhow::Result<Prepared> {
    tokio::task::spawn_blocking(move || {
        let component = Component::new(&ENGINE, &bytes)
            .map_err(|err| anyhow::anyhow!("the component does not compile: {err}"))?;
        let pre = LINKER.instantiate_pre(&component).map_err(|err| {
            anyhow::anyhow!("the component does not match this Prism's interface: {err}")
        })?;
        let exports = ExportIndices::new(&pre).map_err(|err| {
            anyhow::anyhow!("the component does not export the extension world: {err}")
        })?;
        Ok(Prepared { pre, exports })
    })
    .await?
}

/// One instance, ready for a call.
pub struct Instance {
    pub store: Store<HostState>,
    pub bindings: Bindings,
}

impl Instance {
    /// Gives the instance a fresh budget before each call into it.
    pub fn refuel(&mut self) -> wasmtime::Result<()> {
        self.store.set_fuel(CALL_FUEL)?;
        Ok(())
    }

    /// `err` as the user reads it: the trap, and what the instance wrote to
    /// standard error, such as a panic message.
    pub fn describe(&self, err: wasmtime::Error) -> anyhow::Error {
        describe_trap(&err, &self.store.data().stderr())
    }
}

pub async fn instantiate(prepared: &Prepared, scope: CallScope) -> anyhow::Result<Instance> {
    let mut store = Store::new(&ENGINE, HostState::new(scope));
    store.limiter(|state| state.limits());
    store.set_fuel(CALL_FUEL)?;
    store.fuel_async_yield_interval(Some(YIELD_INTERVAL))?;
    let instance = prepared.pre.instantiate_async(&mut store).await?;
    let bindings = prepared.exports.load(&mut store, &instance)?;
    Ok(Instance { store, bindings })
}

/// `timeout` for a call that ran past its budget or its deadline, else `trap`: the
/// `extension failed` event's failure kind.
pub fn failure_kind(err: &wasmtime::Error) -> &'static str {
    if is_out_of_fuel(err) || err.downcast_ref::<DeadlinePassed>().is_some() {
        "timeout"
    } else {
        "trap"
    }
}

fn is_out_of_fuel(err: &wasmtime::Error) -> bool {
    err.downcast_ref::<wasmtime::Trap>()
        .is_some_and(|trap| *trap == wasmtime::Trap::OutOfFuel)
}

fn describe_trap(err: &wasmtime::Error, stderr: &str) -> anyhow::Error {
    let summary = if is_out_of_fuel(err) {
        "the extension ran past its execution limit".to_string()
    } else if let Some(deadline) = err.downcast_ref::<DeadlinePassed>() {
        deadline.to_string()
    } else {
        format!("the extension failed: {err}")
    };
    if stderr.is_empty() {
        anyhow::anyhow!(summary)
    } else {
        anyhow::anyhow!("{summary}: {stderr}")
    }
}
