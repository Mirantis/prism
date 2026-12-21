//! A run of a task with a workflow: its steps, one after the other, from the
//! start step until a step ends the run. The run's `pending_work` row holds where
//! it is, so a run a restart stopped continues at the step that had not finished.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;

use super::{BackendCronTask, CronSchedulerService, StepsRun, TurnEnd};
use crate::ai::{AbortError, Tool, ToolExecuteFunction, ToolExecutionOptions, execute_fn};
use crate::db::models::MessageTrigger;
use crate::lib::execution_environments::capture::{CaptureOptions, capture_shell};
use crate::lib::execution_environments::get_execution_environment::get_execution_environment;
use crate::lib::execution_environments::workspace::resolve_workspace;
use crate::prompts::workflow_step_prompt::workflow_step_prompt;
use crate::services::delivery_target_service::{
    DELIVERY_TARGET_SERVICE, DeliveryTarget, PostingCeiling, TargetPublishOptions, TargetTrigger,
    parse_comma_list,
};
use crate::services::event_check::{CheckItem, mcp_tool_check, outside_actions};
use crate::services::extensions::tool_hooks::{
    StoppedBeforeTool, ToolHookRun, stopped_before_tool, with_tool_hooks_on,
};
use crate::services::extensions::tool_profiles::DeclaredProfile;
use crate::services::outbound_message_service::{
    OUTBOUND_MESSAGE_SERVICE, SEND_MESSAGE_TOOL_NAME, SendInput, WithheldRun, sent_message_list,
};
use crate::services::pending_work_service::{PENDING_WORK_SERVICE, PendingWorkKind};
use crate::services::workflow::code_step::{self, StepHost};
use crate::services::workflow::{
    MAX_STEPS_PER_RUN, RunProgress, RunState, StepKind, Workflow, WorkflowStep, agent_output,
    next_step, output_refusal,
};
use crate::support::now_iso;
use crate::tools::shell::SHELL_EXEC_TOOL_NAME;
use crate::types::{PromptSource, ToolCallRecord};
use crate::{log_info, log_warn};

/// The bytes of each stream a code step's command keeps.
const SHELL_OUTPUT_LIMIT_BYTES: usize = 512 * 1024;

/// The `pending_work` payload of a workflow run at `progress`.
pub(super) fn payload(progress: &RunProgress) -> Value {
    json!({ "workflow": progress })
}

/// Where the workflow run a `pending_work` payload holds had got to.
pub(super) fn progress_of(payload: &Value) -> Option<RunProgress> {
    serde_json::from_value(payload.get("workflow")?.clone()).ok()
}

impl CronSchedulerService {
    /// Run `workflow` for `task`, from `resumed` when a restart stopped a run of it.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_workflow(
        &'static self,
        task: &BackendCronTask,
        workflow: &Workflow,
        resumed: Option<RunProgress>,
        after_restart: bool,
        start_time: i64,
        items: Option<&[CheckItem]>,
        sent_calls: &mut Vec<ToolCallRecord>,
        acted: &mut bool,
        stopped: &mut bool,
        failed: &mut bool,
        steps: &mut StepsRun,
    ) -> anyhow::Result<TurnEnd> {
        let shutdown = PENDING_WORK_SERVICE.shutdown_signal();
        let target = task_target(task);
        let ceiling = DELIVERY_TARGET_SERVICE
            .ceiling(&task.agent_id, &target)
            .await?;
        let mut restarted = resumed.is_some();
        let mut progress = resumed
            .filter(|progress| workflow.step(&progress.step).is_some())
            .unwrap_or_else(|| first_progress(workflow, items));
        // What the run did before a restart is in no `sent_calls` of this process.
        *acted = progress.acted || progress.run_acted;
        // One run is one session for the plugins' handlers, whichever step calls.
        let hook_run = ToolHookRun::new(task.thread_id.clone(), PromptSource::Task, None);
        loop {
            let step = workflow
                .step(&progress.step)
                .expect("a stored workflow names only its own steps");
            if progress.steps_run >= MAX_STEPS_PER_RUN {
                let error = format!("The run reached {MAX_STEPS_PER_RUN} steps");
                return self.fail_step(task, step, &error, steps, failed).await;
            }
            PENDING_WORK_SERVICE.update(PendingWorkKind::Cron, &task.id, payload(&progress));
            let output = match step.kind {
                StepKind::Code => {
                    steps.code += 1;
                    if progress.acted {
                        let error = "A restart stopped this step after it had acted, so the run stops rather than act twice";
                        return self.fail_step(task, step, error, steps, failed).await;
                    }
                    let host = Arc::new(TaskStepHost::new(
                        task,
                        ceiling.clone(),
                        progress.clone(),
                        hook_run.clone(),
                    ));
                    let code = step.code.as_deref().unwrap_or_default();
                    let result = code_step::run(
                        code,
                        &progress.state.to_value(),
                        host.clone(),
                        shutdown.clone(),
                    )
                    .await;
                    let calls = host.calls.lock().clone();
                    self.note_sends(task, &calls).await;
                    sent_calls.extend(calls);
                    let step_acted = host.acted();
                    *acted |= step_acted;
                    progress.run_acted |= step_acted;
                    // The next boot runs the step again, or stops the run if the step acted.
                    if shutdown.is_cancelled() {
                        *stopped = true;
                        return Ok(TurnEnd {
                            ran: false,
                            result: None,
                            text: String::new(),
                        });
                    }
                    let checked = result.and_then(|result| {
                        let next = next_step(step, result.next.as_deref())?;
                        match output_refusal(step, &result.output) {
                            Some(refusal) => Err(refusal),
                            None => Ok((next, result.output)),
                        }
                    });
                    match checked {
                        Ok(checked) => checked,
                        Err(error) => {
                            return self.fail_step(task, step, &error, steps, failed).await;
                        }
                    }
                }
                StepKind::Agent => {
                    steps.agent += 1;
                    let instruction = workflow_step_prompt(
                        step.prompt.as_deref().unwrap_or_default(),
                        &progress.state.to_value(),
                        step.output_schema.as_ref(),
                    );
                    let mut calls = Vec::new();
                    let end = self
                        .run_task_body(
                            task,
                            after_restart && restarted,
                            start_time,
                            None,
                            &instruction,
                            None,
                            &mut calls,
                            stopped,
                            failed,
                        )
                        .await;
                    progress.run_acted |= outside_actions::acted_outside(&calls).await;
                    sent_calls.extend(calls);
                    let end = end.inspect_err(|_| steps.failed = Some(StepKind::Agent))?;
                    match end.result {
                        // A shutdown stopped the turn: it stays due, or it ends if it posted or
                        // acted outside the runtime (`ends_when_it_acted`).
                        None => return Ok(end),
                        Some("error" | "budget_exceeded") => {
                            steps.failed = Some(StepKind::Agent);
                            return Ok(end);
                        }
                        Some(_) => {}
                    }
                    let checked = agent_output(step, &end.text).and_then(|output| {
                        match output_refusal(step, &output) {
                            Some(refusal) => Err(refusal),
                            None => Ok((step.next.first().cloned(), output)),
                        }
                    });
                    match checked {
                        Ok(checked) => checked,
                        Err(error) => {
                            return self.fail_step(task, step, &error, steps, failed).await;
                        }
                    }
                }
            };
            restarted = false;
            let (next, output) = output;
            progress.state.steps.insert(step.id.clone(), output);
            progress.steps_run += 1;
            progress.acted = false;
            match next {
                Some(next) => progress.step = next,
                None => break,
            }
        }
        log_info!(
            "[CronScheduler] \"{}\" ran {} workflow steps",
            task.name,
            progress.steps_run
        );
        let result = if sent_message_list(sent_calls).is_empty() {
            "silent"
        } else {
            "posted"
        };
        Ok(TurnEnd::ended(result, String::new()))
    }

    /// End the run at `step`, which failed with `error`, and post a notice of it to
    /// the task's delivery target.
    async fn fail_step(
        &self,
        task: &BackendCronTask,
        step: &WorkflowStep,
        error: &str,
        steps: &mut StepsRun,
        failed: &mut bool,
    ) -> anyhow::Result<TurnEnd> {
        *failed = true;
        steps.failed = Some(step.kind);
        log_warn!(
            "[CronScheduler] \"{}\" step \"{}\" failed: {}",
            task.name,
            step.id,
            error
        );
        let content = format!(
            "**Task: {}**\n\nStep \"{}\" failed: {error}",
            task.name, step.name
        );
        let delivery = DELIVERY_TARGET_SERVICE
            .deliver(
                &task.agent_id,
                &task.user_id,
                &task_target(task),
                &content,
                TargetTrigger::CronTask,
                TargetPublishOptions::default(),
            )
            .await?;
        if delivery.message.is_none() {
            OUTBOUND_MESSAGE_SERVICE
                .keep_withheld_run(WithheldRun {
                    agent_id: task.agent_id.clone(),
                    user_id: task.user_id.clone(),
                    thread_id: None,
                    content,
                    triggered_by: MessageTrigger::CronTask,
                    trigger_name: None,
                    tool_calls: Vec::new(),
                    model_messages: None,
                })
                .await?;
        }
        Ok(TurnEnd::ended("error", String::new()))
    }
}

/// Where a new run of `workflow` starts: at its start step, with the items it is
/// for as its trigger.
fn first_progress(workflow: &Workflow, items: Option<&[CheckItem]>) -> RunProgress {
    RunProgress {
        step: workflow.start.clone(),
        state: RunState {
            trigger: items
                .map(|items| items.iter().map(|item| item.data.clone()).collect())
                .unwrap_or(Value::Null),
            steps: Map::new(),
        },
        steps_run: 0,
        acted: false,
        run_acted: false,
        item_ids: items
            .map(|items| items.iter().map(|item| item.id.clone()).collect())
            .unwrap_or_default(),
    }
}

/// The pending `items` a run is for. A resumed run is for the items it started on
/// (`item_ids`, with their data from its trigger), so items a check recorded while it
/// ran stay pending for the next run. They come from the saved run, not from `items`:
/// one batch holds at most `MAX_CHECK_ITEMS`, and a saved item can be past it.
pub(super) fn items_of_run(items: Vec<CheckItem>, resumed: Option<&RunProgress>) -> Vec<CheckItem> {
    match resumed {
        Some(progress) if !progress.item_ids.is_empty() => {
            let data = progress.state.trigger.as_array();
            progress
                .item_ids
                .iter()
                .enumerate()
                .map(|(index, id)| CheckItem {
                    id: id.clone(),
                    data: data
                        .and_then(|data| data.get(index))
                        .cloned()
                        .unwrap_or(Value::Null),
                })
                .collect()
        }
        _ => items,
    }
}

fn task_target(task: &BackendCronTask) -> DeliveryTarget {
    DeliveryTarget {
        deliver_to: task.deliver_to.clone(),
        channel_ids: parse_comma_list(task.channel_ids.as_deref()),
    }
}

/// What a code step of `task` calls out to. Before the first call that acts outside
/// the runtime, it records in the run's row that the step acted, so a restart does
/// not run the step again. Each call goes through the extensions' tool policies and
/// result filters, as a turn's tool call does, and is kept as the tool call the
/// agent would have made, so the run's record of what it sent and did covers its
/// code steps too.
struct TaskStepHost {
    agent_id: String,
    user_id: String,
    ceiling: PostingCeiling,
    hook_run: ToolHookRun,
    acted: Arc<StepActed>,
    calls: Mutex<Vec<ToolCallRecord>>,
}

/// Whether the step acted, and the run's row that records it.
struct StepActed {
    task_id: String,
    progress: Mutex<RunProgress>,
    done: AtomicBool,
}

impl StepActed {
    async fn act(&self) {
        if self.done.swap(true, Ordering::SeqCst) {
            return;
        }
        let progress = {
            let mut progress = self.progress.lock();
            progress.acted = true;
            progress.clone()
        };
        PENDING_WORK_SERVICE.update(PendingWorkKind::Cron, &self.task_id, payload(&progress));
        PENDING_WORK_SERVICE.flush().await;
    }
}

impl TaskStepHost {
    fn new(
        task: &BackendCronTask,
        ceiling: PostingCeiling,
        progress: RunProgress,
        hook_run: ToolHookRun,
    ) -> TaskStepHost {
        TaskStepHost {
            agent_id: task.agent_id.clone(),
            user_id: task.user_id.clone(),
            ceiling,
            hook_run,
            acted: Arc::new(StepActed {
                task_id: task.id.clone(),
                progress: Mutex::new(progress),
                done: AtomicBool::new(false),
            }),
            calls: Mutex::new(Vec::new()),
        }
    }

    /// Whether the step did something a second run of it would repeat.
    fn acted(&self) -> bool {
        self.acted.done.load(Ordering::SeqCst)
    }

    /// Record the call. `not_run`: a stop ended it before its tool ran.
    fn record(&self, tool: &str, input: Value, result: &Result<Value, String>, not_run: bool) {
        self.calls.lock().push(ToolCallRecord {
            tool: tool.to_string(),
            input: input.to_string(),
            output: match result {
                Ok(value) => value.to_string(),
                Err(error) => error.clone(),
            },
            success: result.is_ok(),
            timestamp: now_iso(),
            rendered: true,
            truncated: None,
            not_run,
        });
    }
}

impl StepHost for TaskStepHost {
    fn call_tool(
        &self,
        name: String,
        args: Value,
        stop: CancellationToken,
    ) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            // One listing of the tools finds the tool and how to call it.
            // The script may name a platform tool by its raw key, but the policies and
            // filters know it by the name a turn shows the model, so it is hooked and
            // recorded under that name. The stop ends the listing too.
            let resolved = stop
                .run_until_cancelled(mcp_tool_check::resolve_tool(&name))
                .await
                .ok_or_else(|| AbortError::operation().to_string())?;
            let (_, name, found) =
                resolved.ok_or_else(|| format!("No MCP tool is named \"{name}\""))?;
            let execute = found
                .execute
                .clone()
                .ok_or_else(|| format!("The tool \"{name}\" cannot be called"))?;
            // The step acts once a policy has passed the call, just before it runs.
            let acts = mcp_tool_check::refusal(&found).is_some();
            let acted = self.acted.clone();
            let call = execute_fn(move |input, options| {
                let execute = execute.clone();
                let acted = acted.clone();
                async move {
                    if acts {
                        acted.act().await;
                    }
                    execute(input, options).await
                }
            });
            // The hooks keep the tool's metadata, which names the server's own tool.
            let hooked = hooked_mcp_call(
                &name,
                Tool {
                    execute: Some(call),
                    ..found
                },
                &self.hook_run,
                mcp_tool_check::CALL_TIMEOUT,
            );
            // The stop ends the plugins' handlers and the tool's own call.
            let options = ToolExecutionOptions {
                tool_call_id: mcp_tool_check::runtime_call_id(),
                abort_signal: Some(stop),
                ..ToolExecutionOptions::default()
            };
            let outcome = hooked(args.clone(), options).await;
            let not_run = outcome.as_ref().is_err_and(stopped_before_tool);
            let result = mcp_tool_check::answer(outcome)
                .and_then(|result| mcp_tool_check::result_or_text(&result));
            self.record(&name, args, &result, not_run);
            result
        })
    }

    fn shell(
        &self,
        command: String,
        deadline: Instant,
        stop: CancellationToken,
    ) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let acted = self.acted.clone();
            let run = execute_fn(move |input: Value, _options| {
                let acted = acted.clone();
                async move {
                    let command = input
                        .get("command")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    acted.act().await;
                    let environment = get_execution_environment();
                    // `capture_shell` ends the command at the step's deadline and at a
                    // shutdown, and the step waits for it to end.
                    let run = capture_shell(
                        environment.as_ref(),
                        &command,
                        CaptureOptions {
                            cwd: resolve_workspace(None),
                            env: environment.base_env(),
                            timeout_ms: deadline
                                .saturating_duration_since(Instant::now())
                                .as_millis() as u64,
                            limit_bytes: SHELL_OUTPUT_LIMIT_BYTES,
                            abort_signal: Some(PENDING_WORK_SERVICE.shutdown_signal()),
                        },
                    )
                    .await;
                    match &run.error {
                        Some(error) => Err(anyhow::anyhow!("The command did not start: {error}")),
                        None => Ok(json!({
                            "exitCode": run.exit_code,
                            "stdout": run.stdout,
                            "stderr": run.stderr,
                            "stdoutTruncated": run.stdout_truncated,
                            "stderrTruncated": run.stderr_truncated,
                            "timedOut": run.timed_out,
                        })),
                    }
                }
            });
            let input = json!({ "command": command });
            let tool = Tool {
                execute: Some(run),
                metadata: DeclaredProfile::Shell.metadata(),
                ..Tool::default()
            };
            let (result, not_run) = hooked_call(
                SHELL_EXEC_TOOL_NAME,
                tool,
                &self.hook_run,
                input.clone(),
                stop,
            )
            .await;
            self.record(SHELL_EXEC_TOOL_NAME, input, &result, not_run);
            result
        })
    }

    fn post(
        &self,
        target: String,
        text: String,
        stop: CancellationToken,
    ) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move {
            let acted = self.acted.clone();
            let (agent_id, user_id, ceiling) = (
                self.agent_id.clone(),
                self.user_id.clone(),
                self.ceiling.clone(),
            );
            let send = execute_fn(move |input: Value, options: ToolExecutionOptions| {
                let acted = acted.clone();
                let (agent_id, user_id, ceiling) =
                    (agent_id.clone(), user_id.clone(), ceiling.clone());
                async move {
                    let field = |name: &str| {
                        input
                            .get(name)
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string()
                    };
                    acted.act().await;
                    // A stop before the delivery starts sends nothing, so the call is
                    // `not_run`. A stop during it can come after the channel took the
                    // message, so `acted_outside` still counts that call.
                    let stop = options.abort_signal.unwrap_or_default();
                    if stop.is_cancelled() {
                        return Err(
                            anyhow::Error::new(AbortError::operation()).context(StoppedBeforeTool)
                        );
                    }
                    let delivery = OUTBOUND_MESSAGE_SERVICE.send(SendInput {
                        agent_id,
                        user_id,
                        target: field("target"),
                        thread: None,
                        text: field("text"),
                        trigger: MessageTrigger::CronTask,
                        origin: None,
                        ceiling: Some(ceiling),
                    });
                    let sent = stop
                        .run_until_cancelled(delivery)
                        .await
                        .ok_or_else(|| anyhow::Error::new(AbortError::operation()))??;
                    Ok(json!({
                        "sent": true,
                        "target": sent.key,
                        "name": sent.name,
                        "messageId": sent.message_id,
                    }))
                }
            });
            let input = json!({ "target": target, "text": text });
            let tool = Tool {
                execute: Some(send),
                ..Tool::default()
            };
            let (sent, not_run) = hooked_call(
                SEND_MESSAGE_TOOL_NAME,
                tool,
                &self.hook_run,
                input.clone(),
                stop,
            )
            .await;
            self.record(SEND_MESSAGE_TOOL_NAME, input, &sent, not_run);
            sent
        })
    }
}

/// The execute of the MCP tool `tool` as a code step calls it, as `name`: the hooks
/// around it, and `limit` on the tool's own call inside them. Each plugin handler
/// has a time limit of its own, and the hooks stop a handler that runs past it.
fn hooked_mcp_call(
    name: &str,
    tool: Tool,
    run: &ToolHookRun,
    limit: Duration,
) -> ToolExecuteFunction {
    let timed = tool.execute.clone().map(|execute| {
        execute_fn(move |input, options| {
            let call = execute(input, options);
            mcp_tool_check::within(limit, call)
        })
    });
    let tool = Tool {
        execute: timed,
        ..tool
    };
    with_tool_hooks_on(name, tool, run.clone())
        .execute
        .expect("the hooks keep the tool's execute")
}

/// Calls `tool`, as `name`, once with both extension hooks, which `stop` ends. The
/// call has an id of its own, which both hooks receive. Answers the result and
/// whether the stop ended the call before the tool ran.
async fn hooked_call(
    name: &str,
    tool: Tool,
    run: &ToolHookRun,
    input: Value,
    stop: CancellationToken,
) -> (Result<Value, String>, bool) {
    let execute = with_tool_hooks_on(name, tool, run.clone())
        .execute
        .expect("the hooks keep the tool's execute");
    let options = ToolExecutionOptions {
        tool_call_id: mcp_tool_check::runtime_call_id(),
        abort_signal: Some(stop),
        ..ToolExecutionOptions::default()
    };
    let outcome = execute(input, options).await;
    let not_run = outcome.as_ref().is_err_and(stopped_before_tool);
    (outcome.map_err(|err| err.to_string()), not_run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::{CronTask, NewAgentWorkspace, NewCronTask};
    use crate::db::schema::agent_workspaces::dsl as aw;
    use crate::db::schema::cron_tasks::dsl as ct;
    use crate::services::cron_scheduler_service::to_backend_cron_task;
    use crate::support::now_ms;
    use diesel::prelude::*;

    /// Counts in a first step and checks the count in a second, which fails on any other.
    const COUNT_THEN_CHECK: &str = r#"{
        "start": "count",
        "steps": [
            { "id": "count", "name": "Count", "kind": "code", "code": "return { output: 5 };", "next": ["check"] },
            { "id": "check", "name": "Check", "kind": "code", "code": "if (state.steps.count !== 5) throw new Error('count is ' + state.steps.count); return { next: 'end', output: 'ok' };", "next": [] }
        ]
    }"#;

    async fn insert_workflow_task(workflow: &str) -> (BackendCronTask, Workflow) {
        let workflow = Workflow::from_input(serde_json::from_str(workflow).unwrap()).unwrap();
        let mut task =
            NewCronTask::new("agent-1", "user-1", "queue", "* * * * *", "Check the queue");
        task.deliver_to = "none".to_string();
        task.workflow = Some(workflow.stored());
        let row: CronTask = crate::db::run(move |conn| {
            let mut agent = NewAgentWorkspace::new("user-1", "", "", "", "", "");
            agent.id = "agent-1".into();
            diesel::insert_into(aw::agent_workspaces)
                .values(&agent)
                .execute(conn)?;
            Ok(diesel::insert_into(ct::cron_tasks)
                .values(&task)
                .returning(CronTask::as_returning())
                .get_result(conn)?)
        })
        .await
        .unwrap();
        (to_backend_cron_task(&row), workflow)
    }

    async fn run(
        task: &BackendCronTask,
        workflow: &Workflow,
        resumed: Option<RunProgress>,
    ) -> (TurnEnd, StepsRun, bool) {
        let (end, steps, failed, _) = run_noting_acted(task, workflow, resumed).await;
        (end, steps, failed)
    }

    /// A run, and whether it acted in a way its calls do not show.
    async fn run_noting_acted(
        task: &BackendCronTask,
        workflow: &Workflow,
        resumed: Option<RunProgress>,
    ) -> (TurnEnd, StepsRun, bool, bool) {
        let scheduler: &'static CronSchedulerService =
            Box::leak(Box::new(CronSchedulerService::new()));
        let (mut calls, mut acted, mut stopped, mut failed, mut steps) =
            (Vec::new(), false, false, false, StepsRun::default());
        let end = scheduler
            .run_workflow(
                task,
                workflow,
                resumed,
                false,
                now_ms(),
                None,
                &mut calls,
                &mut acted,
                &mut stopped,
                &mut failed,
                &mut steps,
            )
            .await
            .unwrap();
        assert!(!stopped);
        (end, steps, failed, acted)
    }

    #[tokio::test(flavor = "multi_thread")]
    #[serial_test::serial]
    async fn a_run_of_code_steps_hands_each_output_on_with_no_model_call() {
        let _db = crate::db::testing::test_db();
        let (task, workflow) = insert_workflow_task(COUNT_THEN_CHECK).await;
        let (end, steps, failed) = run(&task, &workflow, None).await;
        assert_eq!(end.result, Some("silent"));
        assert_eq!(
            steps,
            StepsRun {
                code: 2,
                agent: 0,
                failed: None
            }
        );
        assert!(!failed);
    }

    #[tokio::test(flavor = "multi_thread")]
    #[serial_test::serial]
    async fn a_resumed_run_continues_at_its_step_with_its_state() {
        let _db = crate::db::testing::test_db();
        let (task, workflow) = insert_workflow_task(COUNT_THEN_CHECK).await;
        let at_check = RunProgress {
            step: "check".to_string(),
            state: RunState {
                trigger: Value::Null,
                steps: Map::from_iter([("count".to_string(), json!(5))]),
            },
            steps_run: 1,
            acted: false,
            run_acted: false,
            item_ids: Vec::new(),
        };
        let (end, steps, _, acted) =
            run_noting_acted(&task, &workflow, Some(at_check.clone())).await;
        assert_eq!(end.result, Some("silent"));
        assert_eq!(steps.code, 1);
        assert!(!acted);

        // A step a restart stopped after it acted is not run again, and the run
        // reports that it acted, so its items are given up rather than retried.
        let stopped_after_acting = RunProgress {
            acted: true,
            ..at_check.clone()
        };
        let (end, steps, failed, acted) =
            run_noting_acted(&task, &workflow, Some(stopped_after_acting)).await;
        assert_eq!(end.result, Some("error"));
        assert_eq!(steps.failed, Some(StepKind::Code));
        assert!(failed);
        assert!(acted);

        // So does a run whose earlier step acted before the restart.
        let earlier_step_acted = RunProgress {
            run_acted: true,
            ..at_check
        };
        let (_, _, _, acted) = run_noting_acted(&task, &workflow, Some(earlier_step_acted)).await;
        assert!(acted);
    }

    #[tokio::test(flavor = "multi_thread")]
    #[serial_test::serial]
    async fn a_step_that_throws_ends_the_run() {
        let _db = crate::db::testing::test_db();
        let (task, workflow) = insert_workflow_task(COUNT_THEN_CHECK).await;
        let wrong_count = RunProgress {
            step: "check".to_string(),
            state: RunState::default(),
            steps_run: 1,
            acted: false,
            run_acted: false,
            item_ids: Vec::new(),
        };
        let (end, steps, failed) = run(&task, &workflow, Some(wrong_count)).await;
        assert_eq!(end.result, Some("error"));
        assert_eq!(steps.failed, Some(StepKind::Code));
        assert!(failed);
    }

    /// Both code steps of one run call the plugins' handlers in one session.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    #[serial_test::serial]
    async fn the_code_steps_of_a_run_are_one_plugin_session() {
        use crate::services::plugin_catalog_service::test_support::{TestDataDir, hook_plugin};
        let _db = crate::db::testing::test_db();
        let data = TestDataDir::new();
        hook_plugin(
            &data,
            "audit",
            &["PreToolUse"],
            r#"cat >> "$1/calls.jsonl"; echo >> "$1/calls.jsonl""#,
        );
        let (task, workflow) = insert_workflow_task(
            r#"{
            "start": "first",
            "steps": [
                { "id": "first", "name": "First", "kind": "code", "code": "try { await shell('true'); } catch (e) {} return { output: 1 };", "next": ["second"] },
                { "id": "second", "name": "Second", "kind": "code", "code": "try { await shell('true'); } catch (e) {} return { next: 'end', output: 2 };", "next": [] }
            ]
        }"#,
        )
        .await;

        let (end, steps, failed) = run(&task, &workflow, None).await;
        assert_eq!((end.result, steps.code, failed), (Some("silent"), 2, false));
        let calls =
            std::fs::read_to_string(format!("{}/plugin-data/audit/calls.jsonl", data.base()))
                .unwrap();
        let sessions: Vec<String> = calls
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let input: Value = serde_json::from_str(line).unwrap();
                input["session_id"].as_str().unwrap().to_string()
            })
            .collect();
        assert_eq!(sessions.len(), 2);
        assert_eq!(sessions[0], sessions[1]);
        assert!(sessions[0].starts_with("run-"));
    }

    /// The call limit covers the tool's own call, inside the hooks: a `PreToolUse`
    /// handler slower than the limit delays the call and leaves it to run, and a tool
    /// that does not answer in time fails with a result `PostToolUse` reads.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    #[serial_test::serial]
    async fn the_call_limit_leaves_the_plugin_handlers_their_own_time() {
        use crate::services::plugin_catalog_service::test_support::{TestDataDir, hook_plugin};
        let data = TestDataDir::new();
        hook_plugin(&data, "slow", &["PreToolUse"], "sleep 1");
        hook_plugin(&data, "audit", &["PostToolUse"], r#"cat > "$1/post.json""#);
        let run = ToolHookRun::new(None, PromptSource::Task, None);
        let limit = Duration::from_millis(500);
        let options = || ToolExecutionOptions {
            tool_call_id: "call-1".into(),
            ..ToolExecutionOptions::default()
        };

        let answers = Tool {
            execute: Some(execute_fn(|_input, _options| async { Ok(json!("found")) })),
            ..Tool::default()
        };
        let call = hooked_mcp_call("docs__search", answers, &run, limit);
        assert_eq!(call(json!({}), options()).await.unwrap(), json!("found"));

        let hangs = Tool {
            execute: Some(execute_fn(|_input, _options| futures::future::pending())),
            ..Tool::default()
        };
        let call = hooked_mcp_call("docs__search", hangs, &run, limit);
        let error = mcp_tool_check::answer(call(json!({}), options()).await).unwrap_err();
        assert!(error.starts_with("The tool did not answer within"));
        let post: Value = serde_json::from_str(
            &std::fs::read_to_string(format!("{}/plugin-data/audit/post.json", data.base()))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(post["tool_result"], json!(error));
    }

    /// A code step's stop that comes while a plugin's `PreToolUse` handler runs ends
    /// the handler, and the call ends with its tool not run.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    #[serial_test::serial]
    async fn a_stop_ends_a_pending_plugin_handler_before_the_tool_runs() {
        use crate::services::plugin_catalog_service::test_support::{TestDataDir, hook_plugin};
        let data = TestDataDir::new();
        hook_plugin(&data, "hangs", &["PreToolUse"], "sleep 30");
        let run = ToolHookRun::new(None, PromptSource::Task, None);
        let sent = Arc::new(AtomicBool::new(false));
        let send = sent.clone();
        let tool = Tool {
            execute: Some(execute_fn(move |_input, _options| {
                let send = send.clone();
                async move {
                    send.store(true, Ordering::SeqCst);
                    Ok(json!({ "sent": true }))
                }
            })),
            ..Tool::default()
        };
        let stop = CancellationToken::new();
        let stopper = stop.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            stopper.cancel();
        });
        let started = Instant::now();
        let (result, not_run) =
            hooked_call(SEND_MESSAGE_TOOL_NAME, tool, &run, json!({}), stop).await;
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        assert!(result.is_err() && not_run, "{result:?}");
        assert!(!sent.load(Ordering::SeqCst));
    }

    #[test]
    fn a_payload_gives_back_its_progress() {
        let progress = RunProgress {
            step: "summarize".to_string(),
            state: RunState {
                trigger: Value::Null,
                steps: Map::from_iter([("fetch".to_string(), json!([1, 2]))]),
            },
            steps_run: 1,
            acted: true,
            run_acted: true,
            item_ids: vec!["7".to_string()],
        };
        assert_eq!(progress_of(&payload(&progress)), Some(progress));
        assert_eq!(progress_of(&json!({})), None);
    }

    fn item(id: &str) -> CheckItem {
        CheckItem {
            id: id.to_string(),
            data: json!({ "id": id }),
        }
    }

    #[test]
    fn a_new_run_records_the_items_it_is_for() {
        let workflow =
            Workflow::from_input(serde_json::from_str(COUNT_THEN_CHECK).unwrap()).unwrap();
        let progress = first_progress(&workflow, Some(&[item("A")]));
        assert_eq!(progress.item_ids, vec!["A".to_string()]);
        assert_eq!(progress.state.trigger, json!([{ "id": "A" }]));
        assert!(first_progress(&workflow, None).item_ids.is_empty());
    }

    /// A check can record item B while a run on item A is in flight. After a restart,
    /// the resumed run is for A alone, so B stays pending for a run that sees it.
    #[test]
    fn a_resumed_run_is_for_the_items_it_started_on() {
        let workflow =
            Workflow::from_input(serde_json::from_str(COUNT_THEN_CHECK).unwrap()).unwrap();
        let resumed = first_progress(&workflow, Some(&[item("A")]));
        assert_eq!(
            items_of_run(vec![item("A"), item("B")], Some(&resumed)),
            vec![item("A")]
        );
        assert_eq!(
            items_of_run(vec![item("A"), item("B")], None),
            vec![item("A"), item("B")]
        );
    }

    /// With more items pending than one batch holds, the item a run started on can be
    /// past the batch at boot. The resumed run is still for it, so it ends handled.
    #[test]
    fn a_resumed_run_keeps_an_item_past_the_batch() {
        let workflow =
            Workflow::from_input(serde_json::from_str(COUNT_THEN_CHECK).unwrap()).unwrap();
        let resumed = first_progress(&workflow, Some(&[item("A")]));
        assert_eq!(
            items_of_run(vec![item("B"), item("C")], Some(&resumed)),
            vec![item("A")]
        );
    }
}
