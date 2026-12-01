//! Compiles extensions and runs each call in a fresh instance, with a memory limit
//! and an execution budget. An instance lives for one call, or for one streamed
//! model call, so calls never wait for each other.

use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;

use wasmtime::component::{Component, Linker};
use wasmtime::{Config, Engine, Store};

use super::host::{CallScope, Extension, ExtensionPre, HostState};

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

/// Compiles `bytes` and resolves its imports, off the async threads. Fails for a
/// component that imports something this runtime does not provide.
pub async fn compile(bytes: Vec<u8>) -> anyhow::Result<ExtensionPre<HostState>> {
    tokio::task::spawn_blocking(move || {
        let component = Component::new(&ENGINE, &bytes)
            .map_err(|err| anyhow::anyhow!("the component does not compile: {err}"))?;
        let pre = LINKER.instantiate_pre(&component).map_err(|err| {
            anyhow::anyhow!("the component does not match this Prism's interface: {err}")
        })?;
        ExtensionPre::new(pre).map_err(|err| {
            anyhow::anyhow!("the component does not export the extension world: {err}")
        })
    })
    .await?
}

/// One instance, ready for a call.
pub struct Instance {
    pub store: Store<HostState>,
    pub bindings: Extension,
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

pub async fn instantiate(
    pre: &ExtensionPre<HostState>,
    scope: CallScope,
) -> anyhow::Result<Instance> {
    let mut store = Store::new(&ENGINE, HostState::new(scope));
    store.limiter(|state| state.limits());
    store.set_fuel(CALL_FUEL)?;
    store.fuel_async_yield_interval(Some(YIELD_INTERVAL))?;
    let bindings = pre.instantiate_async(&mut store).await?;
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
