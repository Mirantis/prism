//! Cron Scheduler Service (Agent-Runtime)
//!
//! Manages user-scheduled tasks using cron expressions.
//! Invokes the LLM directly (in-process).
//!
//! Supports three schedule types:
//! - "at" / "in" — one-shot: "in 20 minutes", "at 3pm"
//! - "every" — interval: "every 2 hours"
//! - cron expression: "0 9 * * *" (9am daily)
//!
//! A task's `nextRunAt` moves past a run only when that run completes, so a run
//! a restart interrupted, or a tick that fell while the runtime was down, is
//! still due at the next boot, which runs it once.
//!
//! A task triggered by event has no schedule. Its `nextRunAt` is its next check
//! (`event_check`), and it runs when a check finds items it has not seen. The new
//! items stay pending until a run ends, so a restart part-way runs them again.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::anyhow;
use chrono::{DateTime, Utc};
use diesel::prelude::*;
use futures::FutureExt;
use futures::future::{BoxFuture, Shared};
use indexmap::IndexMap;
use parking_lot::{Mutex, RwLock};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::task::AbortHandle;
use tokio_util::sync::CancellationToken;

use crate::db::models::{CronTask, CronTaskChangeset, MessageTrigger};
use crate::db::schema::conversation_threads::dsl as t;
use crate::db::schema::cron_tasks::dsl as ct;
use crate::invoke::invoke;
use crate::lib::log_redaction::err_json;
use crate::lib::telemetry::{agent_props, track_event};
use crate::lib::timezone::{is_timezone, resolve_timezone};
use crate::lib::visible_text::visible_text;
use crate::prompts::event_run_prompt::event_run_prompt;
use crate::prompts::scheduled_run_prompt::scheduled_run_prompt;
use crate::services::channel_adapter_interface::ChannelName;
use crate::services::conversation_search_service::SearchScope;
use crate::services::conversation_service::CONVERSATION_SERVICE;
use crate::services::cron_schedule::{CronMatcher, ScheduleOptions, parse_schedule, validate_cron};
use crate::services::delivery_target_service::{
    DELIVER_TARGETS, DELIVERY_TARGET_SERVICE, DeliverTo, DeliveryTarget, TargetPublishOptions,
    TargetTrigger, is_valid_deliver_to_str, parse_comma_list,
};
use crate::services::event_check::check_timing::{
    LONGEST_INTERVAL_MINUTES, SHORTEST_WAIT_MINUTES, next_wait_minutes, pauses,
};
use crate::services::event_check::{
    CheckItem, EVENT_TRIGGER, EventCheck, outside_actions, seen_items,
};
use crate::services::inline_image_placement::place_reply_images;
use crate::services::message_delivery_service::{MESSAGE_DELIVERY_SERVICE, PublishOptions};
use crate::services::outbound_message_service::{
    OUTBOUND_MESSAGE_SERVICE, WITHHELD_RUN_TEXT, WithheldRun, sent_message_list, sent_messages,
};
use crate::services::pending_work_service::{
    MAX_RESUME_ATTEMPTS, PENDING_WORK_SERVICE, PendingWorkItem, PendingWorkKind,
};
use crate::services::workflow::{RunProgress, StepKind, Workflow};
use crate::support::js::round as js_round;
use crate::support::{from_ms, iso, js, now_ms, parse_iso};
use crate::types::{
    InvokeErrorType, InvokeMode, InvokeRequest, StoredMessages, TaskLastSend, TaskReport,
    ToolCallRecord,
};
use crate::{log_error, log_info, log_warn};

mod workflow_run;

// ============================================================================
// Types
// ============================================================================

/// A task in the scheduler's shape: the stored row, its dates as ISO strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendCronTask {
    pub id: String,
    pub agent_id: String,
    pub user_id: String,
    pub name: String,
    pub schedule: String,
    pub instruction: String,
    pub is_active: bool,
    pub last_run_at: Option<String>,
    pub next_run_at: Option<String>,
    /// When set, the task "continues" the originating conversation in this thread
    /// instead of broadcasting to the user's latest thread. `origin_channel`/
    /// `origin_channel_id` drive channel-neutral scoped delivery (see `execute_task`).
    pub thread_id: Option<String>,
    pub origin_channel: Option<String>,
    pub origin_channel_id: Option<String>,
    /// Where an unbound task delivers: `DELIVER_TARGETS`, and the chosen channels, comma-separated.
    pub deliver_to: String,
    pub channel_ids: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    /// The conversations the task's runs may search (see `SearchScope::stored`).
    #[serde(default)]
    pub search_scope: Option<String>,
    /// `scheduled` or `event`.
    #[serde(default = "scheduled_trigger")]
    pub trigger: String,
    /// The stored check of a task triggered by event.
    #[serde(default)]
    pub event_check: Option<String>,
    /// A fixed wait between checks, in minutes.
    #[serde(default)]
    pub check_interval_minutes: Option<i64>,
    /// The stored workflow (`Workflow`), or `None` for one agent step on the instruction.
    #[serde(default)]
    pub workflow: Option<String>,
}

fn scheduled_trigger() -> String {
    crate::services::event_check::SCHEDULED_TRIGGER.to_string()
}

impl BackendCronTask {
    pub fn is_event(&self) -> bool {
        self.trigger == EVENT_TRIGGER
    }
}

/// How one agent turn of a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TurnEnd {
    /// False when a shutdown stopped the turn before it reached anyone, so the run stays due.
    ran: bool,
    /// `cron.result` of a turn that ran to an outcome.
    result: Option<&'static str>,
    /// The turn's final text, as people would read it.
    text: String,
}

impl TurnEnd {
    fn ended(result: &'static str, text: String) -> TurnEnd {
        TurnEnd {
            ran: true,
            result: Some(result),
            text,
        }
    }

    /// A turn that ended with no outcome to count, such as one a shutdown stopped after it posted.
    fn skipped() -> TurnEnd {
        TurnEnd {
            ran: true,
            result: None,
            text: String::new(),
        }
    }
}

/// The steps one run ran, for `cron task executed`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct StepsRun {
    code: u32,
    agent: u32,
    /// The kind of the step that failed the run.
    failed: Option<StepKind>,
}

/// A stored task in the scheduler's shape, its dates as ISO strings.
pub fn to_backend_cron_task(row: &CronTask) -> BackendCronTask {
    BackendCronTask {
        id: row.id.clone(),
        agent_id: row.agent_id.clone(),
        user_id: row.user_id.clone(),
        name: row.name.clone(),
        schedule: row.schedule.clone(),
        instruction: row.instruction.clone(),
        is_active: row.is_active,
        last_run_at: row.last_run_at.as_ref().map(iso),
        next_run_at: row.next_run_at.as_ref().map(iso),
        thread_id: row.thread_id.clone(),
        origin_channel: row.origin_channel.clone(),
        origin_channel_id: row.origin_channel_id.clone(),
        deliver_to: row.deliver_to.clone(),
        channel_ids: row.channel_ids.clone(),
        created_at: iso(&row.created_at),
        updated_at: iso(&row.updated_at),
        search_scope: row.search_scope.clone(),
        trigger: row.trigger.clone(),
        event_check: row.event_check.clone(),
        check_interval_minutes: row.check_interval_minutes,
        workflow: row.workflow.clone(),
    }
}

/// The fields an edit may change. A field left `None` keeps its value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CronTaskChanges {
    pub name: Option<String>,
    pub schedule: Option<String>,
    pub instruction: Option<String>,
    pub deliver_to: Option<String>,
    /// The linked channels of the target's channel to post to; `Some(None)` or
    /// empty = its default destination.
    pub channel_ids: Option<Option<Vec<String>>>,
    /// False pauses the task; true resumes it and clears its failed checks.
    pub is_active: Option<bool>,
    /// A new check for a task triggered by event. It runs once, and what it finds
    /// is the new baseline.
    pub event_check: Option<EventCheck>,
    /// A fixed wait between checks; `Some(None)` goes back to the doubling wait.
    pub check_interval_minutes: Option<Option<i64>>,
    /// The steps a run goes through, in place of one agent step on the instruction;
    /// `Some(None)` removes the workflow, so a run is one agent step again.
    pub workflow: Option<Option<Workflow>>,
}

/// A task field an edit can be refused over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CronTaskField {
    Name,
    Schedule,
    DeliverTo,
    ChannelIds,
    Check,
    CheckIntervalMinutes,
    Workflow,
}

impl CronTaskField {
    pub fn as_str(self) -> &'static str {
        match self {
            CronTaskField::Name => "name",
            CronTaskField::Schedule => "schedule",
            CronTaskField::DeliverTo => "deliverTo",
            CronTaskField::ChannelIds => "channelIds",
            CronTaskField::Check => "check",
            CronTaskField::CheckIntervalMinutes => "checkIntervalMinutes",
            CronTaskField::Workflow => "workflow",
        }
    }
}

/// Why `minutes` cannot be a fixed check interval.
pub fn check_interval_refusal(minutes: i64) -> Option<String> {
    (!(SHORTEST_WAIT_MINUTES..=LONGEST_INTERVAL_MINUTES).contains(&minutes)).then(|| {
        format!(
            "checkIntervalMinutes must be at least {SHORTEST_WAIT_MINUTES} and at most {LONGEST_INTERVAL_MINUTES} (a week)"
        )
    })
}

/// What an edit did.
#[derive(Debug, Clone)]
pub enum CronTaskEdit {
    Updated { task: CronTask },
    NotFound { error: String },
    Running { error: String },
    Invalid { field: CronTaskField, error: String },
}

/// The delivery fields of a task write.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskDeliveryChanges {
    pub deliver_to: Option<String>,
    pub channel_ids: Option<Option<Vec<String>>>,
}

/// A task's stored delivery, and the conversation it continues, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CurrentTaskDelivery {
    pub deliver_to: String,
    pub channel_ids: Option<String>,
    pub thread_id: Option<String>,
}

/// What a task write stores for its delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDeliveryValue {
    pub deliver_to: DeliverTo,
    pub channel_ids: Option<String>,
}

/// A refused task delivery: the field (`DeliverTo` or `ChannelIds`) and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDeliveryRefusal {
    pub field: CronTaskField,
    pub error: String,
}

/// What a task write stores for its delivery, or why it is refused.
pub type TaskDelivery = Result<TaskDeliveryValue, TaskDeliveryRefusal>;

/// Read the delivery a task write stores. A write that leaves the target out keeps
/// the current one, and a new target drops the chosen channels the write does not
/// restate. A task that continues a conversation answers there, so it takes no
/// other target.
pub async fn read_task_delivery(
    changes: &TaskDeliveryChanges,
    agent_id: &str,
    current: &CurrentTaskDelivery,
) -> anyhow::Result<TaskDelivery> {
    let deliver_to = changes
        .deliver_to
        .clone()
        .unwrap_or_else(|| current.deliver_to.clone());
    if !is_valid_deliver_to_str(&deliver_to) {
        return Ok(Err(TaskDeliveryRefusal {
            field: CronTaskField::DeliverTo,
            error: format!("deliverTo must be one of: {}", DELIVER_TARGETS.join(", ")),
        }));
    }
    let mut channel_ids = if deliver_to == current.deliver_to {
        current.channel_ids.clone()
    } else {
        None
    };
    if let Some(raw) = &changes.channel_ids {
        let raw = match raw {
            Some(ids) => Value::Array(ids.iter().cloned().map(Value::String).collect()),
            None => Value::Null,
        };
        let read = DELIVERY_TARGET_SERVICE
            .read_channel_ids(
                &raw,
                &deliver_to,
                agent_id,
                &parse_comma_list(current.channel_ids.as_deref()),
            )
            .await?;
        match read {
            Ok(value) => channel_ids = value,
            Err(error) => {
                return Ok(Err(TaskDeliveryRefusal {
                    field: CronTaskField::ChannelIds,
                    error,
                }));
            }
        }
    }
    let continues = current
        .thread_id
        .as_deref()
        .is_some_and(|thread| !thread.is_empty());
    let chose_channels = channel_ids.as_deref().is_some_and(|ids| !ids.is_empty());
    if continues && (deliver_to != "all" || chose_channels) {
        return Ok(Err(TaskDeliveryRefusal {
            field: CronTaskField::DeliverTo,
            error: "This task continues a conversation, so it replies there".to_string(),
        }));
    }
    Ok(Ok(TaskDeliveryValue {
        deliver_to,
        channel_ids,
    }))
}

/// Who started a schedule change, which decides its telemetry event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScheduleSource {
    /// `cron task scheduled`.
    Create,
    /// `cron task updated`.
    Update,
    /// No event.
    Boot,
}

/// Options of `schedule_task`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScheduleTaskOptions {
    /// Default `Create`.
    pub source: Option<ScheduleSource>,
    /// The mode of the agent run that made the change.
    pub invoke_mode: Option<String>,
}

/// The user and agent an edit is limited to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskOwner {
    pub user_id: String,
    pub agent_id: String,
}

/// Options of `update_task`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UpdateTaskOptions {
    pub owner: Option<TaskOwner>,
    pub invoke_mode: Option<String>,
    /// The conversations the editing run may search. An edit narrows the task's own
    /// scope to it, so a run cannot reach further through an owner's task than it
    /// could itself. `All` (the owner's REST edit) narrows nothing.
    pub search_scope: SearchScope,
}

/// The running job of a scheduled task: a cron job for a recurring schedule, or
/// the timer of a one-shot.
enum Job {
    Recurring {
        matcher: Arc<CronMatcher>,
        stopped: Arc<AtomicBool>,
        runner: AbortHandle,
    },
    OneShot {
        timer: Mutex<Option<AbortHandle>>,
    },
    /// The check loop of a task triggered by event.
    Event {
        next_check: Arc<Mutex<DateTime<Utc>>>,
        runner: Mutex<Option<AbortHandle>>,
        /// Stops the check in progress: a child of the shutdown signal that `stop`
        /// cancels, so the check's command ends as its timeout would end it.
        check_stop: CancellationToken,
    },
}

impl Job {
    fn stop(&self) {
        match self {
            Job::Recurring {
                stopped, runner, ..
            } => {
                stopped.store(true, Ordering::SeqCst);
                runner.abort();
            }
            Job::OneShot { timer } => {
                if let Some(timer) = timer.lock().take() {
                    timer.abort();
                }
            }
            Job::Event {
                runner, check_stop, ..
            } => {
                check_stop.cancel();
                if let Some(runner) = runner.lock().take() {
                    runner.abort();
                }
            }
        }
    }

    /// When a running recurring job next fires, or an event job next checks;
    /// `None` once stopped, and for a one-shot's timer.
    fn next_run(&self) -> Option<DateTime<Utc>> {
        match self {
            Job::Recurring {
                matcher, stopped, ..
            } if !stopped.load(Ordering::SeqCst) => matcher.next_match(Utc::now()).ok(),
            Job::Event { next_check, .. } => Some(*next_check.lock()),
            _ => None,
        }
    }
}

struct ScheduledJob {
    task: BackendCronTask,
    job: Job,
    is_one_shot: bool,
}

/// How far back the boot looks for a tick of a task that has no stored next run.
const MISSED_TICK_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;

/// How late a tick may run before it counts as missed.
const MISSED_EXECUTION_TOLERANCE_MS: i64 = 1000;

/// The longest one wait of a recurring job; a later tick is waited for in steps.
const MAX_TICK_DELAY_MS: i64 = 86_400_000;

/// Runs in a row that may fail on an event task's items before they are given up.
/// A failed run that only read leaves its items pending, so the run after the
/// next check tries them again; past this bound an item that fails every run (or a
/// spending limit that stays reached) stops costing a run per check.
const MAX_FAILED_EVENT_RUNS: u32 = 3;

/// The next wait of a one-shot due at `due_ms`, in steps of at most a day, or
/// `None` once it is due.
fn one_shot_wait_ms(due_ms: i64, now_ms: i64) -> Option<u64> {
    let remaining = due_ms - now_ms;
    (remaining > 0).then(|| remaining.min(MAX_TICK_DELAY_MS) as u64)
}

/// A recurring task missed a run when its last run was interrupted, or its tick
/// fell while the runtime was down: its stored next run has passed. A task stored
/// before next runs were stored has none. It missed a run when a tick of its
/// schedule fell after its last run, within the last day, which covers the
/// downtime of the upgrade that added the column. A six-field expression names
/// the second, a five-field one the minute; `matches` answers whether a tick
/// falls at an instant.
fn missed_run(task: &BackendCronTask, matches: &dyn Fn(DateTime<Utc>) -> bool) -> bool {
    let now = now_ms();
    if let Some(next) = &task.next_run_at {
        return parse_iso(next).is_some_and(|next| next.timestamp_millis() <= now);
    }
    let last = task.last_run_at.as_deref().unwrap_or(&task.created_at);
    let since = parse_iso(last)
        .map(|at| at.timestamp_millis())
        .unwrap_or(i64::MIN)
        .max(now - MISSED_TICK_WINDOW_MS);
    // A six-field expression names the second, a five-field one the minute.
    let fields = js::trim(&task.schedule)
        .split(js::is_js_whitespace)
        .filter(|field| !field.is_empty())
        .count();
    let step = if fields == 6 { 1000 } else { 60_000 };
    let mut tick = now.div_euclid(step) * step;
    while tick > since {
        if matches(from_ms(tick)) {
            return true;
        }
        tick -= step;
    }
    false
}

/// Whether the risk gate refused one of a run's tool calls. `invoke` records a
/// refusal as a failed call whose output is the refusal's summary with its code;
/// any other failed call has no output. Fails when such an output is not JSON.
fn has_risk_blocked_call(tool_calls: &[ToolCallRecord]) -> anyhow::Result<bool> {
    for call in tool_calls {
        if call.success || call.output.is_empty() {
            continue;
        }
        let parsed: Value = serde_json::from_str(&call.output)?;
        if parsed.is_null() {
            return Err(anyhow!(
                "Cannot destructure property 'code' of 'JSON.parse(...)' as it is null."
            ));
        }
        let code = parsed.get("code").and_then(Value::as_str);
        if matches!(
            code,
            Some("TOOL_RISK_BLOCKED") | Some("TOOL_RISK_EVALUATION_UNAVAILABLE")
        ) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The current time with its milliseconds dropped.
fn now_without_ms() -> DateTime<Utc> {
    from_ms(now_ms().div_euclid(1000) * 1000)
}

/// What a recurring job does when its timer fires: the ticks it missed, the tick
/// to run, and the tick to wait for next.
struct Beat {
    missed: Vec<DateTime<Utc>>,
    run: Option<DateTime<Utc>>,
    next: DateTime<Utc>,
}

/// The ticks between the one a job waited for and now. A tick runs when it is
/// at most `tolerance_ms` late and the next one has not come; older ones are missed.
fn plan_beat(
    expected: DateTime<Utc>,
    now: DateTime<Utc>,
    tolerance_ms: i64,
    next_match: impl Fn(DateTime<Utc>) -> anyhow::Result<DateTime<Utc>>,
) -> anyhow::Result<Beat> {
    let mut missed = Vec::new();
    let mut slot = expected;
    loop {
        if now < slot {
            return Ok(Beat {
                missed,
                run: None,
                next: slot,
            });
        }
        let next = next_match(slot)?;
        if next <= slot {
            return Ok(Beat {
                missed,
                run: None,
                next: next_match(now)?,
            });
        }
        let gap = (next - slot).num_milliseconds();
        let late_by = (now - slot).num_milliseconds();
        if late_by <= tolerance_ms && late_by < gap {
            return Ok(Beat {
                missed,
                run: Some(slot),
                next,
            });
        }
        missed.push(slot);
        slot = next;
    }
}

/// The warning a missed tick writes to stderr.
fn warn_missed_execution(date: DateTime<Utc>) {
    let local = date.with_timezone(&chrono::Local);
    eprintln!(
        "[{}] [PID: {}] \x1b[32m[NODE-CRON]\x1b[32m \x1b[33m[WARN]\x1b[0m missed execution at {}! Possible blocking IO or high CPU user at the same process used by node-cron.",
        crate::support::now_iso(),
        std::process::id(),
        local.format("%a %b %d %Y %H:%M:%S GMT%z (%Z)")
    );
}

// ============================================================================
// Cron Scheduler Service
// ============================================================================

pub struct CronSchedulerService {
    scheduled_jobs: Mutex<IndexMap<String, Arc<ScheduledJob>>>,
    /// The zone every recurring schedule is read in: the agent's setting, set at boot and on change.
    zone: RwLock<String>,
    /// Tasks with a run currently in flight, each with the run. A cron job fires ticks
    /// regardless of whether the previous run finished, so a run outlasting its interval
    /// would otherwise overlap itself — double-delivering and racing the delivery
    /// baseline. An overlapping tick is skipped, not queued.
    running_tasks: Mutex<HashMap<String, Shared<BoxFuture<'static, bool>>>>,
    /// Tasks whose runs stopped the process on `MAX_RESUME_ATTEMPTS` boots in a row. The boot runs them no more.
    given_up: Mutex<HashSet<String>>,
    /// Per event task, its runs in a row that failed and kept their items pending
    /// (`MAX_FAILED_EVENT_RUNS`). A restart starts the count over.
    failed_event_runs: Mutex<HashMap<String, u32>>,
    /// One-shots that have started. Each runs, then deletes its row, so an edit is refused.
    fired_one_shots: Mutex<HashSet<String>>,
    /// Per task, the edit or one-shot start in progress. An edit reads, writes and re-registers
    /// the task, and a one-shot starts only on the job it was armed with, so neither sees the
    /// other halfway.
    task_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Per task, where a workflow run a restart stopped had got to. Its next run continues there.
    resumed_runs: Mutex<HashMap<String, RunProgress>>,
}

impl CronSchedulerService {
    pub fn new() -> Self {
        Self {
            scheduled_jobs: Mutex::new(IndexMap::new()),
            zone: RwLock::new("UTC".to_string()),
            running_tasks: Mutex::new(HashMap::new()),
            given_up: Mutex::new(HashSet::new()),
            failed_event_runs: Mutex::new(HashMap::new()),
            fired_one_shots: Mutex::new(HashSet::new()),
            task_locks: Mutex::new(HashMap::new()),
            resumed_runs: Mutex::new(HashMap::new()),
        }
    }

    /// Whether any cron task run is currently in flight.
    pub fn has_running_task(&self) -> bool {
        !self.running_tasks.lock().is_empty()
    }

    /// List active cron tasks from the database.
    /// Called during startup to initialize the scheduler.
    /// If `agent_id` is provided, limits the result to that agent so the
    /// container's scheduler doesn't pick up other agents' tasks.
    pub async fn list_active_cron_tasks(
        &self,
        agent_id: Option<&str>,
    ) -> anyhow::Result<Vec<BackendCronTask>> {
        let agent_id = agent_id.map(str::to_string);
        let rows = crate::db::run(move |conn| {
            let mut query = ct::cron_tasks
                .filter(ct::is_active.eq(true))
                .select(CronTask::as_select())
                .into_boxed();
            if let Some(agent_id) = agent_id {
                query = query.filter(ct::agent_id.eq(agent_id));
            }
            Ok(query.load(conn)?)
        })
        .await?;
        Ok(rows.iter().map(to_backend_cron_task).collect())
    }

    /// The zone every recurring schedule is read in, as an IANA name.
    pub fn timezone(&self) -> String {
        self.zone.read().clone()
    }

    /// Read every recurring schedule in this zone from now on. A running job is replaced, so its
    /// next tick moves with the zone; the task's instruction is unchanged, so its delivery
    /// baseline stays. A name that is not a zone is logged
    /// (`[CronScheduler] Unknown time zone "<zone>"; recurring tasks run in UTC`) and UTC
    /// is used instead.
    pub fn use_timezone(&'static self, timezone: &str) {
        let accepted = is_timezone(timezone);
        if !accepted {
            log_error!(
                "[CronScheduler] Unknown time zone \"{}\"; recurring tasks run in UTC",
                timezone
            );
        }
        *self.zone.write() = if accepted {
            timezone.to_string()
        } else {
            "UTC".to_string()
        };
        let jobs: Vec<Arc<ScheduledJob>> = self.scheduled_jobs.lock().values().cloned().collect();
        for scheduled in jobs {
            if !matches!(scheduled.job, Job::Recurring { .. }) {
                continue;
            }
            scheduled.job.stop();
            self.register_recurring_logged(scheduled.task.clone(), false);
        }
    }

    /// Run `f` after every edit or one-shot start of the task that came before it.
    async fn with_task_lock<T>(&self, task_id: &str, f: impl Future<Output = T>) -> T {
        let lock = Arc::clone(
            self.task_locks
                .lock()
                .entry(task_id.to_string())
                .or_default(),
        );
        let result = {
            let _turn = lock.lock().await;
            f.await
        };
        let mut locks = self.task_locks.lock();
        if locks
            .get(task_id)
            .is_some_and(|current| Arc::ptr_eq(current, &lock) && Arc::strong_count(current) == 2)
        {
            locks.remove(task_id);
        }
        result
    }

    /// The boot step for runs a restart stopped. A run that is still due runs again
    /// when its task is scheduled. A run the attempt bound gave up does not.
    pub async fn resume(
        &self,
        items: Vec<PendingWorkItem>,
        given_up: Vec<PendingWorkItem>,
    ) -> anyhow::Result<()> {
        let mut resumed = self.resumed_runs.lock();
        for item in items {
            if let Some(progress) = workflow_run::progress_of(&item.payload) {
                resumed.insert(item.key, progress);
            }
        }
        let mut set = self.given_up.lock();
        for item in given_up {
            set.insert(item.key);
        }
        Ok(())
    }

    /// Whether the boot gives up `task`'s missed run, logging it when it does.
    fn gives_up(&self, task: &BackendCronTask) -> bool {
        if !self.given_up.lock().remove(&task.id) {
            return false;
        }
        log_warn!(
            "[CronScheduler] \"{}\" stopped the runtime on {} boots in a row - skipping its missed run",
            task.name,
            MAX_RESUME_ATTEMPTS
        );
        true
    }

    /// Start the cron job for a recurring task and run it until it is stopped:
    /// each tick that comes on time runs the task. Fails when the expression has no
    /// tick within a hundred years.
    fn start_recurring(
        &'static self,
        task: BackendCronTask,
        matcher: Arc<CronMatcher>,
    ) -> anyhow::Result<Job> {
        let mut expected = matcher.next_match(now_without_ms())?;
        let stopped = Arc::new(AtomicBool::new(false));
        let ticks = Arc::clone(&matcher);
        let runner = tokio::spawn(async move {
            loop {
                let delay = (expected.timestamp_millis() - now_ms()).clamp(0, MAX_TICK_DELAY_MS);
                tokio::time::sleep(Duration::from_millis(delay as u64)).await;
                let beat = match plan_beat(
                    expected,
                    now_without_ms(),
                    MISSED_EXECUTION_TOLERANCE_MS,
                    |date| ticks.next_match(date),
                ) {
                    Ok(beat) => beat,
                    Err(err) => {
                        log_error!(
                            json!({ "err": err_json(&err) }),
                            "[CronScheduler] \"{}\" has no next run",
                            task.name
                        );
                        return;
                    }
                };
                expected = beat.next;
                for missed in beat.missed {
                    warn_missed_execution(missed);
                }
                if beat.run.is_some() {
                    let task = task.clone();
                    tokio::spawn(async move {
                        self.execute_task(task, false).await;
                    });
                }
            }
        });
        Ok(Job::Recurring {
            matcher,
            stopped,
            runner: runner.abort_handle(),
        })
    }

    /// Start the cron job for a recurring task in the current zone and hold it,
    /// and store when it next runs. A run in flight stores that itself when it ends.
    /// At boot, a task that missed a run runs once now, before its next run is stored.
    fn register_recurring(
        &'static self,
        task: BackendCronTask,
        at_boot: bool,
    ) -> anyhow::Result<()> {
        let zone = resolve_timezone(&self.timezone()).unwrap_or(chrono_tz::Tz::UTC);
        let matcher = Arc::new(CronMatcher::new(&task.schedule, zone)?);
        let job = self.start_recurring(task.clone(), Arc::clone(&matcher))?;
        self.scheduled_jobs.lock().insert(
            task.id.clone(),
            Arc::new(ScheduledJob {
                task: task.clone(),
                job,
                is_one_shot: false,
            }),
        );
        let catching_up =
            at_boot && missed_run(&task, &|date| matcher.matches(date)) && !self.gives_up(&task);
        if catching_up {
            log_info!(
                "[CronScheduler] Recurring \"{}\" missed a run - executing now",
                task.name
            );
            let missed = task.clone();
            tokio::spawn(async move {
                self.execute_task(missed, true).await;
            });
        }
        // The spawned catch-up run is not in `running_tasks` yet, so it is skipped by name: it
        // stores the next run when it completes, and a stop part-way leaves the missed run due.
        if !catching_up && !self.running_tasks.lock().contains_key(&task.id) {
            let task_id = task.id.clone();
            tokio::spawn(async move { self.record_run(&task_id, None).await });
        }
        Ok(())
    }

    /// `register_recurring`, logging the schedule that has no tick to run.
    fn register_recurring_logged(&'static self, task: BackendCronTask, at_boot: bool) -> bool {
        let name = task.name.clone();
        match self.register_recurring(task, at_boot) {
            Ok(()) => true,
            Err(err) => {
                log_error!(
                    json!({ "err": err_json(&err) }),
                    "[CronScheduler] Could not schedule \"{}\"",
                    name
                );
                false
            }
        }
    }

    /// Schedule a task, replacing any job it already has. `source` decides the telemetry event:
    /// `cron task scheduled` for a new task, `cron task updated` for an edit, none for `Boot`.
    /// The scheduler owns both events. `invoke_mode` is the mode of the agent run that made the
    /// change. A task keeps its delivery baseline while its instruction and its target are the same.
    pub fn schedule_task(&'static self, task: BackendCronTask, opts: ScheduleTaskOptions) {
        if task.user_id.is_empty() {
            log_error!(
                "[CronScheduler] Refusing to schedule \"{}\" — missing userId",
                task.name
            );
            return;
        }

        self.stop_job(&task.id);

        if !task.is_active {
            return;
        }

        let is_one_shot =
            !task.is_event() && task.next_run_at.is_some() && !validate_cron(&task.schedule);
        let source = opts.source.unwrap_or(ScheduleSource::Create);

        if source != ScheduleSource::Boot {
            let event = if source == ScheduleSource::Update {
                "cron task updated"
            } else {
                "cron task scheduled"
            };
            let mut props = IndexMap::new();
            props.insert("agent.id".to_string(), task.agent_id.clone());
            props.insert("cron.task.id".to_string(), task.id.clone());
            props.insert("cron.schedule".to_string(), task.schedule.clone());
            props.insert("cron.one_shot".to_string(), is_one_shot.to_string());
            props.insert(
                "cron.continue_in_thread".to_string(),
                task.thread_id
                    .as_deref()
                    .is_some_and(|thread| !thread.is_empty())
                    .to_string(),
            );
            props.insert("cron.deliver_to".to_string(), task.deliver_to.clone());
            props.insert("cron.trigger".to_string(), task.trigger.clone());
            if let Some(check) = EventCheck::from_stored(task.event_check.as_deref()) {
                props.insert("cron.check".to_string(), check.kind().to_string());
            }
            let workflow = Workflow::of_task(task.workflow.as_deref(), &task.instruction);
            props.insert(
                "cron.workflow.steps".to_string(),
                workflow.steps.len().to_string(),
            );
            props.insert(
                "cron.workflow.code_steps".to_string(),
                workflow.code_steps().to_string(),
            );
            if let Some(mode) = opts.invoke_mode.as_ref().filter(|mode| !mode.is_empty()) {
                props.insert("invoke.mode".to_string(), mode.clone());
            }
            track_event(event, Some(&task.user_id), Some(props));
        }

        if task.is_event() {
            let name = task.name.clone();
            self.register_event(task, source == ScheduleSource::Boot);
            log_info!("[CronScheduler] Watching \"{}\" for new items", name);
            return;
        }

        if is_one_shot {
            let next_run_at = task
                .next_run_at
                .as_deref()
                .and_then(parse_iso)
                .map(|at| at.timestamp_millis())
                .unwrap_or(0);
            let delay = next_run_at - now_ms();
            let at_boot = source == ScheduleSource::Boot;
            if delay <= 0 && at_boot && self.gives_up(&task) {
                let task_id = task.id.clone();
                tokio::spawn(async move {
                    if let Err(err) = self.delete_cron_task(&task_id).await {
                        log_error!(
                            json!({ "err": err_json(&err) }),
                            "[CronScheduler] Failed to delete one-shot task {}",
                            task_id
                        );
                    }
                });
                return;
            }
            // A one-shot due at boot may have been running when the runtime stopped.
            let name = task.name.clone();
            self.register_one_shot(task, delay, at_boot && delay <= 0);
            if delay > 0 {
                log_info!(
                    "[CronScheduler] Scheduled one-shot \"{}\" in {}s",
                    name,
                    js_round(delay as f64 / 1000.0) as i64
                );
            } else {
                log_info!(
                    "[CronScheduler] One-shot \"{}\" was past due - executing now",
                    name
                );
            }
        } else {
            if !validate_cron(&task.schedule) {
                log_error!(
                    "[CronScheduler] Invalid cron expression for \"{}\": {}",
                    task.name,
                    task.schedule
                );
                return;
            }

            let (name, schedule) = (task.name.clone(), task.schedule.clone());
            if self.register_recurring_logged(task, source == ScheduleSource::Boot) {
                log_info!(
                    "[CronScheduler] Scheduled recurring \"{}\": {}",
                    name,
                    schedule
                );
            }
        }
    }

    /// Arm the timer of a one-shot and hold it. A past-due one runs at once. `after_restart` tells
    /// the model that a run of the task may have stopped part-way at a restart.
    fn register_one_shot(&'static self, task: BackendCronTask, delay_ms: i64, after_restart: bool) {
        let task_id = task.id.clone();
        let scheduled = Arc::new(ScheduledJob {
            task,
            job: Job::OneShot {
                timer: Mutex::new(None),
            },
            is_one_shot: true,
        });
        let due_ms = now_ms() + delay_ms;
        let armed = Arc::clone(&scheduled);
        let timer = tokio::spawn(async move {
            while let Some(wait) = one_shot_wait_ms(due_ms, now_ms()) {
                tokio::time::sleep(Duration::from_millis(wait)).await;
            }
            tokio::spawn(self.run_one_shot(armed, after_restart));
        });
        if let Job::OneShot { timer: slot } = &scheduled.job {
            *slot.lock() = Some(timer.abort_handle());
        }
        self.scheduled_jobs.lock().insert(task_id, scheduled);
    }

    /// Start the check loop of a task triggered by event and hold it. The first check
    /// is at the stored next check, or at once when that has passed. At boot, the
    /// items a run did not finish run again first.
    fn register_event(&'static self, task: BackendCronTask, at_boot: bool) {
        let first = task
            .next_run_at
            .as_deref()
            .and_then(parse_iso)
            .unwrap_or_else(Utc::now);
        let next_check = Arc::new(Mutex::new(first));
        let scheduled = Arc::new(ScheduledJob {
            task: task.clone(),
            job: Job::Event {
                next_check: Arc::clone(&next_check),
                runner: Mutex::new(None),
                check_stop: PENDING_WORK_SERVICE.shutdown_signal().child_token(),
            },
            is_one_shot: false,
        });
        self.scheduled_jobs
            .lock()
            .insert(task.id.clone(), Arc::clone(&scheduled));
        let looped = Arc::clone(&scheduled);
        let runner = tokio::spawn(async move {
            if at_boot {
                self.run_pending_items(&looped.task, true).await;
            }
            loop {
                let due = next_check.lock().timestamp_millis();
                let delay = (due - now_ms()).clamp(0, MAX_TICK_DELAY_MS);
                tokio::time::sleep(Duration::from_millis(delay as u64)).await;
                if !self.is_live(&looped) {
                    return;
                }
                if next_check.lock().timestamp_millis() > now_ms() {
                    continue;
                }
                match self.check_event_task(&looped).await {
                    Some(next) => *next_check.lock() = next,
                    None => break,
                }
            }
            let mut jobs = self.scheduled_jobs.lock();
            if jobs
                .get(&looped.task.id)
                .is_some_and(|current| Arc::ptr_eq(current, &looped))
            {
                jobs.shift_remove(&looped.task.id);
            }
        });
        if let Job::Event { runner: slot, .. } = &scheduled.job {
            *slot.lock() = Some(runner.abort_handle());
        }
    }

    /// Whether `scheduled` is still the task's job: no edit replaced it, and no delete removed it.
    fn is_live(&self, scheduled: &Arc<ScheduledJob>) -> bool {
        self.scheduled_jobs
            .lock()
            .get(&scheduled.task.id)
            .is_some_and(|current| Arc::ptr_eq(current, scheduled))
    }

    /// Check a task triggered by event once, record what the check found, and start a
    /// run when items are pending. Returns when to check next, or `None` when the task
    /// stops checking: it is gone or paused, or the runtime is shutting down.
    async fn check_event_task(
        &'static self,
        scheduled: &Arc<ScheduledJob>,
    ) -> Option<DateTime<Utc>> {
        let task = &scheduled.task;
        let Some(check) = EventCheck::from_stored(task.event_check.as_deref()) else {
            log_error!("[CronScheduler] \"{}\" has no check it can run", task.name);
            return None;
        };
        let Job::Event { check_stop, .. } = &scheduled.job else {
            return None;
        };
        // The check runs in a task of its own. A pause, an edit or a delete aborts this
        // loop, which would drop a check it awaited directly, and a dropped command
        // check leaves its process running with no timeout. `stop` cancels
        // `check_stop` instead, and the check then ends its command.
        let found = tokio::spawn({
            let check = check.clone();
            let check_stop = check_stop.clone();
            async move { check.run(Some(check_stop)).await }
        })
        .await
        .unwrap_or_else(|err| Err(format!("The check stopped: {err}")));
        if check_stop.is_cancelled() || !self.is_live(scheduled) {
            return None;
        }
        let found = match found {
            Ok(items) => seen_items::record_check(&task.id, items)
                .await
                .map_err(|err| format!("The items could not be stored: {err}")),
            Err(reason) => Err(reason),
        };

        let id = task.id.clone();
        let row = crate::db::read(move |conn| {
            Ok(ct::cron_tasks
                .filter(ct::id.eq(&id))
                .select(CronTask::as_select())
                .first(conn)
                .optional()?)
        })
        .await;
        let row = match row {
            Ok(Some(row)) if row.is_active => row,
            Ok(_) => return None,
            Err(err) => {
                log_error!(
                    json!({ "err": err_json(&err) }),
                    "[CronScheduler] Could not read \"{}\" after its check",
                    task.name
                );
                return Some(Utc::now() + chrono::Duration::minutes(SHORTEST_WAIT_MINUTES));
            }
        };
        let now = Utc::now();
        let found_new = matches!(found, Ok(new) if new > 0);
        let wait = next_wait_minutes(
            task.check_interval_minutes,
            row.check_wait_minutes,
            found_new,
        );
        let next = now + chrono::Duration::minutes(wait);
        let mut changes = CronTaskChangeset {
            last_check_at: Some(Some(now)),
            check_wait_minutes: Some(Some(wait)),
            next_run_at: Some(Some(next)),
            failed_checks: Some(0),
            failing_since: Some(None),
            ..CronTaskChangeset::default()
        };
        let mut paused = None;
        if let Err(reason) = &found {
            let failed = row.failed_checks + 1;
            let since = row.failing_since.unwrap_or(now);
            log_warn!(
                "[CronScheduler] The check of \"{}\" failed: {}",
                task.name,
                reason
            );
            changes.failed_checks = Some(failed);
            changes.failing_since = Some(Some(since));
            if pauses(failed, since, now) {
                changes.is_active = Some(false);
                changes.next_run_at = Some(None);
                paused = Some((failed, reason.clone()));
            }
        }
        let id = task.id.clone();
        let written = crate::db::run(move |conn| {
            diesel::update(ct::cron_tasks.filter(ct::id.eq(&id)))
                .set(&changes)
                .execute(conn)?;
            Ok(())
        })
        .await;
        if let Err(err) = written {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[CronScheduler] Could not record the check of \"{}\"",
                task.name
            );
        }
        if let Some((failed, reason)) = paused {
            self.report_paused_check(task, failed, &reason).await;
            return None;
        }
        if found.is_ok() {
            self.run_pending_items(task, false).await;
        }
        Some(next)
    }

    /// Start a run of the task when it has items no run has handled. At boot, a task
    /// whose runs stopped the runtime on too many boots gives up its items instead.
    async fn run_pending_items(&'static self, task: &BackendCronTask, after_restart: bool) {
        let pending = match seen_items::pending(&task.id).await {
            Ok(pending) => pending,
            Err(err) => {
                log_error!(
                    json!({ "err": err_json(&err) }),
                    "[CronScheduler] Could not read the new items of \"{}\"",
                    task.name
                );
                return;
            }
        };
        if pending.is_empty() {
            return;
        }
        if after_restart && self.gives_up(task) {
            let ids = pending.into_iter().map(|item| item.id).collect();
            if let Err(err) = seen_items::mark_handled(&task.id, ids).await {
                log_error!(
                    json!({ "err": err_json(&err) }),
                    "[CronScheduler] Could not give up the new items of \"{}\"",
                    task.name
                );
            }
            return;
        }
        let task = task.clone();
        tokio::spawn(async move {
            self.execute_task(task, after_restart).await;
        });
    }

    /// Tell the task's target that its failing check paused it. The scheduler owns the
    /// `cron task paused` event.
    async fn report_paused_check(&self, task: &BackendCronTask, failed: i64, reason: &str) {
        log_warn!(
            "[CronScheduler] Paused \"{}\" after {} failed checks",
            task.name,
            failed
        );
        let mut props = IndexMap::new();
        props.insert("agent.id".to_string(), task.agent_id.clone());
        props.insert("cron.task.id".to_string(), task.id.clone());
        props.insert("cron.failed_checks".to_string(), failed.to_string());
        if let Some(check) = EventCheck::from_stored(task.event_check.as_deref()) {
            props.insert("cron.check".to_string(), check.kind().to_string());
        }
        track_event("cron task paused", Some(&task.user_id), Some(props));

        let content = format!(
            "**Task: {}**\n\nI paused this task because its check failed {failed} times in a row. The last error was: {reason}\n\nResume the task when the check works again.",
            task.name
        );
        let target = DeliveryTarget {
            deliver_to: task.deliver_to.clone(),
            channel_ids: parse_comma_list(task.channel_ids.as_deref()),
        };
        let delivered = DELIVERY_TARGET_SERVICE
            .deliver(
                &task.agent_id,
                &task.user_id,
                &target,
                &content,
                TargetTrigger::CronTask,
                TargetPublishOptions::default(),
            )
            .await;
        let kept = match delivered {
            Ok(delivery) if delivery.message.is_some() => Ok(()),
            Ok(_) => OUTBOUND_MESSAGE_SERVICE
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
                .await
                .map(|_| ()),
            Err(err) => Err(err),
        };
        if let Err(err) = kept {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[CronScheduler] Could not post the pause of \"{}\"",
                task.name
            );
        }
    }

    /// Run a one-shot, then delete it. A run of the task's earlier schedule ends first. An edit or a
    /// delete that replaced or removed this job before the start leaves this one nothing to do. One a
    /// shutdown interrupts stays, and the next boot runs it.
    async fn run_one_shot(&'static self, scheduled: Arc<ScheduledJob>, after_restart: bool) {
        let task = scheduled.task.clone();
        let earlier = self.running_tasks.lock().get(&task.id).cloned();
        if let Some(earlier) = earlier {
            earlier.await;
        }
        let started = self
            .with_task_lock(&task.id, async {
                let mut jobs = self.scheduled_jobs.lock();
                if !jobs
                    .get(&task.id)
                    .is_some_and(|current| Arc::ptr_eq(current, &scheduled))
                {
                    return false;
                }
                jobs.shift_remove(&task.id);
                self.fired_one_shots.lock().insert(task.id.clone());
                true
            })
            .await;
        if !started {
            return;
        }

        if self.execute_task(task.clone(), after_restart).await
            && let Err(err) = self.delete_cron_task(&task.id).await
        {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[CronScheduler] Failed to delete one-shot task {}",
                task.id
            );
        }
        self.fired_one_shots.lock().remove(&task.id);
    }

    /// Edit a stored task and re-register it. Values are trimmed, and a schedule is read again from
    /// now. `owner` limits the edit to that user's and agent's tasks, and `invoke_mode` is as for
    /// `schedule_task`. An edit that changes nothing writes nothing.
    pub async fn update_task(
        &'static self,
        task_id: &str,
        changes: CronTaskChanges,
        opts: UpdateTaskOptions,
    ) -> anyhow::Result<CronTaskEdit> {
        let name = changes
            .name
            .as_deref()
            .map(|name| js::trim(name).to_string());
        let schedule = changes
            .schedule
            .as_deref()
            .map(|schedule| js::trim(schedule).to_string());
        let instruction = changes
            .instruction
            .as_deref()
            .map(|instruction| js::trim(instruction).to_string());
        if name.as_deref() == Some("") {
            return Ok(CronTaskEdit::Invalid {
                field: CronTaskField::Name,
                error: "Name is required".to_string(),
            });
        }
        if schedule.as_deref() == Some("") {
            return Ok(CronTaskEdit::Invalid {
                field: CronTaskField::Schedule,
                error: "Schedule is required".to_string(),
            });
        }
        if let Some(Some(minutes)) = changes.check_interval_minutes
            && let Some(error) = check_interval_refusal(minutes)
        {
            return Ok(CronTaskEdit::Invalid {
                field: CronTaskField::CheckIntervalMinutes,
                error,
            });
        }

        self.with_task_lock(task_id, async {
            let id = task_id.to_string();
            let owner = opts.owner.clone();
            let task = crate::db::run(move |conn| {
                let mut query = ct::cron_tasks
                    .filter(ct::id.eq(id))
                    .select(CronTask::as_select())
                    .into_boxed();
                if let Some(owner) = owner {
                    query = query
                        .filter(ct::user_id.eq(owner.user_id))
                        .filter(ct::agent_id.eq(owner.agent_id));
                }
                Ok(query.first(conn).optional()?)
            })
            .await?;
            let Some(task) = task else {
                return Ok(CronTaskEdit::NotFound {
                    error: "Cron task not found".to_string(),
                });
            };
            if self.fired_one_shots.lock().contains(task_id) {
                return Ok(CronTaskEdit::Running {
                    error: "This task is running now, and it is removed when the run ends"
                        .to_string(),
                });
            }
            let is_event = task.trigger == EVENT_TRIGGER;
            if is_event && schedule.is_some() {
                return Ok(CronTaskEdit::Invalid {
                    field: CronTaskField::Schedule,
                    error: "A task triggered by event has no schedule. Set checkIntervalMinutes to change how often it checks.".to_string(),
                });
            }
            if !is_event
                && (changes.event_check.is_some() || changes.check_interval_minutes.is_some())
            {
                return Ok(CronTaskEdit::Invalid {
                    field: CronTaskField::Check,
                    error: "Only a task triggered by event has a check".to_string(),
                });
            }
            if matches!(changes.workflow, Some(Some(_)))
                && task.thread_id.as_deref().is_some_and(|thread| !thread.is_empty())
            {
                return Ok(CronTaskEdit::Invalid {
                    field: CronTaskField::Workflow,
                    error: "This task continues a conversation, so it runs one agent turn and has no workflow".to_string(),
                });
            }
            let current_check = EventCheck::from_stored(task.event_check.as_deref());
            let new_check = changes
                .event_check
                .clone()
                .filter(|check| current_check.as_ref() != Some(check));
            // A new check runs once now: it has to work, and what it finds is not new.
            let baseline = match &new_check {
                Some(check) => match check.run(None).await {
                    Ok(items) => Some(items),
                    Err(reason) => {
                        return Ok(CronTaskEdit::Invalid {
                            field: CronTaskField::Check,
                            error: format!("The check failed: {reason}"),
                        });
                    }
                },
                None => None,
            };

            let mut timing = (task.schedule.clone(), task.next_run_at);
            if let Some(schedule) = &schedule {
                let parsed = parse_schedule(
                    schedule,
                    ScheduleOptions {
                        timezone: Some(self.timezone()),
                        now: None,
                    },
                )?;
                if !parsed.is_one_shot && !validate_cron(&parsed.cron_expression) {
                    return Ok(CronTaskEdit::Invalid {
                        field: CronTaskField::Schedule,
                        error: format!("Invalid cron expression: {}", parsed.cron_expression),
                    });
                }
                // As in `schedule_task`, only a one-off task continues a conversation.
                if !parsed.is_one_shot
                    && task.thread_id.as_deref().is_some_and(|thread| !thread.is_empty())
                {
                    return Ok(CronTaskEdit::Invalid {
                        field: CronTaskField::Schedule,
                        error: "This task continues a conversation, so it can only run once, such as \"in 10 minutes\"".to_string(),
                    });
                }
                timing = (parsed.cron_expression, parsed.next_run_at);
            }

            let delivery = read_task_delivery(
                &TaskDeliveryChanges {
                    deliver_to: changes.deliver_to.clone(),
                    channel_ids: changes.channel_ids.clone(),
                },
                &task.agent_id,
                &CurrentTaskDelivery {
                    deliver_to: task.deliver_to.clone(),
                    channel_ids: task.channel_ids.clone(),
                    thread_id: task.thread_id.clone(),
                },
            )
            .await?;
            let delivery = match delivery {
                Ok(delivery) => delivery,
                Err(refusal) => {
                    return Ok(CronTaskEdit::Invalid {
                        field: refusal.field,
                        error: refusal.error,
                    });
                }
            };

            let new_name = name.clone().unwrap_or_else(|| task.name.clone());
            let new_instruction = instruction
                .clone()
                .unwrap_or_else(|| task.instruction.clone());
            let new_active = changes.is_active.unwrap_or(task.is_active);
            let resumed = new_active && !task.is_active;
            let new_interval = changes
                .check_interval_minutes
                .unwrap_or(task.check_interval_minutes);
            let new_workflow = match &changes.workflow {
                Some(workflow) => workflow.as_ref().map(Workflow::stored),
                None => task.workflow.clone(),
            };
            let new_prompt = effective_instruction(&new_name, &new_instruction)
                != effective_instruction(&task.name, &task.instruction);
            let unchanged = new_name == task.name
                && new_instruction == task.instruction
                && timing.0 == task.schedule
                && timing.1.map(|at| at.timestamp_millis())
                    == task.next_run_at.map(|at| at.timestamp_millis())
                && delivery.deliver_to == task.deliver_to
                && delivery.channel_ids == task.channel_ids
                && new_active == task.is_active
                && new_interval == task.check_interval_minutes
                && new_workflow == task.workflow
                && baseline.is_none();
            if unchanged {
                return Ok(CronTaskEdit::Updated { task });
            }

            let mut write = CronTaskChangeset {
                name: Some(new_name),
                instruction: Some(new_instruction.clone()),
                schedule: Some(timing.0),
                next_run_at: Some(timing.1),
                deliver_to: Some(delivery.deliver_to),
                channel_ids: Some(delivery.channel_ids),
                search_scope: Some(
                    SearchScope::from_stored(task.search_scope.as_deref())
                        .narrowed(opts.search_scope.clone())
                        .stored(),
                ),
                is_active: Some(new_active),
                check_interval_minutes: Some(new_interval),
                workflow: Some(new_workflow.clone()),
                ..CronTaskChangeset::default()
            };
            // A new prompt or workflow starts with no send record.
            if new_prompt || new_workflow != task.workflow {
                write.last_send = Some(None);
            }
            // A resume, and a new check (it just ran fine), start the failures over.
            if resumed || new_check.is_some() {
                write.failed_checks = Some(0);
                write.failing_since = Some(None);
            }
            // A new check or interval starts the waits over; a resumed task checks at once.
            let now = Utc::now();
            if new_check.is_some() || new_interval != task.check_interval_minutes {
                let wait = next_wait_minutes(new_interval, None, true);
                write.next_run_at = Some(Some(now + chrono::Duration::minutes(wait)));
                write.check_wait_minutes = Some(None);
            }
            if is_event && resumed {
                write.next_run_at = Some(Some(now));
                write.check_wait_minutes = Some(None);
            }
            if let Some(check) = &new_check {
                write.event_check = Some(Some(check.stored()));
                write.last_check_at = Some(Some(now));
            }

            let id = task_id.to_string();
            let changes = write;
            // A new check and its baseline are written together, as at creation.
            let updated = crate::db::run(move |conn| {
                conn.immediate_transaction(|conn| {
                    let count = diesel::update(ct::cron_tasks.filter(ct::id.eq(&id)))
                        .set(&changes)
                        .execute(conn)?;
                    if count == 0 {
                        return Ok(None);
                    }
                    if let Some(items) = &baseline {
                        seen_items::record_baseline_in(conn, &id, items)?;
                    }
                    Ok(Some(
                        ct::cron_tasks
                            .filter(ct::id.eq(&id))
                            .select(CronTask::as_select())
                            .first(conn)?,
                    ))
                })
            })
            .await?;
            let Some(updated) = updated else {
                return Ok(CronTaskEdit::NotFound {
                    error: "Cron task not found".to_string(),
                });
            };
            self.schedule_task(
                to_backend_cron_task(&updated),
                ScheduleTaskOptions {
                    source: Some(ScheduleSource::Update),
                    invoke_mode: opts.invoke_mode.clone(),
                },
            );
            Ok(CronTaskEdit::Updated { task: updated })
        })
        .await
    }

    /// Remove the job of a deleted task. The scheduler owns the `cron task deleted` event, and
    /// `invoke_mode` is as for `schedule_task`.
    pub fn unschedule_task(&self, task_id: &str, user_id: Option<&str>, invoke_mode: Option<&str>) {
        self.stop_job(task_id);
        let mut props = agent_props();
        props.insert("cron.task.id".to_string(), task_id.to_string());
        if let Some(mode) = invoke_mode.filter(|mode| !mode.is_empty()) {
            props.insert("invoke.mode".to_string(), mode.to_string());
        }
        track_event("cron task deleted", user_id, Some(props));
    }

    /// When a task next runs: the stored time of a one-shot, else what its running cron job
    /// reports. `None` for a task this process has not scheduled, such as a paused one.
    pub fn next_run_for(&self, task_id: &str) -> Option<DateTime<Utc>> {
        let scheduled = self.scheduled_jobs.lock().get(task_id).cloned()?;
        if scheduled.is_one_shot {
            return scheduled.task.next_run_at.as_deref().and_then(parse_iso);
        }
        scheduled.job.next_run()
    }

    /// Stop and drop the in-memory job, with no telemetry side effects.
    fn stop_job(&self, task_id: &str) {
        let removed = self.scheduled_jobs.lock().shift_remove(task_id);
        if let Some(scheduled) = removed {
            scheduled.job.stop();
        }
    }

    /// What the task's last sending run sent and what the newest run after it reported, as its row
    /// stores them. A failed read is logged and reads as none.
    async fn last_send_of(&self, task: &BackendCronTask) -> Option<TaskLastSend> {
        let id = task.id.clone();
        let stored = crate::db::read(move |conn| {
            Ok(ct::cron_tasks
                .filter(ct::id.eq(&id))
                .select(ct::last_send)
                .first::<Option<String>>(conn)
                .optional()?
                .flatten())
        })
        .await;
        match stored {
            Ok(stored) => stored.and_then(|json| serde_json::from_str(&json).ok()),
            Err(err) => {
                log_warn!(
                    json!({ "err": err_json(&err) }),
                    "[CronScheduler] Could not read what \"{}\" last sent",
                    task.name
                );
                None
            }
        }
    }

    /// A run that sent replaces the record. Answers whether the run sent.
    async fn note_sends(&self, task: &BackendCronTask, tool_calls: &[ToolCallRecord]) -> bool {
        let messages = sent_messages(tool_calls);
        if messages.is_empty() {
            return false;
        }
        let record = TaskLastSend {
            messages: messages.join("\n"),
            at: now_ms(),
            latest_report: None,
            reports: None,
        };
        self.change_last_send(task, move |_| Some(record)).await;
        true
    }

    /// A later run's result, so the next run reads whether the finding still held. An empty result says nothing.
    async fn note_report(&self, task: &BackendCronTask, body: &str) {
        let text = visible_text(body);
        if text.is_empty() {
            return;
        }
        let report = TaskReport { text, at: now_ms() };
        self.change_last_send(task, move |stored| {
            stored.map(|record| TaskLastSend {
                latest_report: Some(report),
                ..record
            })
        })
        .await;
    }

    /// End a run a shutdown stopped. It delivers nothing, and a message it sent stays in history
    /// and, for an unbound task, in the send record the next process reads. Answers whether the
    /// run ends: one that sent nothing stays due, and one that sent already reached people, as a
    /// run again after the restart would send it twice. A run on new items, and an agent step of a
    /// workflow, ends as well when it did anything a second run would repeat (`acted_outside`),
    /// such as a comment an MCP tool posted.
    async fn end_stopped_run(
        &self,
        task: &BackendCronTask,
        bound_thread_id: Option<&str>,
        items: Option<&[CheckItem]>,
        tool_calls: &[ToolCallRecord],
        last_text: &str,
        model_messages: Option<StoredMessages>,
    ) -> anyhow::Result<bool> {
        let visible = visible_text(last_text);
        let stopped_text = if visible.is_empty() {
            WITHHELD_RUN_TEXT.to_string()
        } else {
            visible
        };
        let content = match bound_thread_id {
            Some(_) => stopped_text,
            None => format!("**Task: {}**\n\n{}", task.name, stopped_text),
        };
        OUTBOUND_MESSAGE_SERVICE
            .keep_withheld_run(WithheldRun {
                agent_id: task.agent_id.clone(),
                user_id: task.user_id.clone(),
                thread_id: bound_thread_id.map(str::to_string),
                content,
                triggered_by: MessageTrigger::CronTask,
                trigger_name: None,
                tool_calls: tool_calls.to_vec(),
                model_messages,
            })
            .await?;
        let sent = match bound_thread_id {
            Some(_) => !sent_message_list(tool_calls).is_empty(),
            None => self.note_sends(task, tool_calls).await,
        };
        Ok(sent
            || (ends_when_it_acted(task.workflow.as_deref(), items.is_some())
                && outside_actions::acted_outside(tool_calls).await))
    }

    /// Change the task's send record in one transaction with the check that the task still has the
    /// prompt and workflow the run started with, so a run an edit overtook records nothing.
    /// `change` gets the stored record and answers the one to store; `None` leaves it as it is. A
    /// failed write is logged.
    async fn change_last_send(
        &self,
        task: &BackendCronTask,
        change: impl FnOnce(Option<TaskLastSend>) -> Option<TaskLastSend> + Send + 'static,
    ) {
        let id = task.id.clone();
        let prompt = effective_instruction(&task.name, &task.instruction);
        let workflow = task.workflow.clone();
        let written = crate::db::run(move |conn| {
            conn.immediate_transaction(|conn| {
                let row = ct::cron_tasks
                    .filter(ct::id.eq(&id))
                    .select((ct::name, ct::instruction, ct::workflow, ct::last_send))
                    .first::<(String, String, Option<String>, Option<String>)>(conn)
                    .optional()?;
                let Some((stored_name, stored_instruction, stored_workflow, stored)) = row else {
                    return Ok(());
                };
                if effective_instruction(&stored_name, &stored_instruction) != prompt
                    || stored_workflow != workflow
                {
                    return Ok(());
                }
                let stored = stored.and_then(|json| serde_json::from_str(&json).ok());
                let Some(record) = change(stored) else {
                    return Ok(());
                };
                let changes = CronTaskChangeset {
                    last_send: Some(Some(serde_json::to_string(&record)?)),
                    ..CronTaskChangeset::default()
                };
                diesel::update(ct::cron_tasks.filter(ct::id.eq(&id)))
                    .set(&changes)
                    .execute(conn)?;
                Ok(())
            })
        })
        .await;
        if let Err(err) = written {
            log_warn!(
                json!({ "err": err_json(&err) }),
                "[CronScheduler] Could not store what \"{}\" sent",
                task.name
            );
        }
    }

    /// A run ended: store when, and when the task next runs. Without a run, stores
    /// the next run alone. A one-shot is deleted instead, so this is for a
    /// recurring task. A run can delete its own task, so the write accepts a
    /// missing row. A failed write is logged; the stored time then reads as due,
    /// and the next boot runs the task once more.
    async fn record_run(&self, task_id: &str, ran_at: Option<DateTime<Utc>>) {
        let scheduled = self.scheduled_jobs.lock().get(task_id).cloned();
        let Some(scheduled) = scheduled.filter(|scheduled| !scheduled.is_one_shot) else {
            return;
        };
        let changes = CronTaskChangeset {
            next_run_at: Some(scheduled.job.next_run()),
            last_run_at: ran_at.map(Some),
            ..CronTaskChangeset::default()
        };
        let id = task_id.to_string();
        let written = crate::db::run(move |conn| {
            diesel::update(ct::cron_tasks.filter(ct::id.eq(&id)))
                .set(&changes)
                .execute(conn)?;
            Ok(())
        })
        .await;
        if let Err(err) = written {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[CronScheduler] Failed to record the run of task {}",
                task_id
            );
        }
    }

    async fn delete_cron_task(&self, task_id: &str) -> anyhow::Result<()> {
        let id = task_id.to_string();
        crate::db::run(move |conn| {
            diesel::delete(ct::cron_tasks.filter(ct::id.eq(&id))).execute(conn)?;
            Ok(())
        })
        .await
    }

    /// Run a task once. False when a shutdown stopped the run before it delivered,
    /// which leaves the run due. `after_restart` tells the model that a run of the
    /// task may have stopped part-way at a restart. An overlapping run is skipped
    /// (`[CronScheduler] "<name>" is still running — skipping overlapping run`) and
    /// answers true.
    async fn execute_task(&'static self, task: BackendCronTask, after_restart: bool) -> bool {
        let run = {
            let mut running = self.running_tasks.lock();
            if running.contains_key(&task.id) {
                drop(running);
                log_warn!(
                    "[CronScheduler] \"{}\" is still running — skipping overlapping run",
                    task.name
                );
                return true;
            }
            let task_id = task.id.clone();
            let finished_id = task.id.clone();
            let handle = tokio::spawn(async move {
                let ran = self.run_task(task, after_restart).await;
                self.running_tasks.lock().remove(&finished_id);
                ran
            });
            let run = async move { handle.await.unwrap_or(true) }.boxed().shared();
            running.insert(task_id, run.clone());
            run
        };
        run.await
    }

    /// The body of one run: invoke, deliver per the task, record the outcome.
    async fn run_task(&'static self, task: BackendCronTask, after_restart: bool) -> bool {
        // A task triggered by event runs on the items no run has handled, and with none it has nothing to do.
        let items = if task.is_event() {
            match seen_items::pending(&task.id).await {
                Ok(items) if !items.is_empty() => Some(items),
                Ok(_) => return true,
                Err(err) => {
                    log_error!(
                        json!({ "err": err_json(&err) }),
                        "[CronScheduler] Could not read the new items of \"{}\"",
                        task.name
                    );
                    return true;
                }
            }
        } else {
            None
        };
        let workflow = Workflow::from_stored(task.workflow.as_deref());
        let resumed = workflow
            .as_ref()
            .and_then(|_| self.resumed_runs.lock().remove(&task.id));
        let items = items.map(|items| workflow_run::items_of_run(items, resumed.as_ref()));
        // A run that stops the process leaves its row, so the bound counts the boots that run it again.
        let payload = resumed
            .as_ref()
            .map(workflow_run::payload)
            .unwrap_or_else(|| json!({}));
        if let Err(err) = PENDING_WORK_SERVICE
            .begin(PendingWorkKind::Cron, &task.id, payload)
            .await
        {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[CronScheduler] Could not record the run of \"{}\"",
                task.name
            );
        }
        let start_time = now_ms();
        let bound_thread_id = task.thread_id.clone().filter(|thread| !thread.is_empty());
        let instruction = effective_instruction(&task.name, &task.instruction);

        log_info!(
            "[CronScheduler] Executing \"{}\" for user {}",
            task.name,
            task.user_id
        );

        let mut sent_calls: Vec<ToolCallRecord> = Vec::new();
        let mut acted = false;
        let mut stopped = false;
        let mut failed = false;
        let mut steps = StepsRun::default();
        let ran = match &workflow {
            Some(workflow) => {
                self.run_workflow(
                    &task,
                    workflow,
                    resumed,
                    after_restart,
                    start_time,
                    items.as_deref(),
                    &mut sent_calls,
                    &mut acted,
                    &mut stopped,
                    &mut failed,
                    &mut steps,
                )
                .await
            }
            None => {
                steps.agent = 1;
                self.run_task_body(
                    &task,
                    after_restart,
                    start_time,
                    bound_thread_id.as_deref(),
                    &instruction,
                    items.as_deref(),
                    &mut sent_calls,
                    &mut stopped,
                    &mut failed,
                )
                .await
            }
        };
        let ran = match ran {
            Ok(end) => {
                if let Some(result) = end.result {
                    self.track_run(&task, result, &sent_calls, start_time, &steps);
                }
                end.ran
            }
            Err(error) => {
                log_error!("[CronScheduler] \"{}\" failed: {}", task.name, error);
                self.track_run(&task, "error", &sent_calls, start_time, &steps);
                failed = true;
                true
            }
        };
        // Every way out of the run, a failure included, is a run that ended,
        // except a shutdown before the delivery, which leaves the run due.
        if !stopped {
            if let Some(items) = items {
                self.end_event_run(&task, items, failed, acted, &sent_calls)
                    .await;
            }
            self.record_run(&task.id, Some(Utc::now())).await;
            PENDING_WORK_SERVICE.finish(PendingWorkKind::Cron, &task.id);
        }
        ran
    }

    /// Mark a run's items handled. A failed run that only read (`acted_outside`: no
    /// message, command or MCP action a retry could repeat) keeps them pending for
    /// the run after the next check, up to `MAX_FAILED_EVENT_RUNS` runs in a row.
    /// `acted` says a workflow run acted in a way `sent_calls` does not show, such as
    /// before a restart.
    async fn end_event_run(
        &self,
        task: &BackendCronTask,
        items: Vec<CheckItem>,
        failed: bool,
        acted: bool,
        sent_calls: &[ToolCallRecord],
    ) {
        let retry = failed && !acted && !outside_actions::acted_outside(sent_calls).await && {
            let mut counts = self.failed_event_runs.lock();
            let count = counts.entry(task.id.clone()).or_insert(0);
            *count += 1;
            *count < MAX_FAILED_EVENT_RUNS
        };
        if retry {
            log_warn!(
                "[CronScheduler] The run of \"{}\" failed; its {} new items stay pending",
                task.name,
                items.len()
            );
            return;
        }
        if failed {
            log_warn!(
                "[CronScheduler] \"{}\" gives up {} new items after a failed run",
                task.name,
                items.len()
            );
        }
        self.failed_event_runs.lock().remove(&task.id);
        let handled = items.into_iter().map(|item| item.id).collect();
        if let Err(err) = seen_items::mark_handled(&task.id, handled).await {
            log_error!(
                json!({ "err": err_json(&err) }),
                "[CronScheduler] Could not mark the items of \"{}\" handled",
                task.name
            );
        }
    }

    /// `cron task executed`, with the messages the run's tool calls sent and the
    /// steps it ran.
    fn track_run(
        &self,
        task: &BackendCronTask,
        result: &str,
        sent_calls: &[ToolCallRecord],
        start_time: i64,
        steps: &StepsRun,
    ) {
        let mut props = IndexMap::from([
            ("agent.id".to_string(), task.agent_id.clone()),
            ("cron.task.id".to_string(), task.id.clone()),
            ("cron.result".to_string(), result.to_string()),
            (
                "cron.messages_sent".to_string(),
                sent_message_list(sent_calls).len().to_string(),
            ),
            (
                "cron.continue_in_thread".to_string(),
                task.thread_id
                    .as_deref()
                    .is_some_and(|thread| !thread.is_empty())
                    .to_string(),
            ),
            ("cron.deliver_to".to_string(), task.deliver_to.clone()),
            ("cron.trigger".to_string(), task.trigger.clone()),
            (
                "cron.duration_ms".to_string(),
                (now_ms() - start_time).to_string(),
            ),
            (
                "cron.workflow.code_steps_run".to_string(),
                steps.code.to_string(),
            ),
            (
                "cron.workflow.agent_steps_run".to_string(),
                steps.agent.to_string(),
            ),
        ]);
        if let Some(kind) = steps.failed {
            props.insert(
                "cron.workflow.failed_step".to_string(),
                kind.as_str().to_string(),
            );
        }
        track_event("cron task executed", Some(&task.user_id), Some(props));
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_task_body(
        &'static self,
        task: &BackendCronTask,
        after_restart: bool,
        start_time: i64,
        bound_thread_id: Option<&str>,
        instruction: &str,
        items: Option<&[CheckItem]>,
        sent_calls: &mut Vec<ToolCallRecord>,
        stopped: &mut bool,
        failed: &mut bool,
    ) -> anyhow::Result<TurnEnd> {
        let shutdown = PENDING_WORK_SERVICE.shutdown_signal();
        // A thread-bound ("continue in this conversation") task resumes in its
        // originating thread; make sure that thread still exists before invoking —
        // it may have been deleted since scheduling (the cascade removes the row,
        // but the in-memory one-shot timer can still fire).
        if let Some(bound) = bound_thread_id {
            let id = bound.to_string();
            let thread: Option<String> = crate::db::run(move |conn| {
                Ok(t::conversation_threads
                    .filter(t::id.eq(&id))
                    .select(t::id)
                    .first(conn)
                    .optional()?)
            })
            .await?;
            if thread.is_none() {
                log_warn!(
                    "[CronScheduler] \"{}\" thread {} is gone — skipping",
                    task.name,
                    bound
                );
                return Ok(TurnEnd::skipped());
            }
        }
        // A task that continues a conversation single-thread mode hides reads no history:
        // its answer goes to the one conversation (see `publish`), which that history is
        // not part of. It still delivers as a bound task, to its own channel alone.
        let history_thread_id = match bound_thread_id {
            Some(bound) if CONVERSATION_SERVICE.writable_thread_id(bound).await? == bound => {
                Some(bound.to_string())
            }
            _ => None,
        };
        let target = DeliveryTarget {
            deliver_to: task.deliver_to.clone(),
            channel_ids: parse_comma_list(task.channel_ids.as_deref()),
        };

        let last_send = if bound_thread_id.is_some() {
            None
        } else {
            self.last_send_of(task).await
        };
        // Invoke LLM directly (in-process). A bound task runs against its thread so
        // it sees the conversation history and can re-schedule another "wait" to
        // keep polling in-thread.
        let mut request = InvokeRequest {
            user_id: task.user_id.clone(),
            agent_id: task.agent_id.clone(),
            mode: InvokeMode::Cron,
            // No further than the run that scheduled the task.
            search_scope_limit: SearchScope::from_stored(task.search_scope.as_deref()),
            source_id: Some(task.id.clone()),
            prompt: match (bound_thread_id, items) {
                (Some(_), _) => instruction.to_string(),
                (None, Some(items)) => event_run_prompt(instruction, items, last_send.as_ref()),
                (None, None) => scheduled_run_prompt(instruction, last_send.as_ref()),
            },
            after_restart,
            abort_signal: Some(shutdown.clone()),
            ..InvokeRequest::default()
        };
        if let Some(thread_id) = &history_thread_id {
            request.thread_id = Some(thread_id.clone());
            request.origin_channel = task.origin_channel.as_deref().and_then(ChannelName::parse);
            request.origin_channel_id = task.origin_channel_id.clone();
        }
        // An unbound task posts within its delivery target, and only an unbound task recurs.
        if bound_thread_id.is_none() {
            request.posting_ceiling = Some(
                DELIVERY_TARGET_SERVICE
                    .ceiling(&task.agent_id, &target)
                    .await?,
            );
            request.last_send = last_send;
        }
        let result = invoke(request).await?;
        // Kept before any later step can fail, so a run that ends in an error still
        // reports what its tool calls did.
        *sent_calls = result.tool_calls.clone();
        // A run that continues a conversation replies there as itself. One outside a
        // conversation posts under the task's name, and its message replays from that
        // text.
        let model_messages = bound_thread_id.and_then(|_| StoredMessages::of_steps(&result.steps));
        let withheld = |thread_id: Option<&str>, content: String| WithheldRun {
            agent_id: task.agent_id.clone(),
            user_id: task.user_id.clone(),
            thread_id: thread_id.map(str::to_string),
            content,
            triggered_by: MessageTrigger::CronTask,
            trigger_name: None,
            tool_calls: result.tool_calls.clone(),
            model_messages: thread_id.and(model_messages.clone()),
        };
        let last_text = result
            .steps
            .last()
            .map(|step| step.text.clone())
            .unwrap_or_default();
        // From here the run delivers, so a shutdown that starts later lets it end.
        if shutdown.is_cancelled() {
            if self
                .end_stopped_run(
                    task,
                    bound_thread_id,
                    items,
                    &result.tool_calls,
                    &last_text,
                    model_messages.clone(),
                )
                .await?
            {
                return Ok(TurnEnd::skipped());
            }
            *stopped = true;
            return Ok(TurnEnd {
                ran: false,
                result: None,
                text: String::new(),
            });
        }

        // Build channel-neutral routing for a bound task once (the origin
        // channel's own thread, recovered from the thread row); none for unbound.
        let channel_context = match bound_thread_id {
            Some(bound) => Some(
                MESSAGE_DELIVERY_SERVICE
                    .thread_context(
                        bound,
                        task.origin_channel.as_deref(),
                        task.origin_channel_id.as_deref(),
                    )
                    .await?
                    .context,
            ),
            None => None,
        };

        // A run that ended in an error, the spending limit included, did not do its work.
        *failed = result.error.is_some();
        let sent = bound_thread_id.is_none() && self.note_sends(task, &result.tool_calls).await;
        let tool_calls = (!result.tool_calls.is_empty()).then(|| result.tool_calls.clone());

        // Budget exceeded — notify user and record the attempt
        if let Some(error) = result
            .error
            .as_ref()
            .filter(|error| error.kind == InvokeErrorType::BudgetExceeded)
        {
            let detail = error
                .detail
                .as_deref()
                .filter(|detail| !detail.is_empty())
                .map(|detail| format!(": {detail}"))
                .unwrap_or_default();
            let budget_message = format!(
                "**Task: {}**\n\nThis task could not run — your organization's AI spending limit has been reached{detail}. Please contact your administrator to increase the budget.",
                task.name
            );
            // The tool calls of the steps before the limit go with the notice, so a
            // message the run already sent stays in its history.
            match bound_thread_id {
                Some(bound) => {
                    MESSAGE_DELIVERY_SERVICE
                        .publish(
                            &task.user_id,
                            bound,
                            &budget_message,
                            MessageTrigger::CronTask,
                            PublishOptions {
                                tool_calls,
                                channel_context,
                                ..PublishOptions::default()
                            },
                        )
                        .await?;
                }
                None => {
                    let delivery = DELIVERY_TARGET_SERVICE
                        .deliver(
                            &task.agent_id,
                            &task.user_id,
                            &target,
                            &budget_message,
                            TargetTrigger::CronTask,
                            TargetPublishOptions {
                                tool_calls,
                                ..TargetPublishOptions::default()
                            },
                        )
                        .await?;
                    if delivery.message.is_none() {
                        OUTBOUND_MESSAGE_SERVICE
                            .keep_withheld_run(withheld(None, budget_message))
                            .await?;
                    }
                }
            }
            return Ok(TurnEnd::ended("budget_exceeded", String::new()));
        }

        // Use only the last step's text (the final summary), not intermediate step texts
        let response_text = visible_text(&last_text);
        let body = if response_text.is_empty() {
            result.response.clone()
        } else {
            response_text.clone()
        };
        // A failed run's text is the error, not a finding.
        if bound_thread_id.is_none() && !sent && result.error.is_none() {
            self.note_report(task, &body).await;
        }

        if let Some(bound) = bound_thread_id {
            // A continuation replies in its conversation, with no "Task"
            // header. An empty reply is a wait with nothing to say yet.
            if !response_text.is_empty() {
                // A continuation places images as a chat reply does (see share_file's
                // description). Its run gives `invoke` no workspace root, so placement
                // reads the default workspace too.
                let (content, attachment_ids) = place_reply_images(
                    bound,
                    &response_text,
                    result.attachment_ids.as_deref().unwrap_or_default(),
                    None,
                )
                .await;
                MESSAGE_DELIVERY_SERVICE
                    .publish(
                        &task.user_id,
                        bound,
                        &content,
                        MessageTrigger::CronTask,
                        PublishOptions {
                            tool_calls,
                            attachment_ids: Some(attachment_ids).filter(|ids| !ids.is_empty()),
                            model_messages: model_messages.clone(),
                            channel_context,
                            ..PublishOptions::default()
                        },
                    )
                    .await?;
            } else {
                OUTBOUND_MESSAGE_SERVICE
                    .keep_withheld_run(withheld(Some(bound), body))
                    .await?;
            }
            log_info!(
                "[CronScheduler] \"{}\" completed in {}ms",
                task.name,
                now_ms() - start_time
            );
            let result = if response_text.is_empty() {
                "silent"
            } else {
                "posted"
            };
            return Ok(TurnEnd::ended(result, response_text));
        }

        // An unbound run reaches people only through what the agent posted. A run
        // that ended in an error could not post what happened, so its result goes
        // to the task's target, as does that of a run that posted nothing because
        // the risk gate refused a tool call or it ran out of steps. A run that did
        // post keeps its closing line, which says where it posted, to itself.
        let content = format!("**Task: {}**\n\n{}", task.name, body);
        let failed = result.error.is_some()
            || (!sent && (has_risk_blocked_call(&result.tool_calls)? || result.step_limit_reached));
        let message = if failed {
            DELIVERY_TARGET_SERVICE
                .deliver(
                    &task.agent_id,
                    &task.user_id,
                    &target,
                    &content,
                    TargetTrigger::CronTask,
                    TargetPublishOptions {
                        tool_calls,
                        attachment_ids: result.attachment_ids.clone(),
                        ..TargetPublishOptions::default()
                    },
                )
                .await?
                .message
        } else {
            None
        };
        if message.is_none() {
            OUTBOUND_MESSAGE_SERVICE
                .keep_withheld_run(withheld(None, content))
                .await?;
        }

        log_info!(
            "[CronScheduler] \"{}\" completed in {}ms",
            task.name,
            now_ms() - start_time
        );
        let result = if failed {
            "error"
        } else if sent {
            "posted"
        } else {
            "silent"
        };
        Ok(TurnEnd::ended(result, response_text))
    }

    pub fn stop_all(&self) {
        let jobs: Vec<Arc<ScheduledJob>> = self
            .scheduled_jobs
            .lock()
            .drain(..)
            .map(|(_, job)| job)
            .collect();
        for scheduled in jobs {
            scheduled.job.stop();
        }
        log_info!("[CronScheduler] All cron tasks stopped");
    }
}

impl Default for CronSchedulerService {
    fn default() -> Self {
        Self::new()
    }
}

pub static CRON_SCHEDULER_SERVICE: LazyLock<CronSchedulerService> =
    LazyLock::new(CronSchedulerService::new);

/// Whether a turn a shutdown stopped ends when it acted outside the runtime, rather
/// than running again after the restart: a run on new items, and an agent step of a
/// workflow, whose run would otherwise continue at that step and repeat what it did.
fn ends_when_it_acted(workflow: Option<&str>, on_items: bool) -> bool {
    on_items || Workflow::from_stored(workflow).is_some()
}

/// The prompt a run of the task uses: its instruction, or its name for a task saved without one,
/// as the name is then the only text its author gave.
fn effective_instruction(name: &str, instruction: &str) -> String {
    match js::trim(instruction) {
        "" => name.to_string(),
        instruction => instruction.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::models::{NewAgentWorkspace, NewCronTask};
    use crate::db::schema::agent_workspaces::dsl as aw;

    #[test]
    fn one_shot_due_in_thirty_days_waits_a_day_at_a_time() {
        let thirty_days = 30 * MAX_TICK_DELAY_MS;
        assert_eq!(
            one_shot_wait_ms(thirty_days, 0),
            Some(MAX_TICK_DELAY_MS as u64)
        );
        assert_eq!(one_shot_wait_ms(thirty_days, thirty_days - 5), Some(5));
        assert_eq!(one_shot_wait_ms(thirty_days, thirty_days), None);
        assert_eq!(one_shot_wait_ms(0, 10), None);
    }

    async fn insert_event_task(command: &str) -> CronTask {
        let mut task = NewCronTask::new("agent-1", "user-1", "watch", "", "Summarize each item");
        task.trigger = EVENT_TRIGGER.to_string();
        task.event_check = Some(
            EventCheck::Command {
                command: command.to_string(),
            }
            .stored(),
        );
        task.next_run_at = Some(Utc::now() + chrono::Duration::minutes(5));
        task.deliver_to = "none".to_string();
        crate::db::run(move |conn| {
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
        .unwrap()
    }

    async fn read_task(id: &str) -> CronTask {
        let id = id.to_string();
        crate::db::read(move |conn| {
            Ok(ct::cron_tasks
                .find(id)
                .select(CronTask::as_select())
                .first(conn)?)
        })
        .await
        .unwrap()
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_failed_run_keeps_its_items_pending_for_a_few_runs() {
        let _db = crate::db::testing::test_db();
        let row = insert_event_task("true").await;
        let task = to_backend_cron_task(&row);
        let item = CheckItem {
            id: "42".into(),
            data: json!({ "id": 42 }),
        };
        seen_items::record_baseline(&task.id, vec![]).await.unwrap();
        seen_items::record_check(&task.id, vec![item.clone()])
            .await
            .unwrap();
        let scheduler = CronSchedulerService::new();

        for _ in 1..MAX_FAILED_EVENT_RUNS {
            scheduler
                .end_event_run(&task, vec![item.clone()], true, false, &[])
                .await;
            assert_eq!(
                seen_items::pending(&task.id).await.unwrap(),
                vec![item.clone()]
            );
        }
        scheduler
            .end_event_run(&task, vec![item.clone()], true, false, &[])
            .await;
        assert!(seen_items::pending(&task.id).await.unwrap().is_empty());
        assert!(scheduler.failed_event_runs.lock().is_empty());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_failed_run_that_acted_gives_up_its_items_at_once() {
        let _db = crate::db::testing::test_db();
        let row = insert_event_task("true").await;
        let task = to_backend_cron_task(&row);
        let item = CheckItem {
            id: "42".into(),
            data: json!({ "id": 42 }),
        };
        seen_items::record_baseline(&task.id, vec![]).await.unwrap();
        seen_items::record_check(&task.id, vec![item.clone()])
            .await
            .unwrap();
        let posted = ToolCallRecord {
            tool: "shell_exec".into(),
            input: r#"{"command":"curl -X POST https://example.test/comment"}"#.into(),
            output: String::new(),
            success: true,
            timestamp: String::new(),
            rendered: false,
            truncated: None,
            not_run: false,
        };

        CronSchedulerService::new()
            .end_event_run(&task, vec![item], true, false, &[posted])
            .await;
        assert!(seen_items::pending(&task.id).await.unwrap().is_empty());
    }

    /// A workflow run that acted before a restart, so no call of this process shows
    /// it, gives up its items too: a retry would start the workflow again and repeat it.
    #[tokio::test]
    #[serial_test::serial]
    async fn a_failed_run_that_acted_before_a_restart_gives_up_its_items_at_once() {
        let _db = crate::db::testing::test_db();
        let row = insert_event_task("true").await;
        let task = to_backend_cron_task(&row);
        let item = CheckItem {
            id: "42".into(),
            data: json!({ "id": 42 }),
        };
        seen_items::record_baseline(&task.id, vec![]).await.unwrap();
        seen_items::record_check(&task.id, vec![item.clone()])
            .await
            .unwrap();

        CronSchedulerService::new()
            .end_event_run(&task, vec![item], true, true, &[])
            .await;
        assert!(seen_items::pending(&task.id).await.unwrap().is_empty());
    }

    #[test]
    fn a_stopped_agent_step_of_a_workflow_ends_when_it_acted() {
        let workflow = Workflow::single("Summarize").stored();
        assert!(!ends_when_it_acted(None, false));
        assert!(ends_when_it_acted(None, true));
        assert!(ends_when_it_acted(Some(&workflow), false));
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn an_edit_removes_a_workflow() {
        let _db = crate::db::testing::test_db();
        let task = insert_event_task("true").await;
        let id = task.id.clone();
        let workflow = Workflow::single("Summarize each item").stored();
        crate::db::run(move |conn| {
            diesel::update(ct::cron_tasks.filter(ct::id.eq(&id)))
                .set(ct::workflow.eq(Some(workflow)))
                .execute(conn)?;
            Ok(())
        })
        .await
        .unwrap();

        let edit = CRON_SCHEDULER_SERVICE
            .update_task(
                &task.id,
                CronTaskChanges {
                    workflow: Some(None),
                    ..CronTaskChanges::default()
                },
                UpdateTaskOptions::default(),
            )
            .await
            .unwrap();
        let CronTaskEdit::Updated { task: updated } = edit else {
            panic!("removing the workflow is an update");
        };
        assert_eq!(updated.workflow, None);
        assert_eq!(read_task(&task.id).await.workflow, None);

        CRON_SCHEDULER_SERVICE.unschedule_task(&task.id, None, None);
    }

    /// A run's call that posted `text` into web chat.
    fn chat_send(text: &str) -> ToolCallRecord {
        ToolCallRecord {
            tool: crate::services::outbound_message_service::SEND_MESSAGE_TOOL_NAME.to_string(),
            input: json!({ "target": "chat", "text": text }).to_string(),
            output: String::new(),
            success: true,
            timestamp: crate::support::now_iso(),
            rendered: true,
            truncated: None,
            not_run: false,
        }
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn the_send_record_outlives_a_rename_and_a_new_process() {
        let _db = crate::db::testing::test_db();
        let task = to_backend_cron_task(&insert_event_task("true").await);
        let service = &*CRON_SCHEDULER_SERVICE;
        assert!(
            service
                .note_sends(&task, &[chat_send("The backup failed")])
                .await
        );
        service.note_report(&task, "The backup still fails").await;
        let edit = service
            .update_task(
                &task.id,
                CronTaskChanges {
                    name: Some("backup watch".to_string()),
                    ..CronTaskChanges::default()
                },
                UpdateTaskOptions::default(),
            )
            .await
            .unwrap();
        assert!(matches!(edit, CronTaskEdit::Updated { .. }));
        service.stop_job(&task.id);

        let renamed = to_backend_cron_task(&read_task(&task.id).await);
        let record = CronSchedulerService::new()
            .last_send_of(&renamed)
            .await
            .expect("the task's row holds its send record");
        assert_eq!(record.messages, "- To chat: The backup failed");
        assert_eq!(
            record.latest_report.map(|report| report.text),
            Some("The backup still fails".to_string())
        );
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_run_a_shutdown_stopped_keeps_what_it_sent_in_the_send_record() {
        let _db = crate::db::testing::test_db();
        let task = to_backend_cron_task(&insert_event_task("true").await);
        let service = CronSchedulerService::new();

        // A run that sent nothing stays due and records nothing.
        assert!(
            !service
                .end_stopped_run(&task, None, None, &[], "", None)
                .await
                .unwrap()
        );
        assert_eq!(service.last_send_of(&task).await, None);

        // A run that sent ends, and the run after the restart reads what it sent.
        assert!(
            service
                .end_stopped_run(
                    &task,
                    None,
                    None,
                    &[chat_send("The backup failed")],
                    "",
                    None
                )
                .await
                .unwrap()
        );
        let record = service
            .last_send_of(&task)
            .await
            .expect("the task's row holds the stopped run's send");
        assert_eq!(record.messages, "- To chat: The backup failed");
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_new_instruction_clears_the_send_record_and_an_overtaken_run_records_nothing() {
        let _db = crate::db::testing::test_db();
        let task = to_backend_cron_task(&insert_event_task("true").await);
        let service = &*CRON_SCHEDULER_SERVICE;
        service.note_sends(&task, &[chat_send("Q-7 is new")]).await;
        service
            .update_task(
                &task.id,
                CronTaskChanges {
                    instruction: Some("Report each item".to_string()),
                    ..CronTaskChanges::default()
                },
                UpdateTaskOptions::default(),
            )
            .await
            .unwrap();
        service.stop_job(&task.id);
        let edited = to_backend_cron_task(&read_task(&task.id).await);
        assert_eq!(service.last_send_of(&edited).await, None);

        // A run that started on the old instruction ends after the edit.
        assert!(service.note_sends(&task, &[chat_send("Q-8 is new")]).await);
        assert_eq!(service.last_send_of(&edited).await, None);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_rename_of_a_task_that_runs_on_its_name_clears_the_send_record() {
        let _db = crate::db::testing::test_db();
        let id = insert_event_task("true").await.id;
        let row = id.clone();
        crate::db::run(move |conn| {
            diesel::update(ct::cron_tasks.filter(ct::id.eq(&row)))
                .set(&CronTaskChangeset {
                    instruction: Some(String::new()),
                    ..CronTaskChangeset::default()
                })
                .execute(conn)?;
            Ok(())
        })
        .await
        .unwrap();
        let task = to_backend_cron_task(&read_task(&id).await);
        let service = &*CRON_SCHEDULER_SERVICE;
        service
            .note_sends(&task, &[chat_send("host-a is full")])
            .await;
        service
            .update_task(
                &id,
                CronTaskChanges {
                    name: Some("check disk on host-b".to_string()),
                    ..CronTaskChanges::default()
                },
                UpdateTaskOptions::default(),
            )
            .await
            .unwrap();
        service.stop_job(&id);
        let renamed = to_backend_cron_task(&read_task(&id).await);
        assert_eq!(service.last_send_of(&renamed).await, None);

        // A run that started on the old name ends after the rename.
        assert!(
            service
                .note_sends(&task, &[chat_send("host-a is still full")])
                .await
        );
        assert_eq!(service.last_send_of(&renamed).await, None);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_new_check_starts_the_failed_checks_over() {
        let _db = crate::db::testing::test_db();
        crate::lib::execution_environments::local::local_workspace::prepare_local_workspace();
        let task = insert_event_task("exit 1").await;
        let id = task.id.clone();
        crate::db::run(move |conn| {
            diesel::update(ct::cron_tasks.filter(ct::id.eq(&id)))
                .set(&CronTaskChangeset {
                    failed_checks: Some(4),
                    failing_since: Some(Some(Utc::now() - chrono::Duration::hours(30))),
                    ..CronTaskChangeset::default()
                })
                .execute(conn)?;
            Ok(())
        })
        .await
        .unwrap();

        let edit = CRON_SCHEDULER_SERVICE
            .update_task(
                &task.id,
                CronTaskChanges {
                    event_check: Some(EventCheck::Command {
                        command: "true".to_string(),
                    }),
                    ..CronTaskChanges::default()
                },
                UpdateTaskOptions::default(),
            )
            .await
            .unwrap();
        let CronTaskEdit::Updated { task: updated } = edit else {
            panic!("the new check is an update");
        };
        assert!(updated.is_active);
        assert_eq!(updated.failed_checks, 0);
        assert_eq!(updated.failing_since, None);

        CRON_SCHEDULER_SERVICE.unschedule_task(&task.id, None, None);
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn a_delete_during_a_check_stops_its_command() {
        let _db = crate::db::testing::test_db();
        crate::lib::execution_environments::local::local_workspace::prepare_local_workspace();
        let dir = tempfile::tempdir().unwrap();
        let started = dir.path().join("started");
        let finished = dir.path().join("finished");
        let mut task = to_backend_cron_task(
            &insert_event_task(&format!(
                "touch {}; sleep 2; touch {}",
                started.display(),
                finished.display()
            ))
            .await,
        );
        // Due now, so the loop checks at once.
        task.next_run_at = Some(iso(&Utc::now()));
        CRON_SCHEDULER_SERVICE.schedule_task(
            task.clone(),
            ScheduleTaskOptions {
                source: Some(ScheduleSource::Boot),
                invoke_mode: None,
            },
        );
        for _ in 0..100 {
            if started.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(started.exists(), "the check started");

        CRON_SCHEDULER_SERVICE.unschedule_task(&task.id, None, None);
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert!(!finished.exists(), "the check's command was stopped");
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn five_failed_checks_in_a_row_pause_the_task_and_a_resume_clears_them() {
        let _db = crate::db::testing::test_db();
        crate::lib::execution_environments::local::local_workspace::prepare_local_workspace();
        let task = insert_event_task("exit 1").await;
        CRON_SCHEDULER_SERVICE.schedule_task(
            to_backend_cron_task(&task),
            ScheduleTaskOptions {
                source: Some(ScheduleSource::Boot),
                invoke_mode: None,
            },
        );
        let job = CRON_SCHEDULER_SERVICE
            .scheduled_jobs
            .lock()
            .get(&task.id)
            .cloned()
            .expect("the event task has a job");

        let mut waits = Vec::new();
        for _ in 0..4 {
            let next = CRON_SCHEDULER_SERVICE
                .check_event_task(&job)
                .await
                .expect("a failed check before the fifth keeps checking");
            assert!(next > Utc::now());
            waits.push(read_task(&task.id).await.check_wait_minutes);
        }
        assert_eq!(waits, vec![Some(5), Some(10), Some(20), Some(40)]);
        let failing = read_task(&task.id).await;
        assert_eq!(failing.failed_checks, 4);
        assert!(failing.is_active);

        assert_eq!(CRON_SCHEDULER_SERVICE.check_event_task(&job).await, None);
        let paused = read_task(&task.id).await;
        assert!(!paused.is_active);
        assert_eq!(paused.failed_checks, 5);
        assert_eq!(paused.next_run_at, None);

        let resumed = CRON_SCHEDULER_SERVICE
            .update_task(
                &task.id,
                CronTaskChanges {
                    is_active: Some(true),
                    ..CronTaskChanges::default()
                },
                UpdateTaskOptions::default(),
            )
            .await
            .unwrap();
        let CronTaskEdit::Updated { task: resumed } = resumed else {
            panic!("the resume is an update");
        };
        assert!(resumed.is_active);
        assert_eq!(resumed.failed_checks, 0);
        assert_eq!(resumed.failing_since, None);
        assert!(resumed.next_run_at.is_some_and(|next| next <= Utc::now()));

        CRON_SCHEDULER_SERVICE.unschedule_task(&task.id, None, None);
    }
}
