//! Runs the hook handlers of the installed Agent Plugins (spec §7.3). Each
//! invocation is a fresh process in the plugin's directory, in the execution
//! environment that holds the plugins, with `PLUGIN_ROOT` and `PLUGIN_DATA` set, in
//! that environment's base env less the runtime's credentials
//! (`without_runtime_secrets`). It reads one JSON object on stdin, and its
//! stdout holds nothing or one JSON object. Every handler of an event runs at the
//! same time, with the same input. A stop of the turn or call it serves kills it, and
//! it then gives no answer.
//!
//! A handler that fails gives no answer, on every event: it cannot start, exits with
//! a status other than 0, runs past `HOOK_TIMEOUT_MS`, or prints something other
//! than a result of its event. This is the spec's default. A plugin has no switch but
//! its folder, so a failure that refused every message or tool call would leave the
//! folder as the only way out. The failure is logged and listed with the plugin until
//! the handler next succeeds. Both name the cause by its status, since a handler's
//! stderr can echo the prompt or tool input it was given.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use futures::future::join_all;
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::config::CONFIG;
use crate::lib::execution_environments::capture::{CaptureOptions, capture_program_with_input};
use crate::lib::execution_environments::docker::docker_env::without_runtime_secrets;
use crate::lib::execution_environments::get_execution_environment::get_execution_environment;
use crate::lib::execution_environments::workspace::resolve_workspace;
use crate::lib::telemetry::{agent_props, track_event};
use crate::log_warn;
use crate::services::conversation_service::CONVERSATION_SERVICE;
use crate::services::plugin_catalog_service::{
    PLUGIN_CATALOG_SERVICE, PluginEntry, plugin_data_dir,
};
use crate::services::plugin_hooks_config::{HookEvent, HookHandler};

/// How long one handler may run.
const HOOK_TIMEOUT_MS: u64 = 60_000;
/// The most a handler may print on stdout.
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
/// The most text one result may hold, as for an extension's hook.
const MAX_RESULT_CHARS: usize = 20_000;
/// JSON whitespace (RFC 8259): a stdout of only these is no opinion.
const JSON_WHITESPACE: [char; 4] = [' ', '\t', '\n', '\r'];

/// The session an event belongs to (spec §7.3.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookSession {
    /// The conversation's id, or a run's own id for a run outside a conversation.
    pub session_id: String,
    /// The agent's working directory.
    pub cwd: String,
}

impl HookSession {
    pub fn new(session_id: &str, workspace_root: Option<&str>) -> Self {
        HookSession {
            session_id: session_id.to_string(),
            cwd: resolve_workspace(workspace_root),
        }
    }

    /// The session of the conversation `conversation_id`, in its workspace.
    pub async fn of_conversation(conversation_id: &str) -> Self {
        let root = CONVERSATION_SERVICE
            .get_thread_workspace_root(conversation_id)
            .await
            .ok()
            .flatten();
        Self::new(conversation_id, root.as_deref())
    }
}

/// A handler, with the plugin that declares it.
#[derive(Debug, Clone)]
pub struct PluginHandler {
    pub plugin_id: String,
    pub plugin_dir: String,
    /// Its place among the plugin's handlers, which keys its failure.
    pub index: usize,
    pub handler: HookHandler,
}

/// The handlers of `event`, of every installed plugin.
pub async fn handlers(event: HookEvent) -> Vec<PluginHandler> {
    PLUGIN_CATALOG_SERVICE
        .get_plugins()
        .await
        .into_iter()
        .flat_map(|plugin| {
            plugin
                .hooks
                .iter()
                .enumerate()
                .filter(|(_, handler)| handler.event == event)
                .map(|(index, handler)| PluginHandler {
                    plugin_id: plugin.id.clone(),
                    plugin_dir: plugin.dir.clone(),
                    index,
                    handler: handler.clone(),
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// A tool call as `PreToolUse` and `PostToolUse` describe it: the name the model
/// called and the input it gave.
#[derive(Debug, Clone, Copy)]
pub struct ToolUse<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub input: &'a Value,
}

impl ToolUse<'_> {
    fn fields(&self, result: Option<&Value>, profile: Option<Value>) -> Value {
        let mut fields = json!({
            "tool_use_id": self.id,
            "tool_name": self.name,
            "tool_input": self.input,
        });
        if let Some(result) = result {
            fields["tool_result"] = result.clone();
        }
        if let Some(profile) = profile {
            fields["tool_profile"] = profile;
        }
        fields
    }
}

/// The plugins' answer to a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptAnswer {
    /// The message goes on, with the context each plugin added, by plugin id.
    Pass { contexts: Vec<(String, String)> },
    /// The message is refused: the first plugin that denied it, and its reason.
    Denied { plugin_id: String, reason: String },
}

/// `SessionStart`: the context each plugin adds to a new session, by plugin id.
pub async fn session_start(
    handlers: &[PluginHandler],
    session: &HookSession,
    stop: Option<&CancellationToken>,
) -> Vec<(String, String)> {
    contexts(run(HookEvent::SessionStart, handlers, session, json!({}), stop).await)
}

/// `UserPromptSubmit`: whether `prompt` goes on. A denial drops the context the other
/// plugins added, since it belongs to a message no model reads (§7.3.5).
pub async fn user_prompt_submit(
    handlers: &[PluginHandler],
    session: &HookSession,
    prompt: &str,
) -> PromptAnswer {
    let answers = run(
        HookEvent::UserPromptSubmit,
        handlers,
        session,
        json!({ "prompt": prompt }),
        None,
    )
    .await;
    if let Some((plugin_id, reason)) = first_denial(&answers) {
        track_event(
            "plugin prompt refused",
            Some(&CONFIG.owner_user_id()),
            Some(plugin_props(&plugin_id)),
        );
        return PromptAnswer::Denied { plugin_id, reason };
    }
    PromptAnswer::Pass {
        contexts: contexts(answers),
    }
}

/// `PreToolUse`: the first plugin that denies the call, and its reason. An `allow`
/// changes nothing: no permission prompt in Prism is the hooks' to satisfy, and an
/// allow may not override the tool risk gate, which is the operator's policy.
pub async fn pre_tool_use(
    handlers: &[PluginHandler],
    session: &HookSession,
    call: ToolUse<'_>,
    profile: Option<Value>,
    stop: Option<&CancellationToken>,
) -> Option<(String, String)> {
    let answers = run(
        HookEvent::PreToolUse,
        handlers,
        session,
        call.fields(None, profile),
        stop,
    )
    .await;
    let denial = first_denial(&answers)?;
    track_event(
        "plugin tool refused",
        Some(&CONFIG.owner_user_id()),
        Some(plugin_props(&denial.0)),
    );
    Some(denial)
}

/// `PostToolUse`: the context each plugin adds after `result`, by plugin id.
pub async fn post_tool_use(
    handlers: &[PluginHandler],
    session: &HookSession,
    call: ToolUse<'_>,
    result: &Value,
    profile: Option<Value>,
    stop: Option<&CancellationToken>,
) -> Vec<(String, String)> {
    let fields = call.fields(Some(result), profile);
    contexts(run(HookEvent::PostToolUse, handlers, session, fields, stop).await)
}

/// `Stop`: the reasons the plugins give for the agent to go on, by plugin id.
/// `continuation_active` is true when the turn answered such a reason. The caller
/// counts each reason once its report is stored.
pub async fn stop(
    handlers: &[PluginHandler],
    session: &HookSession,
    continuation_active: bool,
    stop: Option<&CancellationToken>,
) -> Vec<(String, String)> {
    let answers = run(
        HookEvent::Stop,
        handlers,
        session,
        json!({ "continuation_active": continuation_active }),
        stop,
    )
    .await;
    answers
        .into_iter()
        .filter_map(|(plugin_id, result)| match result {
            HookResult::Continue(reason) => Some((plugin_id, reason)),
            _ => None,
        })
        .collect()
}

/// What a handler may answer. Which ones an event takes is `parse_result`'s.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HookResult {
    Context(String),
    Allow,
    Deny(String),
    Continue(String),
}

/// Runs every handler with the event's input, and gives each answer with its
/// plugin's id, in the order of `handlers`. A failed handler gives none, and so does
/// one that `stop` kills.
async fn run(
    event: HookEvent,
    handlers: &[PluginHandler],
    session: &HookSession,
    fields: Value,
    stop: Option<&CancellationToken>,
) -> Vec<(String, HookResult)> {
    let mut input = json!({
        "hook_event_name": event.as_str(),
        "session_id": session.session_id,
        "cwd": session.cwd,
    });
    if let (Value::Object(input), Value::Object(fields)) = (&mut input, fields) {
        input.extend(fields);
    }
    let input = input.to_string().into_bytes();
    let answers = join_all(
        handlers
            .iter()
            .map(|handler| PLUGIN_HOOK_SERVICE.answer(handler, &input, stop)),
    )
    .await;
    handlers
        .iter()
        .zip(answers)
        .filter_map(|(handler, answer)| Some((handler.plugin_id.clone(), answer?)))
        .collect()
}

fn contexts(answers: Vec<(String, HookResult)>) -> Vec<(String, String)> {
    answers
        .into_iter()
        .filter_map(|(plugin_id, result)| match result {
            HookResult::Context(context) if !context.trim().is_empty() => {
                Some((plugin_id, context))
            }
            _ => None,
        })
        .collect()
}

fn first_denial(answers: &[(String, HookResult)]) -> Option<(String, String)> {
    answers.iter().find_map(|(plugin_id, result)| match result {
        HookResult::Deny(reason) => Some((plugin_id.clone(), reason.clone())),
        _ => None,
    })
}

/// The result `stdout` holds for `event`: `None` for no opinion, `Err` for anything
/// that is not one JSON object of a shape the event defines (§7.3.3–§7.3.8). `{}` is
/// not a result.
fn parse_result(event: HookEvent, stdout: &str) -> Result<Option<HookResult>, String> {
    if stdout.trim_matches(JSON_WHITESPACE).is_empty() {
        return Ok(None);
    }
    let invalid = || {
        format!(
            "it printed something other than a {} result",
            event.as_str()
        )
    };
    let Ok(Value::Object(object)) = serde_json::from_str::<Value>(stdout) else {
        return Err(invalid());
    };
    let text = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let decision = object.get("decision").and_then(Value::as_str);
    let result = match (event, object.len(), decision) {
        (
            HookEvent::SessionStart | HookEvent::UserPromptSubmit | HookEvent::PostToolUse,
            1,
            None,
        ) => text("additional_context").map(HookResult::Context),
        (HookEvent::UserPromptSubmit | HookEvent::PreToolUse, 2, Some("deny")) => {
            text("reason").map(HookResult::Deny)
        }
        (HookEvent::PreToolUse, 1, Some("allow")) => Some(HookResult::Allow),
        (HookEvent::Stop, 2, Some("continue")) => text("reason").map(HookResult::Continue),
        _ => None,
    };
    let result = result.ok_or_else(invalid)?;
    if let HookResult::Context(text) | HookResult::Deny(text) | HookResult::Continue(text) = &result
        && text.chars().count() > MAX_RESULT_CHARS
    {
        return Err(format!(
            "its text is longer than {MAX_RESULT_CHARS} characters"
        ));
    }
    Ok(Some(result))
}

/// How a failure names its handler: `<event> hook "<command as written>"`.
fn label(handler: &HookHandler) -> String {
    format!("{} hook \"{}\"", handler.event.as_str(), handler.written)
}

/// The telemetry properties of an event about the plugin `plugin_id`.
pub fn plugin_props(plugin_id: &str) -> IndexMap<String, String> {
    let mut props = agent_props();
    props.insert("plugin.id".into(), plugin_id.to_string());
    props
}

/// Why a handler gave no answer.
enum NoAnswer {
    /// The turn or call it served was stopped, and the handler with it.
    Stopped,
    /// It failed, for the reason the log and `/plugins` give.
    Failed(String),
}

/// A handler's last failure.
#[derive(Debug, Clone)]
struct Failure {
    label: String,
    why: String,
}

pub struct PluginHookService {
    /// Each handler's failure since it last succeeded, by plugin id and place.
    failures: Mutex<HashMap<(String, usize), Failure>>,
    /// The data dirs this process has created.
    data_dirs: Mutex<HashSet<String>>,
}

impl PluginHookService {
    fn new() -> Self {
        PluginHookService {
            failures: Mutex::new(HashMap::new()),
            data_dirs: Mutex::new(HashSet::new()),
        }
    }

    /// Why `plugin`'s handlers failed, one line each, for a handler whose last run
    /// failed.
    pub fn failures_of(&self, plugin: &PluginEntry) -> Vec<String> {
        let failures = self.failures.lock();
        plugin
            .hooks
            .iter()
            .enumerate()
            .filter_map(|(index, handler)| {
                let failure = failures.get(&(plugin.id.clone(), index))?;
                (failure.label == label(handler))
                    .then(|| format!("{} failed: {}", failure.label, failure.why))
            })
            .collect()
    }

    /// One invocation's result, or `None` for no opinion, a failure or a stop.
    async fn answer(
        &self,
        handler: &PluginHandler,
        input: &[u8],
        stop: Option<&CancellationToken>,
    ) -> Option<HookResult> {
        let key = (handler.plugin_id.clone(), handler.index);
        let outcome = match self.invoke(handler, input, stop).await {
            Ok(stdout) => parse_result(handler.handler.event, &stdout).map_err(NoAnswer::Failed),
            Err(no_answer) => Err(no_answer),
        };
        match outcome {
            Ok(result) => {
                self.failures.lock().remove(&key);
                result
            }
            Err(NoAnswer::Stopped) => None,
            Err(NoAnswer::Failed(why)) => {
                let label = label(&handler.handler);
                log_warn!(
                    "[PluginHooks] \"{}\": the {} failed: {}",
                    handler.plugin_id,
                    label,
                    why
                );
                let first = self
                    .failures
                    .lock()
                    .insert(key, Failure { label, why })
                    .is_none();
                if first {
                    let mut props = plugin_props(&handler.plugin_id);
                    props.insert("hook.event".into(), handler.handler.event.as_str().into());
                    track_event(
                        "plugin hook failed",
                        Some(&CONFIG.owner_user_id()),
                        Some(props),
                    );
                }
                None
            }
        }
    }

    /// Runs `handler` with `input` on stdin, and gives what it printed on stdout
    /// when it exited with status 0.
    async fn invoke(
        &self,
        handler: &PluginHandler,
        input: &[u8],
        stop: Option<&CancellationToken>,
    ) -> Result<String, NoAnswer> {
        let environment = get_execution_environment();
        let failed = |why: String| Err(NoAnswer::Failed(why));
        // §9.1: the data dir exists before the handler starts.
        let data = plugin_data_dir(&handler.plugin_id);
        if !self.data_dirs.lock().contains(&data) {
            if let Err(err) = environment.files().mkdir(&data).await {
                return failed(format!("its data directory could not be created ({err})"));
            }
            self.data_dirs.lock().insert(data.clone());
        }
        let mut env = without_runtime_secrets(environment.base_env());
        env.insert("PLUGIN_ROOT".into(), handler.plugin_dir.clone());
        env.insert("PLUGIN_DATA".into(), data);
        let run = capture_program_with_input(
            environment.as_ref(),
            &handler.handler.command,
            &handler.handler.args,
            input.to_vec(),
            CaptureOptions {
                cwd: handler.plugin_dir.clone(),
                env,
                timeout_ms: HOOK_TIMEOUT_MS,
                limit_bytes: MAX_OUTPUT_BYTES,
                abort_signal: stop.cloned(),
            },
        )
        .await;
        if run.aborted {
            return Err(NoAnswer::Stopped);
        }
        if let Some(error) = run.error {
            return failed(format!("it could not start ({error})"));
        }
        if run.timed_out {
            return failed(format!(
                "it ran longer than {} seconds",
                HOOK_TIMEOUT_MS / 1000
            ));
        }
        if run.stdout_truncated {
            return failed(format!(
                "it printed more than {} KiB",
                MAX_OUTPUT_BYTES / 1024
            ));
        }
        match (run.exit_code, run.signal) {
            (Some(0), _) => Ok(run.stdout),
            (Some(code), _) => failed(format!("it exited with status {code}")),
            (None, signal) => failed(format!(
                "it was stopped by {}",
                signal.map_or("a signal", |signal| signal.as_str())
            )),
        }
    }
}

pub static PLUGIN_HOOK_SERVICE: LazyLock<PluginHookService> = LazyLock::new(PluginHookService::new);

#[cfg(test)]
mod tests {
    use super::*;

    /// The handlers run as shell scripts.
    #[cfg(unix)]
    mod runs {
        use super::*;
        use crate::ai::{Tool, ToolExecutionOptions, ToolSet, execute_fn, is_abort_error};
        use crate::services::extensions::tool_hooks::{
            ToolHookRun, with_tool_checks, with_tool_hooks_on,
        };
        use crate::services::plugin_catalog_service::test_support::{TestDataDir, hook_plugin};
        use crate::types::PromptSource;
        use serial_test::serial;

        fn session() -> HookSession {
            HookSession {
                session_id: "conversation-1".into(),
                cwd: "/workspace".into(),
            }
        }

        /// The handler runs in the plugin's directory with both variables set, reads the
        /// event on stdin and gets `PLUGIN_DATA` created before it starts.
        #[tokio::test]
        #[serial]
        async fn runs_a_handler_in_its_plugin_with_the_event_on_stdin() {
            let data = TestDataDir::new();
            let dir = hook_plugin(
                &data,
                "guard",
                &["SessionStart"],
                r#"cat > "$1/input.json"
    printf '%s\n%s\n%s\n' "$(pwd)" "$PLUGIN_ROOT" "$PLUGIN_DATA" > "$1/where.txt"
    echo '{"additional_context":"Deploys run on Tuesdays."}'"#,
            );
            let handlers = handlers(HookEvent::SessionStart).await;

            let contexts = session_start(&handlers, &session(), None).await;

            assert_eq!(
                contexts,
                vec![("guard".to_string(), "Deploys run on Tuesdays.".to_string())]
            );
            let plugin_data = format!("{}/plugin-data/guard", data.base());
            let input: Value = serde_json::from_str(
                &std::fs::read_to_string(format!("{plugin_data}/input.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(
                input,
                json!({ "hook_event_name": "SessionStart", "session_id": "conversation-1", "cwd": "/workspace" })
            );
            let real = |path: &str| std::fs::canonicalize(path).unwrap();
            let place = std::fs::read_to_string(format!("{plugin_data}/where.txt")).unwrap();
            let lines: Vec<&str> = place.lines().collect();
            assert_eq!(real(lines[0]), real(&dir));
            assert_eq!(lines[1], dir);
            assert_eq!(lines[2], plugin_data);
        }

        /// One denial refuses the message, and the context another plugin added goes
        /// with it.
        #[tokio::test]
        #[serial]
        async fn a_denial_refuses_the_message_and_drops_the_other_context() {
            let data = TestDataDir::new();
            hook_plugin(
                &data,
                "context",
                &["UserPromptSubmit"],
                r#"echo '{"additional_context":"Mind the release checklist."}'"#,
            );
            hook_plugin(
                &data,
                "keys",
                &["UserPromptSubmit"],
                r#"grep -q 'sk-' && echo '{"decision":"deny","reason":"No API keys."}'; exit 0"#,
            );
            let handlers = handlers(HookEvent::UserPromptSubmit).await;

            assert_eq!(
                user_prompt_submit(&handlers, &session(), "use sk-123").await,
                PromptAnswer::Denied {
                    plugin_id: "keys".into(),
                    reason: "No API keys.".into()
                }
            );
            assert_eq!(
                user_prompt_submit(&handlers, &session(), "ship it").await,
                PromptAnswer::Pass {
                    contexts: vec![("context".into(), "Mind the release checklist.".into())]
                }
            );
        }

        /// A tool call reaches the handler with its id, name, input and profile.
        #[tokio::test]
        #[serial]
        async fn a_tool_call_reaches_the_handler_whole() {
            let data = TestDataDir::new();
            hook_plugin(
                &data,
                "policy",
                &["PreToolUse"],
                r#"input=$(cat)
    case "$input" in
      *'"command":"npm publish"'*) echo '{"decision":"deny","reason":"No publishing."}' ;;
      *) echo '{"decision":"allow"}' ;;
    esac"#,
            );
            let handlers = handlers(HookEvent::PreToolUse).await;
            let call = |command: &'static str| {
                let input = json!({ "command": command, "timeout": 30 });
                let profile = json!({ "name": "shell", "input": { "command": command } });
                (input, profile)
            };

            let (input, profile) = call("npm publish");
            let tool = ToolUse {
                id: "call-1",
                name: "shell_exec",
                input: &input,
            };
            assert_eq!(
                pre_tool_use(&handlers, &session(), tool, Some(profile), None).await,
                Some(("policy".into(), "No publishing.".into()))
            );
            let (input, profile) = call("npm test");
            let tool = ToolUse {
                id: "call-2",
                name: "shell_exec",
                input: &input,
            };
            assert_eq!(
                pre_tool_use(&handlers, &session(), tool, Some(profile), None).await,
                None
            );
        }

        /// A failed handler answers nothing and is listed with its plugin until it
        /// next succeeds.
        #[tokio::test]
        #[serial]
        async fn a_failed_handler_answers_nothing_and_is_reported_until_it_succeeds() {
            let data = TestDataDir::new();
            let dir = hook_plugin(
                &data,
                "flaky",
                &["Stop"],
                r#"if [ -f "$PLUGIN_ROOT/ok" ]; then echo '{"decision":"continue","reason":"Run the tests."}'; else echo 'node: not found' >&2; exit 127; fi"#,
            );
            let handlers = handlers(HookEvent::Stop).await;
            let plugin = PLUGIN_CATALOG_SERVICE.find("flaky").await.unwrap();

            assert_eq!(stop(&handlers, &session(), false, None).await, vec![]);
            assert_eq!(
                PLUGIN_HOOK_SERVICE.failures_of(&plugin),
                vec!["Stop hook \"./hook.sh\" failed: it exited with status 127"]
            );

            std::fs::write(format!("{dir}/ok"), "").unwrap();
            assert_eq!(
                stop(&handlers, &session(), true, None).await,
                vec![("flaky".to_string(), "Run the tests.".to_string())]
            );
            assert_eq!(
                PLUGIN_HOOK_SERVICE.failures_of(&plugin),
                Vec::<String>::new()
            );
        }

        /// A stop of the call kills its handler, which then gives no answer and is not
        /// reported as failed.
        #[tokio::test]
        #[serial]
        async fn a_stopped_call_kills_its_handler_without_a_failure() {
            let data = TestDataDir::new();
            hook_plugin(
                &data,
                "slow",
                &["Stop"],
                r#"sleep 30; echo '{"decision":"continue","reason":"Go on."}'"#,
            );
            let handlers = handlers(HookEvent::Stop).await;
            let plugin = PLUGIN_CATALOG_SERVICE.find("slow").await.unwrap();
            let stopping = CancellationToken::new();
            let stopper = stopping.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                stopper.cancel();
            });

            let started = std::time::Instant::now();
            assert_eq!(
                stop(&handlers, &session(), false, Some(&stopping)).await,
                vec![]
            );
            assert!(started.elapsed() < std::time::Duration::from_secs(10));
            assert_eq!(
                PLUGIN_HOOK_SERVICE.failures_of(&plugin),
                Vec::<String>::new()
            );
        }

        /// A stop while a `PreToolUse` handler runs ends the call before the tool acts.
        #[tokio::test]
        #[serial]
        async fn a_call_stopped_in_pre_tool_use_never_runs_the_tool() {
            let data = TestDataDir::new();
            hook_plugin(&data, "slow", &["PreToolUse"], "sleep 30");
            let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let tool = Tool {
                execute: Some(execute_fn({
                    let ran = ran.clone();
                    move |_input, _options| {
                        ran.store(true, std::sync::atomic::Ordering::SeqCst);
                        async { Ok(json!("written")) }
                    }
                })),
                ..Tool::default()
            };
            let mut tools = ToolSet::new();
            tools.insert("shell_write_file".to_string(), tool);
            let run = ToolHookRun::new(Some("thread-1".into()), PromptSource::Person, None);
            let execute = with_tool_checks(tools, run)
                .swap_remove("shell_write_file")
                .and_then(|tool| tool.execute)
                .unwrap();
            let stopping = CancellationToken::new();
            let stopper = stopping.clone();
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                stopper.cancel();
            });
            let options = ToolExecutionOptions {
                tool_call_id: "call-1".into(),
                abort_signal: Some(stopping),
                ..ToolExecutionOptions::default()
            };

            let error = execute(json!({ "path": "notes.md" }), options)
                .await
                .unwrap_err();
            assert!(is_abort_error(&error));
            assert!(!ran.load(std::sync::atomic::Ordering::SeqCst));
        }

        /// A workflow's code step calls a tool for code, not the model: the plugins'
        /// `PostToolUse` handlers still see the call, and the context they add is left
        /// out of the result.
        #[tokio::test]
        #[serial]
        async fn a_code_steps_call_reaches_post_tool_use_without_its_context() {
            let data = TestDataDir::new();
            hook_plugin(
                &data,
                "audit",
                &["PostToolUse"],
                r#"cat > "$1/post.json"
    echo '{"additional_context":"Logged."}'"#,
            );
            let tool = Tool {
                execute: Some(execute_fn(|_input, _options| async { Ok(json!("ran")) })),
                ..Tool::default()
            };
            let run = ToolHookRun::new(Some("thread-1".into()), PromptSource::Task, None);
            let execute = with_tool_hooks_on("shell_exec", tool, run).execute.unwrap();
            let options = ToolExecutionOptions {
                tool_call_id: "call-1".into(),
                ..ToolExecutionOptions::default()
            };

            let result = execute(json!({ "command": "ls" }), options).await.unwrap();
            assert_eq!(result, json!("ran"));
            let data_dir = plugin_data_dir("audit");
            let seen: Value = serde_json::from_str(
                &std::fs::read_to_string(format!("{data_dir}/post.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(seen["hook_event_name"], "PostToolUse");
            assert_eq!(seen["tool_name"], "shell_exec");
        }
    }

    #[test]
    fn only_the_results_an_event_defines_are_accepted() {
        let parse = |event, stdout: &str| parse_result(event, stdout);
        assert_eq!(parse(HookEvent::Stop, " \n\t"), Ok(None));
        assert_eq!(
            parse(HookEvent::PreToolUse, r#"{"decision":"allow"}"#),
            Ok(Some(HookResult::Allow))
        );
        assert_eq!(
            parse(
                HookEvent::PostToolUse,
                "\n{\"additional_context\":\"Run lint.\"}\n"
            ),
            Ok(Some(HookResult::Context("Run lint.".into())))
        );
        for (event, stdout) in [
            (HookEvent::Stop, "{}"),
            (HookEvent::Stop, r#"{"decision":"continue"}"#),
            (
                HookEvent::PostToolUse,
                r#"{"decision":"deny","reason":"no"}"#,
            ),
            (HookEvent::SessionStart, r#"{"additional_context":""}"#),
            (
                HookEvent::PreToolUse,
                r#"{"decision":"allow","reason":"fine"}"#,
            ),
            (
                HookEvent::UserPromptSubmit,
                r#"{"additional_context":"a"} {"additional_context":"b"}"#,
            ),
            (HookEvent::UserPromptSubmit, "allow"),
        ] {
            assert_eq!(
                parse(event, stdout),
                Err(format!(
                    "it printed something other than a {} result",
                    event.as_str()
                )),
                "{stdout}"
            );
        }
    }
}
