//! A code step: JavaScript that QuickJS runs inside the runtime, with no module
//! loader, file system or network of its own. The script reaches the outside only
//! through the functions a [`StepHost`] gives it: the agent's MCP tools, shell
//! commands and posts. A host call blocks the script's thread on the async runtime, so the
//! script reads as `await tools.x(args)` (or `await tools["a__b"](args)`) and the calls run
//! one at a time.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use rquickjs::{Context, Ctx, Function, Module, Object, Promise, Runtime};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;

use crate::support::js;

/// How long a code step may run, its host calls included.
pub const TIME_LIMIT: Duration = Duration::from_secs(5 * 60);
/// The memory the script's heap may use.
pub const MEMORY_LIMIT_BYTES: usize = 64 * 1024 * 1024;
const STACK_LIMIT_BYTES: usize = 1024 * 1024;
const ERROR_CHARS: usize = 1000;

/// The functions a code step calls out to. Each answers the JSON value the script
/// receives, or the message of the error it throws. Each call gets `stop`, which
/// fires at the step's deadline and when the step is stopped. The call ends what it
/// started on that stop, a plugin handler included, and the step waits for the call
/// to end, so nothing a call started outlives its step.
pub trait StepHost: Send + Sync {
    /// Call the MCP tool the agent's tool list names `name`.
    fn call_tool(
        &self,
        name: String,
        args: Value,
        stop: CancellationToken,
    ) -> BoxFuture<'_, Result<Value, String>>;
    /// Run `command`. The host ends it at `deadline` or when the step is stopped and
    /// answers once the command has ended.
    fn shell(
        &self,
        command: String,
        deadline: Instant,
        stop: CancellationToken,
    ) -> BoxFuture<'_, Result<Value, String>>;
    fn post(
        &self,
        target: String,
        text: String,
        stop: CancellationToken,
    ) -> BoxFuture<'_, Result<Value, String>>;
}

/// What the script returned: the step to go to (`None` when it named none) and
/// its output.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeResult {
    pub next: Option<String>,
    pub output: Value,
}

/// The globals a script sees. One line, so a line number in an error is the
/// script's own line plus one.
const PRELUDE: &str = r#"const state = JSON.parse(__prism.state); const __call = (name, ...args) => { const reply = JSON.parse(__prism[name](...args)); if ("error" in reply) throw new Error(reply.error); return reply.ok; }; const tools = new Proxy({}, { get: (_, name) => typeof name !== "string" || name === "then" ? undefined : (args) => __call("tool", name, JSON.stringify(args ?? {})) }); const shell = (command) => __call("shell", String(command)); const post = (target, text) => __call("post", String(target), String(text));"#;

fn source(code: &str) -> String {
    format!(
        "{PRELUDE}\n(async () => {{ const result = await (async () => {{\n{code}\n}})(); return JSON.stringify(result === undefined ? null : result); }})()"
    )
}

/// Why `code` is not a script a code step can run, if it is not. QuickJS compiles the
/// exact source a run evaluates and runs none of it (compile-only, as a module, so it is
/// parsed as strict code), so code that closes the function body early, such as
/// `}); while (true) {} (async function () {`, cannot run while the tool call waits: it
/// runs only in a run, under the run's limits. The compile has a run's memory and stack
/// limits too, and an interrupt handler that stops any code at once.
pub fn compile_error(code: &str) -> Option<String> {
    let compiled = limited_runtime(|| true).and_then(|runtime| {
        let context = Context::full(&runtime)?;
        Ok(context.with(|ctx| {
            Module::declare(ctx.clone(), "code_step", source(code))
                .err()
                .map(|err| exception_text(&ctx, err))
        }))
    });
    compiled.unwrap_or_else(|err| Some(err.to_string()))
}

/// A runtime with a code step's memory and stack limits, which interrupts the
/// script once `stop` says so.
fn limited_runtime(stop: impl Fn() -> bool + Send + 'static) -> rquickjs::Result<Runtime> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(MEMORY_LIMIT_BYTES);
    runtime.set_max_stack_size(STACK_LIMIT_BYTES);
    runtime.set_interrupt_handler(Some(Box::new(stop)));
    Ok(runtime)
}

/// Run `code` once with `state` as its `state` global. Fails with the reason, for
/// the run's notice.
pub async fn run(
    code: &str,
    state: &Value,
    host: Arc<dyn StepHost>,
    abort: CancellationToken,
) -> Result<CodeResult, String> {
    let handle = Handle::current();
    let code = code.to_string();
    let state = state.to_string();
    tokio::task::spawn_blocking(move || run_blocking(&code, state, host, abort, handle))
        .await
        .map_err(|err| format!("The code step stopped: {err}"))?
}

fn run_blocking(
    code: &str,
    state: String,
    host: Arc<dyn StepHost>,
    abort: CancellationToken,
    handle: Handle,
) -> Result<CodeResult, String> {
    let deadline = Instant::now() + TIME_LIMIT;
    let interrupted = Arc::new(AtomicBool::new(false));
    let runtime = {
        let interrupted = interrupted.clone();
        let abort = abort.clone();
        limited_runtime(move || {
            let stop = abort.is_cancelled() || Instant::now() >= deadline;
            if stop {
                interrupted.store(true, Ordering::SeqCst);
            }
            stop
        })
        .map_err(|err| err.to_string())?
    };
    let context = Context::full(&runtime).map_err(|err| err.to_string())?;
    let calls = HostCalls {
        host,
        handle,
        abort: abort.clone(),
        deadline,
    };
    let result = context.with(|ctx| -> Result<String, String> {
        install(&ctx, state, calls).map_err(|err| err.to_string())?;
        let finished = ctx
            .eval::<Promise, _>(source(code))
            .and_then(|promise| promise.finish::<String>());
        finished.map_err(|err| match err {
            rquickjs::Error::WouldBlock => {
                "The code awaited a promise that never settles".to_string()
            }
            err => exception_text(&ctx, err),
        })
    });
    let text = match result {
        Ok(text) => text,
        Err(_) if abort.is_cancelled() => return Err("The code step was stopped".to_string()),
        Err(_) if interrupted.load(Ordering::SeqCst) => {
            return Err(format!(
                "The code ran longer than {} minutes",
                TIME_LIMIT.as_secs() / 60
            ));
        }
        Err(error) if error.contains("out of memory") => {
            return Err(format!(
                "The code used more than {} MB of memory",
                MEMORY_LIMIT_BYTES / 1024 / 1024
            ));
        }
        Err(error) => return Err(error),
    };
    read_result(&text)
}

/// `{ next, output }` from the script's JSON result.
fn read_result(text: &str) -> Result<CodeResult, String> {
    let value: Value = serde_json::from_str(text).map_err(|err| err.to_string())?;
    let Value::Object(mut fields) = value else {
        return Err("The code must return an object: { next, output }".to_string());
    };
    let next = match fields.remove("next") {
        None | Some(Value::Null) => None,
        Some(Value::String(next)) => Some(next),
        Some(_) => return Err("The code returned a next that is not a string".to_string()),
    };
    let output = fields.remove("output").unwrap_or(Value::Null);
    if let Some(extra) = fields.keys().next() {
        return Err(format!(
            "The code returned \"{extra}\"; return only {{ next, output }}"
        ));
    }
    Ok(CodeResult { next, output })
}

/// The host calls as the script's thread makes them.
#[derive(Clone)]
struct HostCalls {
    host: Arc<dyn StepHost>,
    handle: Handle,
    abort: CancellationToken,
    deadline: Instant,
}

impl HostCalls {
    /// Run `call` on the async runtime with a stop that fires at the step's deadline
    /// and on the step's stop, and wait for it to end: dropping it early would leave
    /// its work running. Answers its result and whether the stop fired.
    fn run_to_end<'a>(
        &'a self,
        call: impl FnOnce(CancellationToken) -> BoxFuture<'a, Result<Value, String>>,
    ) -> (Result<Value, String>, bool) {
        let stop = self.abort.child_token();
        let call = call(stop.clone());
        let deadline = tokio::time::Instant::from_std(self.deadline);
        self.handle.block_on(async move {
            let at_deadline = async {
                tokio::time::sleep_until(deadline).await;
                stop.cancel();
                std::future::pending::<()>().await
            };
            let result = tokio::select! {
                result = call => result,
                () = at_deadline => unreachable!("the deadline waits forever once it has stopped the call"),
            };
            (result, stop.is_cancelled())
        })
    }

    /// `call`'s answer, or why the step ended when its stop fired during the call.
    fn wait<'a>(
        &'a self,
        call: impl FnOnce(CancellationToken) -> BoxFuture<'a, Result<Value, String>>,
    ) -> String {
        let (result, stopped) = self.run_to_end(call);
        if !stopped {
            return reply_text(result);
        }
        reply_text(Err(match self.abort.is_cancelled() {
            true => "The code step was stopped".to_string(),
            false => format!(
                "The code ran longer than {} minutes",
                TIME_LIMIT.as_secs() / 60
            ),
        }))
    }
}

fn reply_text(reply: Result<Value, String>) -> String {
    match reply {
        Ok(value) => json!({ "ok": value }).to_string(),
        Err(error) => json!({ "error": error }).to_string(),
    }
}

fn install<'js>(ctx: &Ctx<'js>, state: String, calls: HostCalls) -> rquickjs::Result<()> {
    let prism = Object::new(ctx.clone())?;
    prism.set("state", state)?;
    let tool_calls = calls.clone();
    prism.set(
        "tool",
        Function::new(ctx.clone(), move |name: String, args: String| -> String {
            let args = serde_json::from_str(&args).unwrap_or(Value::Null);
            tool_calls.wait(|stop| tool_calls.host.call_tool(name, args, stop))
        })?,
    )?;
    let shell_calls = calls.clone();
    prism.set(
        "shell",
        Function::new(ctx.clone(), move |command: String| -> String {
            // The command's own answer says whether it timed out.
            let deadline = shell_calls.deadline;
            let (result, _) =
                shell_calls.run_to_end(|stop| shell_calls.host.shell(command, deadline, stop));
            reply_text(result)
        })?,
    )?;
    let post_calls = calls.clone();
    prism.set(
        "post",
        Function::new(ctx.clone(), move |target: String, text: String| -> String {
            post_calls.wait(|stop| post_calls.host.post(target, text, stop))
        })?,
    )?;
    ctx.globals().set("__prism", prism)
}

/// The message and the first stack line of the exception `err` raised.
fn exception_text(ctx: &Ctx<'_>, err: rquickjs::Error) -> String {
    let text = match err {
        rquickjs::Error::Exception => {
            let value = ctx.catch();
            match value.as_exception() {
                Some(exception) => {
                    let message = exception.message().unwrap_or_default();
                    let at = exception
                        .stack()
                        .and_then(|stack| stack.lines().next().map(str::to_string))
                        .unwrap_or_default();
                    format!("{message} {}", js::trim(&at))
                }
                None => value
                    .as_string()
                    .and_then(|text| text.to_string().ok())
                    .unwrap_or_else(|| "The code threw a value that is not an Error".to_string()),
            }
        }
        err => err.to_string(),
    };
    js::slice16(js::trim(&text), 0, ERROR_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use parking_lot::Mutex;

    #[derive(Default)]
    struct FakeHost {
        calls: Mutex<Vec<String>>,
    }

    impl StepHost for FakeHost {
        fn call_tool(
            &self,
            name: String,
            args: Value,
            _: CancellationToken,
        ) -> BoxFuture<'_, Result<Value, String>> {
            self.calls.lock().push(format!("tool {name} {args}"));
            Box::pin(async move {
                match name.as_str() {
                    "list_prs" => {
                        Ok(json!([{ "number": 7, "draft": false }, { "number": 8, "draft": true }]))
                    }
                    _ => Err(format!("No tool {name}")),
                }
            })
        }

        fn shell(
            &self,
            command: String,
            _: Instant,
            _: CancellationToken,
        ) -> BoxFuture<'_, Result<Value, String>> {
            self.calls.lock().push(format!("shell {command}"));
            Box::pin(async { Ok(json!({ "exitCode": 0, "stdout": "hi\n", "stderr": "" })) })
        }

        fn post(
            &self,
            target: String,
            text: String,
            _: CancellationToken,
        ) -> BoxFuture<'_, Result<Value, String>> {
            self.calls.lock().push(format!("post {target} {text}"));
            Box::pin(async { Ok(json!({ "sent": true })) })
        }
    }

    async fn run_code(code: &str, state: Value) -> (Result<CodeResult, String>, Vec<String>) {
        let host = Arc::new(FakeHost::default());
        let result = run(code, &state, host.clone(), CancellationToken::new()).await;
        let calls = host.calls.lock().clone();
        (result, calls)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn calls_tools_shell_and_post_and_returns_next_and_output() {
        let (result, calls) = run_code(
            r#"
            const prs = await tools.list_prs({ repo: state.trigger.repo });
            const open = prs.filter((pr) => !pr.draft).map((pr) => pr.number);
            const out = await shell("echo hi");
            await post("chat", `open: ${open.join(",")} ${out.stdout.trim()}`);
            return { next: open.length ? "summarize" : "end", output: open };
            "#,
            json!({ "trigger": { "repo": "example-org/app" }, "steps": {} }),
        )
        .await;
        assert_eq!(
            result.unwrap(),
            CodeResult {
                next: Some("summarize".to_string()),
                output: json!([7])
            }
        );
        assert_eq!(
            calls,
            vec![
                r#"tool list_prs {"repo":"example-org/app"}"#.to_string(),
                "shell echo hi".to_string(),
                "post chat open: 7 hi".to_string(),
            ]
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_host_call_throws_an_error_the_code_can_catch() {
        let (result, _) = run_code(
            r#"
            try { await tools.missing({}); } catch (err) { return { output: err.message }; }
            "#,
            json!({}),
        )
        .await;
        assert_eq!(result.unwrap().output, json!("No tool missing"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_uncaught_exception_or_a_wrong_return_value_fails_the_step() {
        let (thrown, _) = run_code("throw new Error('boom');", json!({})).await;
        assert!(thrown.unwrap_err().starts_with("boom"));
        let (wrong, _) = run_code("return 42;", json!({})).await;
        assert_eq!(
            wrong.unwrap_err(),
            "The code must return an object: { next, output }"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_stopped_step_ends_its_loop() {
        let abort = CancellationToken::new();
        let stopper = abort.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            stopper.cancel();
        });
        let result = run(
            "while (true) {}",
            &json!({}),
            Arc::new(FakeHost::default()),
            abort,
        )
        .await;
        assert_eq!(result.unwrap_err(), "The code step was stopped");
    }

    /// A host whose every call, like a plugin handler or `capture_shell`'s command,
    /// runs until the call's stop and then takes a moment to end.
    #[derive(Default)]
    struct StoppingHost {
        ended: Mutex<Vec<&'static str>>,
    }

    impl StoppingHost {
        fn until_stopped(
            &self,
            call: &'static str,
            stop: CancellationToken,
        ) -> BoxFuture<'_, Result<Value, String>> {
            Box::pin(async move {
                stop.cancelled().await;
                // The time a process takes to exit after SIGTERM.
                tokio::time::sleep(Duration::from_millis(50)).await;
                self.ended.lock().push(call);
                Ok(json!({ "exitCode": null, "timedOut": false }))
            })
        }
    }

    impl StepHost for StoppingHost {
        fn call_tool(
            &self,
            _: String,
            _: Value,
            stop: CancellationToken,
        ) -> BoxFuture<'_, Result<Value, String>> {
            self.until_stopped("tool", stop)
        }

        fn shell(
            &self,
            _: String,
            _: Instant,
            stop: CancellationToken,
        ) -> BoxFuture<'_, Result<Value, String>> {
            self.until_stopped("shell", stop)
        }

        fn post(
            &self,
            _: String,
            _: String,
            stop: CancellationToken,
        ) -> BoxFuture<'_, Result<Value, String>> {
            self.until_stopped("post", stop)
        }
    }

    /// A stop drops no host call: each call gets the step's stop, and the step waits
    /// until the call has ended, so nothing a call started outlives its step.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stopped_step_waits_for_each_host_call_to_end() {
        for (code, call) in [
            ("await shell('long-sync.sh'); while (true) {}", "shell"),
            (
                "try { await tools.sync({}); } catch (e) {} while (true) {}",
                "tool",
            ),
            (
                "try { await post('chat', 'hi'); } catch (e) {} while (true) {}",
                "post",
            ),
        ] {
            let abort = CancellationToken::new();
            let host = Arc::new(StoppingHost::default());
            let stopper = abort.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                stopper.cancel();
            });
            let result = run(code, &json!({}), host.clone(), abort).await;
            assert_eq!(result.unwrap_err(), "The code step was stopped");
            assert_eq!(*host.ended.lock(), vec![call]);
        }
    }

    /// A host call still running at the step's deadline gets its stop then, and the
    /// script reads that the time ran out.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_host_call_at_the_deadline_gets_its_stop() {
        let host = StoppingHost::default();
        let calls = HostCalls {
            host: Arc::new(FakeHost::default()),
            handle: Handle::current(),
            abort: CancellationToken::new(),
            deadline: Instant::now() + Duration::from_millis(100),
        };
        let reply =
            tokio::task::block_in_place(|| calls.wait(|stop| host.until_stopped("tool", stop)));
        assert_eq!(
            reply,
            json!({ "error": "The code ran longer than 5 minutes" }).to_string()
        );
        assert_eq!(*host.ended.lock(), vec!["tool"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_memory_limit_fails_the_step() {
        let (result, _) = run_code(
            "const parts = []; while (true) { parts.push('x'.repeat(1024 * 1024)); }",
            json!({}),
        )
        .await;
        assert_eq!(
            result.unwrap_err(),
            "The code used more than 64 MB of memory"
        );
    }

    #[test]
    fn a_syntax_error_is_a_compile_error() {
        assert_eq!(compile_error("return { next: 'end' };"), None);
        assert!(compile_error("return {").is_some());
    }

    /// The check of the code runs none of it: neither a loop in the code nor code that
    /// closes the function body early runs while the tool call waits. Either would hang
    /// this test if it ran.
    #[test]
    fn the_compile_check_runs_none_of_the_code() {
        let (sent, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let results = [
                compile_error("while (true) {}"),
                compile_error("}); while (true) {} (async function () {"),
                compile_error("})(); while (true) {} (async () => {"),
            ];
            let _ = sent.send(results);
        });
        received
            .recv_timeout(Duration::from_secs(10))
            .expect("the compile check returns without running the code");
    }

    /// A script has no log: its text would reach only the operator's log, tool output and
    /// credentials included.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_has_no_log() {
        let (result, calls) = run_code("log('secret'); return { output: 1 };", json!({})).await;
        assert!(result.unwrap_err().contains("log"));
        assert!(calls.is_empty());
    }
}
