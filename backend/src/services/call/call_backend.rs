//! The work behind a call's voice, on a provider that delegates to the client: each request
//! the voice hands over becomes one agent run in `call` mode, and its answer goes back to the
//! voice to say.
//!
//! The voice names no task, so the request is read from the session's transcript. Each run
//! gets the transcript so far and a line for each earlier answer, both bounded, in its user
//! message. The call's rules are `session_instructions`, the same for every run of the call,
//! so the runs share the cached system prefix. Pictures a run takes stay inside that run.
//!
//! Runs are served one at a time, in the order they were handed over: they share one desktop
//! and one shell. Nothing a run does is stored in a conversation.

use std::collections::VecDeque;
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures::StreamExt;
use futures::stream::BoxStream;
use parking_lot::Mutex;
use serde_json::json;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::lib::log_redaction::err_json;
use crate::lib::realtime_providers::voice_session::ClientDelegate;
use crate::lib::spend_context::with_spend_context;
use crate::lib::tool_lifecycle::{ToolLifecycleEvent, ToolLifecycleEventType};
use crate::services::conversation_search_service::SearchScope;
use crate::types::{InvokeMode, InvokeRequest, InvokeStep, PromptSource};
use crate::{log_error, log_warn};

/// The transcript a run is given, newest last. Older lines are dropped first.
const TRANSCRIPT_MAX_CHARS: usize = 12_000;
/// How many earlier answers a run is reminded of.
const EARLIER_ANSWERS: usize = 10;
/// One earlier answer in that reminder, and the highlighted request, are cut at this length.
const EARLIER_ANSWER_MAX_CHARS: usize = 400;
/// The transcript can arrive just after the voice hands over a request.
const TRANSCRIPT_GRACE_MS: u64 = 500;
/// What the voice is handed to say is one context append, which takes 500 tokens. An answer
/// is cut at a sentence near this length, since two appends would read as two answers.
const ANSWER_MAX_CHARS: usize = 1_600;
/// How often the voice hears that a long run is still at work.
const PROGRESS_INTERVAL: Duration = Duration::from_secs(8);
/// A pause this long between fragments on one side starts a new line of the transcript.
const LINE_GAP_MS: f64 = 2_000.0;
/// What the voice says for a run that failed. The details stay in the log: a call is a room.
pub const FAILED_ANSWER: &str =
    "That didn't work: something went wrong on my side before I could finish.";
/// What the voice says for a run that wrote nothing.
const NOTHING_TO_REPORT: &str = "I have nothing to report on that.";

/// Runs one request. The runtime's `invoke_stream` outside tests.
pub type CallRunner =
    Arc<dyn Fn(InvokeRequest) -> BoxStream<'static, anyhow::Result<InvokeStep>> + Send + Sync>;

/// Where the backend's words go: the voice, as `VoiceSession::answer_delegation`.
pub type CallOutput = Arc<dyn Fn(Option<&str>, &str, bool) + Send + Sync>;

pub struct CallBackendOptions {
    pub user_id: String,
    pub agent_id: String,
    /// The call's rules, fixed for the call.
    pub session_instructions: String,
    /// The request every run of the call is spent on.
    pub request_id: String,
    pub run: CallRunner,
}

/// Counters the owner reports when the call ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CallBackendStats {
    pub delegations: i64,
    pub tool_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Input,
    Output,
}

/// One side's words between a pause, a change of side or a hand-over, as the fragments the
/// provider sent, each with where it starts on the session's timeline.
#[derive(Debug, Clone)]
struct Line {
    side: Side,
    fragments: Vec<(Option<f64>, String)>,
}

impl Line {
    fn text(&self) -> String {
        self.fragments
            .iter()
            .map(|(_, text)| text.as_str())
            .collect()
    }

    fn start_ms(&self) -> Option<f64> {
        self.fragments.first().and_then(|(start, _)| *start)
    }

    /// Where the line's latest fragment starts.
    fn last_ms(&self) -> Option<f64> {
        self.fragments.iter().rev().find_map(|(start, _)| *start)
    }

    fn len(&self) -> usize {
        self.fragments.iter().map(|(_, text)| text.len()).sum()
    }
}

/// One piece of work: a delegation from the voice, or a request of the runtime's own.
struct Job {
    delegation_id: Option<String>,
    /// Where on the session's timeline the voice handed it over.
    offset_ms: Option<f64>,
    /// The request in words, for work the runtime asks for itself.
    request: Option<String>,
    ready_at: Instant,
    conversation: String,
    asked: Option<String>,
}

impl Job {
    fn capture(&mut self, lines: &[Line], update_request: bool) {
        if update_request {
            self.asked = asked_line(lines, self.offset_ms)
                .map(|text| tail(text.trim(), EARLIER_ANSWER_MAX_CHARS));
        }
        self.conversation = lines
            .iter()
            .map(|line| {
                format!(
                    "{}{}: {}",
                    stamp(line.start_ms()),
                    if line.side == Side::Input {
                        "Them"
                    } else {
                        "You"
                    },
                    line.text().trim()
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
}

#[derive(Default)]
struct State {
    lines: Vec<Line>,
    /// Each handover starts a new line with the first fragment after it.
    handovers: Vec<Option<f64>>,
    answers: VecDeque<(Option<f64>, String)>,
    queue: VecDeque<Job>,
    running: bool,
    output: Option<CallOutput>,
    stats: CallBackendStats,
}

pub struct CallBackend {
    options: CallBackendOptions,
    state: Mutex<State>,
    abort: CancellationToken,
    this: Weak<CallBackend>,
}

impl CallBackend {
    pub fn new(options: CallBackendOptions) -> Arc<Self> {
        Arc::new_cyclic(|this| CallBackend {
            options,
            state: Mutex::new(State::default()),
            abort: CancellationToken::new(),
            this: this.clone(),
        })
    }

    /// Where answers go from now on.
    pub fn attach(&self, output: CallOutput) {
        self.state.lock().output = Some(output);
    }

    /// Work the runtime asks for itself, answered to the voice with no delegation: a help
    /// request the user finished.
    pub fn ask(&self, request: String) {
        self.enqueue(None, None, Some(request));
    }

    /// Stop the run in progress and drop the queue. The call is over.
    pub fn stop_all(&self) {
        let mut state = self.state.lock();
        state.queue.clear();
        state.output = None;
        self.abort.cancel();
    }

    pub fn statistics(&self) -> CallBackendStats {
        self.state.lock().stats
    }

    fn say(&self, delegation_id: Option<&str>, text: &str, say: bool) {
        let output = self.state.lock().output.clone();
        if let Some(output) = output {
            output(delegation_id, text, say);
        }
    }

    fn enqueue(
        &self,
        delegation_id: Option<&str>,
        offset_ms: Option<f64>,
        request: Option<String>,
    ) {
        let busy = {
            let mut state = self.state.lock();
            if self.abort.is_cancelled() {
                return;
            }
            let mut ready_at = Instant::now();
            if delegation_id.is_some() {
                state.stats.delegations += 1;
                state.handovers.push(offset_ms);
                ready_at += Duration::from_millis(TRANSCRIPT_GRACE_MS);
            }
            let mut job = Job {
                delegation_id: delegation_id.map(str::to_string),
                offset_ms,
                request,
                ready_at,
                conversation: String::new(),
                asked: None,
            };
            job.capture(&state.lines, delegation_id.is_some());
            state.queue.push_back(job);
            std::mem::replace(&mut state.running, true)
        };
        if busy {
            self.say(
                delegation_id,
                "Your backend is still on the previous request; this one is next.",
                false,
            );
            return;
        }
        let Some(this) = self.this.upgrade() else {
            return;
        };
        tokio::spawn(async move { this.drain().await });
    }

    /// Keep a job in the queue while it can still receive late transcript fragments.
    async fn next_job(&self) -> Option<Job> {
        loop {
            let ready_at = {
                let mut state = self.state.lock();
                let Some(job) = state.queue.front() else {
                    state.running = false;
                    return None;
                };
                if job.ready_at <= Instant::now() {
                    return state.queue.pop_front();
                }
                job.ready_at
            };
            tokio::select! {
                _ = tokio::time::sleep_until(ready_at) => {}
                _ = self.abort.cancelled() => return None,
            }
        }
    }

    async fn drain(self: Arc<Self>) {
        while let Some(job) = self.next_job().await {
            if let Err(err) = self.run_job(&job).await {
                log_error!(
                    json!({ "err": err_json(&err) }),
                    "[Call] A backend run failed"
                );
                if !self.abort.is_cancelled() {
                    self.say(job.delegation_id.as_deref(), FAILED_ANSWER, true);
                }
            }
        }
    }

    async fn run_job(&self, job: &Job) -> anyhow::Result<()> {
        if self.abort.is_cancelled() {
            return Ok(());
        }
        let prompt = self.prompt(job);
        let progress = self.progress_listener(job.delegation_id.clone());
        let request = InvokeRequest {
            user_id: self.options.user_id.clone(),
            agent_id: self.options.agent_id.clone(),
            mode: InvokeMode::Call,
            prompt,
            session_instructions: Some(self.options.session_instructions.clone()),
            request_id: Some(self.options.request_id.clone()),
            // Anyone in the call can speak, so a run reaches no conversation of the owner's.
            search_scope_limit: SearchScope::Current,
            // The words come from the call the user joined, as they do in a meeting.
            prompt_source: Some(PromptSource::Person),
            abort_signal: Some(self.abort.child_token()),
            on_tool_event: Some(progress),
            ..Default::default()
        };
        let spend = crate::invoke::spend_context_for(&request);
        let run = self.options.run.clone();
        let (answer, failed) = with_spend_context(spend, async {
            let mut stream = run(request);
            let mut answer = String::new();
            let mut failed = false;
            while let Some(step) = stream.next().await {
                let step = step?;
                if let Some(usage) = &step.usage {
                    let mut state = self.state.lock();
                    state.stats.input_tokens += usage.input_tokens;
                    state.stats.output_tokens += usage.output_tokens;
                }
                // The run's own error text names providers and limits, which is not for a room.
                if step.error.is_some() {
                    failed = true;
                    continue;
                }
                let text = step.text.trim();
                if text.is_empty() {
                    continue;
                }
                // A step's words before the last are the backend thinking aloud between tools.
                if !answer.is_empty() {
                    self.say(job.delegation_id.as_deref(), &cut(&answer), false);
                }
                answer = text.to_string();
            }
            anyhow::Ok((answer, failed))
        })
        .await?;

        if self.abort.is_cancelled() {
            return Ok(());
        }
        let spoken = if failed {
            FAILED_ANSWER.to_string()
        } else if answer.is_empty() {
            NOTHING_TO_REPORT.to_string()
        } else {
            cut(&answer)
        };
        {
            let mut state = self.state.lock();
            state.answers.push_back((job.offset_ms, spoken.clone()));
            if state.answers.len() > EARLIER_ANSWERS {
                state.answers.pop_front();
            }
        }
        self.say(job.delegation_id.as_deref(), &spoken, true);
        Ok(())
    }

    /// Counts the run's tool calls, and tells the voice about a long run at most every
    /// `PROGRESS_INTERVAL`.
    fn progress_listener(
        &self,
        delegation_id: Option<String>,
    ) -> crate::lib::tool_lifecycle::ToolLifecycleListener {
        let this = self.this.clone();
        let progress = Arc::new(Mutex::new((0_i64, Instant::now())));
        Arc::new(move |event: ToolLifecycleEvent| {
            if event.kind != ToolLifecycleEventType::Started {
                return;
            }
            let Some(this) = this.upgrade() else {
                return;
            };
            this.state.lock().stats.tool_calls += 1;
            let calls = {
                let mut progress = progress.lock();
                progress.0 += 1;
                if progress.1.elapsed() < PROGRESS_INTERVAL {
                    return;
                }
                progress.1 = Instant::now();
                progress.0
            };
            this.say(
                delegation_id.as_deref(),
                &format!(
                    "Your backend is still working on the request: {calls} tool calls so far."
                ),
                false,
            );
        })
    }

    /// The run's user message: the earlier answers, the conversation, then the request. The
    /// request goes last, with the words it was asked in, since the risk gate and the memory
    /// recall read the end of the message most closely.
    fn prompt(&self, job: &Job) -> String {
        let state = self.state.lock();
        let earlier = state
            .answers
            .iter()
            .map(|(at, text)| format!("- {}{}", stamp(*at), head(text, EARLIER_ANSWER_MAX_CHARS)))
            .collect::<Vec<_>>()
            .join("\n");
        let request = match &job.request {
            Some(request) => {
                format!("The request, from the runtime rather than from anyone speaking: {request}")
            }
            None => {
                let at = job
                    .offset_ms
                    .map(|offset| format!(" at {}", clock(offset)))
                    .unwrap_or_default();
                let mut request = format!(
                    "Your voice handed over a request{at}: the last thing asked of you in the conversation above. Lines after that were said while this ran. Do what was asked, then write what your voice should say."
                );
                if let Some(asked) = &job.asked {
                    request.push_str(&format!("\n\nThe last thing they said: \"{asked}\""));
                }
                request
            }
        };
        let mut parts = Vec::new();
        if !earlier.is_empty() {
            parts.push(format!(
                "What you answered earlier in this call, oldest first:\n{earlier}"
            ));
        }
        let conversation = if job.conversation.is_empty() {
            "(nothing said yet)"
        } else {
            &job.conversation
        };
        parts.push(format!(
            "The conversation so far, oldest first. \"Them\" is what the call said, \"You\" is what your voice said.\n{conversation}"
        ));
        parts.push(request);
        parts.join("\n\n")
    }

    /// Drop the oldest lines past `TRANSCRIPT_MAX_CHARS`, then the oldest fragments of a
    /// single line that is longer on its own, and the head of a single fragment that is.
    fn trim_transcript(lines: &mut Vec<Line>) {
        let mut total: usize = lines.iter().map(Line::len).sum();
        while total > TRANSCRIPT_MAX_CHARS && lines.len() > 1 {
            total -= lines.remove(0).len();
        }
        let Some(line) = lines.first_mut() else {
            return;
        };
        while total > TRANSCRIPT_MAX_CHARS && line.fragments.len() > 1 {
            total -= line.fragments.remove(0).1.len();
        }
        if let Some((_, text)) = line.fragments.first_mut()
            && text.len() > TRANSCRIPT_MAX_CHARS
        {
            *text = tail(text, TRANSCRIPT_MAX_CHARS);
        }
    }
}

impl ClientDelegate for CallBackend {
    fn hear(&self, agent: bool, text: &str, start_ms: Option<f64>) {
        if text.is_empty() {
            return;
        }
        let side = if agent { Side::Output } else { Side::Input };
        let mut state = self.state.lock();
        let State {
            lines,
            handovers,
            queue,
            ..
        } = &mut *state;
        let last_ms = lines.last().and_then(Line::last_ms);
        let mut split = start_ms
            .zip(last_ms)
            .is_some_and(|(start, last)| start - last > LINE_GAP_MS);
        handovers.retain(|offset| match (*offset, start_ms, last_ms) {
            (Some(at), Some(start), _) if start <= at => true,
            (Some(at), _, Some(last)) if last > at => false,
            _ => {
                split = true;
                false
            }
        });
        match lines.last_mut() {
            Some(last) if last.side == side && !split => {
                last.fragments.push((start_ms, text.to_string()));
            }
            _ => lines.push(Line {
                side,
                fragments: vec![(start_ms, text.to_string())],
            }),
        }
        Self::trim_transcript(lines);

        // Each request has its own grace period, even while an earlier run uses the desktop.
        let now = Instant::now();
        for job in queue
            .iter_mut()
            .rev()
            .filter(|job| job.delegation_id.is_some())
        {
            if job.ready_at <= now {
                break;
            }
            // Without times, the handover itself separates one request from the next.
            match job.offset_ms.zip(start_ms) {
                Some((end, start)) => job.capture(lines, !agent && start <= end),
                None if job.asked.is_none() && !agent => job.capture(lines, true),
                None => {}
            }
        }
    }

    fn delegated(&self, delegation_id: &str, offset_ms: Option<f64>) {
        self.enqueue(Some(delegation_id), offset_ms, None);
    }
}

/// The latest question at handover. Fragments without times use their order of arrival.
fn asked_line(lines: &[Line], offset_ms: Option<f64>) -> Option<String> {
    lines
        .iter()
        .rev()
        .filter(|line| line.side == Side::Input)
        .find_map(|line| {
            let before: String = line
                .fragments
                .iter()
                .filter(|(start, _)| start.zip(offset_ms).is_none_or(|(start, end)| start <= end))
                .map(|(_, text)| text.as_str())
                .collect();
            (!before.is_empty()).then_some(before)
        })
}

/// `[1:05] ` for a known time on the session's timeline, nothing otherwise.
fn stamp(ms: Option<f64>) -> String {
    ms.map(|ms| format!("[{}] ", clock(ms))).unwrap_or_default()
}

fn clock(ms: f64) -> String {
    let seconds = (ms / 1000.0).floor().max(0.0) as i64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// The first `max` characters of `text`.
fn head(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// The last `max` characters of `text`.
fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(max)).collect()
}

/// An answer that fits one context append, cut at a sentence where it has to be cut.
fn cut(text: &str) -> String {
    if text.chars().count() <= ANSWER_MAX_CHARS {
        return text.to_string();
    }
    log_warn!(
        json!({ "chars": text.chars().count() }),
        "[Call] A backend answer was cut to fit the voice"
    );
    let head = head(text, ANSWER_MAX_CHARS);
    let end = [". ", "? ", "! "]
        .iter()
        .filter_map(|mark| head.rfind(mark))
        .max();
    match end {
        Some(end) if end > head.len() / 2 => head[..=end].to_string(),
        _ => head,
    }
}

#[cfg(test)]
#[path = "call_backend_tests.rs"]
mod tests;
