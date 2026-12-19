//! An extension's realtime provider behind the runtime's `RealtimeProvider` seam: the
//! agent's voice in voice chat and meetings, and dictation.
//!
//! The extension owns its wire protocol and how its model takes turns. Prism keeps the
//! rest: it plays the speech, runs the function calls, records the spend and tells the
//! owner when the session is lost. One task per session owns the extension's instance,
//! hands it the queued input and polls it for events.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use bytes::Bytes;
use parking_lot::Mutex;
use serde_json::json;
use tokio::sync::mpsc;

use super::engine::{self, Instance};
use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, report_failure};
use super::host::realtime;
use crate::config::NameVoices;
use crate::lib::inference_gate::INFERENCE_GATE;
use crate::lib::llm_providers::llm_provider::ImageLimit;
use crate::lib::realtime_providers::dictation::{
    Dictation, DictationCancelReason, DictationOptions, MAX_DICTATION_AUDIO_MS,
    track_dictation_finished, track_dictation_started,
};
use crate::lib::realtime_providers::realtime_provider::RealtimeProvider;
use crate::lib::realtime_providers::voice_session::{
    EffectiveMode, RealtimeFunctionTool, RecordingSegment, VoiceSession, VoiceSessionOptions,
    VoiceSessionStats,
};
use crate::lib::realtime_providers::voice_tools::VoiceTools;
use crate::log_warn;
use crate::services::computer::agent_computer::ModelChannel;
use crate::services::meeting::audio_playback::AudioPlayback;
use crate::services::meeting::meeting_provider_interface::SpeakerReading;
use crate::services::meeting::realtime_usage::{
    RealtimePurpose, RealtimeSpend, record_realtime_usage,
};
use crate::services::meeting::resampler::REALTIME_SAMPLE_RATE;

/// How long one poll of the extension waits for an event when no input is queued.
const POLL_MS: u32 = 20;

/// How long a dictation waits for its transcript after the user lets go.
const DICTATION_RESULT_TIMEOUT_MS: u64 = 30_000;

/// pcm16 mono at `REALTIME_SAMPLE_RATE`.
const DICTATION_BYTES_PER_MS: u64 = REALTIME_SAMPLE_RATE as u64 * 2 / 1000;

/// The trait answers model and voice names as `&str` for the life of the process, and
/// an extension's names are known only once it loads; each distinct name is kept once.
fn intern(text: String) -> &'static str {
    static INTERNED: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);
    let mut interned = INTERNED.lock();
    if let Some(existing) = interned.get(text.as_str()) {
        return existing;
    }
    let leaked: &'static str = Box::leak(text.into_boxed_str());
    interned.insert(leaked);
    leaked
}

pub struct ExtensionRealtimeProvider {
    name: String,
}

impl ExtensionRealtimeProvider {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
        }
    }

    fn provider(&self) -> Option<(Arc<LoadedExtension>, realtime::Provider)> {
        EXTENSION_SERVICE.realtime_provider(&self.name)
    }
}

impl RealtimeProvider for ExtensionRealtimeProvider {
    fn is_configured(&self) -> bool {
        self.provider().is_some()
    }

    fn model_id(&self) -> &str {
        intern(
            self.provider()
                .map(|(_, p)| p.default_model)
                .unwrap_or_default(),
        )
    }

    /// The voice follows the agent's name, between the two the provider declares.
    fn voice(&self) -> &str {
        "auto"
    }

    fn name_voices(&self) -> NameVoices {
        let (voice, man) = self
            .provider()
            .map(|(_, p)| (p.voice, p.man_voice))
            .unwrap_or_default();
        NameVoices {
            default: intern(voice),
            man: intern(man),
        }
    }

    /// An extension's session shows the model no image.
    fn image_limit(&self) -> ImageLimit {
        ImageLimit::NoImages
    }

    fn transcribes(&self) -> bool {
        false
    }

    fn open_voice(&self, options: VoiceSessionOptions) -> anyhow::Result<Arc<dyn VoiceSession>> {
        Ok(Arc::new(ExtensionVoiceSession::new(&self.name, options)))
    }

    fn open_dictation(&self, options: DictationOptions) -> Arc<dyn Dictation> {
        Arc::new(ExtensionDictation::new(&self.name, options))
    }
}

/// Input for a session's task.
enum Control<I> {
    Input(I),
    Stop,
}

struct CallState {
    participant_count: Option<i64>,
    audible: bool,
    current_speaker: Option<SpeakerReading>,
    names: Vec<String>,
}

struct VoiceShared {
    provider: String,
    options: VoiceSessionOptions,
    controls: mpsc::UnboundedSender<Control<realtime::VoiceInput>>,
    receiver: Mutex<Option<mpsc::UnboundedReceiver<Control<realtime::VoiceInput>>>>,
    playback: AudioPlayback,
    state: Mutex<CallState>,
    stats: Mutex<VoiceSessionStats>,
    stopped: AtomicBool,
    /// The response whose speech is playing, for the playback queue's item ids.
    response: AtomicU64,
    /// Whether the answer in progress called a function.
    called_tool: AtomicBool,
    tools: Arc<VoiceTools>,
}

pub struct ExtensionVoiceSession {
    shared: Arc<VoiceShared>,
}

impl ExtensionVoiceSession {
    fn new(provider: &str, options: VoiceSessionOptions) -> Self {
        let (controls, receiver) = mpsc::unbounded_channel();
        let playback = AudioPlayback::new(options.sink.clone(), options.sample_rate);
        let tools = VoiceTools::new(options.tools.clone(), options.spend.clone());
        Self {
            shared: Arc::new(VoiceShared {
                provider: provider.to_string(),
                options,
                controls,
                receiver: Mutex::new(Some(receiver)),
                playback,
                state: Mutex::new(CallState {
                    participant_count: None,
                    audible: true,
                    current_speaker: None,
                    names: Vec::new(),
                }),
                stats: Mutex::new(VoiceSessionStats::default()),
                stopped: AtomicBool::new(false),
                response: AtomicU64::new(0),
                called_tool: AtomicBool::new(false),
                tools,
            }),
        }
    }

    fn send(&self, input: realtime::VoiceInput) {
        let _ = self.shared.controls.send(Control::Input(input));
    }
}

fn functions(declarations: &[RealtimeFunctionTool]) -> Vec<realtime::Function> {
    declarations
        .iter()
        .map(|tool| realtime::Function {
            name: tool.name.clone(),
            description: tool.description.clone(),
            parameters: tool.parameters.to_string(),
        })
        .collect()
}

/// The spend `record_realtime_usage` reads, in the Realtime API's usage shape.
fn usage_json(usage: &realtime::Usage) -> serde_json::Value {
    let input = usage.input_text_tokens + usage.input_audio_tokens;
    let output = usage.output_text_tokens + usage.output_audio_tokens;
    json!({
        "total_tokens": input + output,
        "input_tokens": input,
        "output_tokens": output,
        "input_token_details": {
            "text_tokens": usage.input_text_tokens,
            "audio_tokens": usage.input_audio_tokens,
            "cached_tokens": usage.cached_text_tokens + usage.cached_audio_tokens,
            "cached_tokens_details": {
                "text_tokens": usage.cached_text_tokens,
                "audio_tokens": usage.cached_audio_tokens,
            },
        },
        "output_token_details": {
            "text_tokens": usage.output_text_tokens,
            "audio_tokens": usage.output_audio_tokens,
        },
    })
}

#[async_trait]
impl VoiceSession for ExtensionVoiceSession {
    async fn start(&self) -> anyhow::Result<()> {
        let shared = self.shared.clone();
        let Some((extension, provider)) = EXTENSION_SERVICE.realtime_provider(&shared.provider)
        else {
            anyhow::bail!(
                "REALTIME_PROVIDER names `extension:{}`, and no enabled extension provides it",
                shared.provider
            );
        };
        let options = &shared.options;
        let instructions = match &options.tools.catalog {
            Some(catalog) => format!("{}\n\n{catalog}", options.instructions),
            None => options.instructions.clone(),
        };
        let config = realtime::VoiceConfig {
            provider: provider.name.clone(),
            model: provider.default_model.clone(),
            voice: options.voice.clone().unwrap_or(provider.voice.clone()),
            agent_name: options.agent_name.clone(),
            instructions,
            opening_context: options.opening_context.clone(),
            functions: functions(&shared.tools.declared()),
            sample_rate: options.sample_rate,
        };
        let mut instance = extension.instantiate().await?;
        let opened = engine::within(
            engine::CALL_DEADLINE,
            instance
                .bindings
                .prism_extension_realtime()
                .call_open_voice(&mut instance.store, &config),
        )
        .await;
        let session = match opened {
            Ok(Ok(session)) => session,
            Ok(Err(err)) => {
                anyhow::bail!("the extension's realtime provider failed: {}", err.message)
            }
            Err(err) => {
                report_failure(&extension.details, engine::failure_kind(&err));
                return Err(instance.describe(err));
            }
        };
        let receiver = shared
            .receiver
            .lock()
            .take()
            .ok_or_else(|| anyhow::anyhow!("the session was already started"))?;
        tokio::spawn(run_voice(
            shared,
            extension,
            instance,
            session,
            receiver,
            config.model,
        ));
        Ok(())
    }

    fn push_audio(&self, pcm: &[u8]) {
        self.send(realtime::VoiceInput::Audio(pcm.to_vec()));
    }

    fn show_recording(&self, _segments: &[RecordingSegment], _note: &str) -> bool {
        false
    }

    fn stop_speaking(&self) {
        self.shared.playback.flush();
        self.send(realtime::VoiceInput::Interrupt);
    }

    fn speak_now(&self) {
        self.send(realtime::VoiceInput::Respond);
    }

    fn set_participant_count(&self, count: Option<i64>) {
        self.shared.state.lock().participant_count = count;
    }

    fn set_audible(&self, audible: bool) {
        self.shared.state.lock().audible = audible;
    }

    fn set_current_speaker(&self, reading: Option<SpeakerReading>) {
        self.shared.state.lock().current_speaker = reading;
    }

    fn current_speaker(&self) -> Option<SpeakerReading> {
        self.shared.state.lock().current_speaker.clone()
    }

    fn answering_speaker(&self) -> Option<SpeakerReading> {
        None
    }

    fn roster(&self) -> Vec<String> {
        let state = self.shared.state.lock();
        let agent = &self.shared.options.agent_name;
        state
            .names
            .iter()
            .filter(|name| *name != agent)
            .cloned()
            .collect()
    }

    fn set_participant_names(&self, names: &[String]) {
        self.shared.state.lock().names = names.to_vec();
    }

    fn response_mode(&self) -> Option<EffectiveMode> {
        None
    }

    fn is_open(&self) -> bool {
        !self.shared.stopped.load(Ordering::SeqCst)
    }

    fn told(&self, _mark: u64) {}

    fn statistics(&self) -> VoiceSessionStats {
        *self.shared.stats.lock()
    }

    /// Signals the tools still running, also after the session failed on its own.
    fn stop(&self) {
        self.shared.tools.cancel();
        if self.shared.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.shared.controls.send(Control::Stop);
        self.shared.playback.dispose();
    }
}

impl ModelChannel for ExtensionVoiceSession {
    fn show_image(&self, _image_url: &str, _note: &str) -> bool {
        false
    }

    fn notify(&self, text: &str) {
        self.send(realtime::VoiceInput::Note(text.to_string()));
    }
}

/// A call's answer, or why the session ends: the extension's own error, or a trap,
/// which is reported as the extension's failure.
fn outcome<T>(
    result: wasmtime::Result<Result<T, super::host::ExtensionError>>,
    instance: &Instance,
    extension: &LoadedExtension,
) -> Result<T, String> {
    match result {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(err.message),
        Err(err) => {
            report_failure(&extension.details, engine::failure_kind(&err));
            Err(instance.describe(err).to_string())
        }
    }
}

/// The session's task: hands the extension the queued input, polls it for events and
/// acts on them, until the owner stops the session or the extension ends it.
async fn run_voice(
    shared: Arc<VoiceShared>,
    extension: Arc<LoadedExtension>,
    mut instance: Instance,
    session: wasmtime::component::ResourceAny,
    mut receiver: mpsc::UnboundedReceiver<Control<realtime::VoiceInput>>,
    model: String,
) {
    // Input held back during a secure sign-in, sent when it ends.
    let mut waiting: Vec<realtime::VoiceInput> = Vec::new();
    let failure = 'session: loop {
        let held = INFERENCE_GATE.held();
        let mut inputs = Vec::new();
        if !held {
            inputs.append(&mut waiting);
        }
        while let Ok(control) = receiver.try_recv() {
            match control {
                Control::Stop => break 'session None,
                // A secure sign-in stops the agent: the session hears nothing and
                // starts nothing until it ends.
                Control::Input(realtime::VoiceInput::Audio(_)) if held => {}
                Control::Input(input) if held => waiting.push(input),
                Control::Input(input) => inputs.push(input),
            }
        }
        for input in inputs {
            let _ = instance.refuel();
            let sent = engine::within(
                engine::STEP_DEADLINE,
                instance
                    .bindings
                    .prism_extension_realtime()
                    .voice_session()
                    .call_send(&mut instance.store, session, &input),
            )
            .await;
            if let Err(reason) = outcome(sent, &instance, &extension) {
                break 'session Some(reason);
            }
        }
        if shared.stopped.load(Ordering::SeqCst) {
            break None;
        }
        let _ = instance.refuel();
        let next = engine::within(
            engine::STEP_DEADLINE,
            instance
                .bindings
                .prism_extension_realtime()
                .voice_session()
                .call_next(&mut instance.store, session, POLL_MS),
        )
        .await;
        let event = match outcome(next, &instance, &extension) {
            Ok(Some(event)) => event,
            Ok(None) => continue,
            Err(reason) => break Some(reason),
        };
        match event {
            realtime::VoiceEvent::Audio(pcm) => {
                if shared.state.lock().audible {
                    let item = format!("response-{}", shared.response.load(Ordering::SeqCst));
                    shared.playback.enqueue(Bytes::from(pcm), &item);
                }
            }
            realtime::VoiceEvent::FunctionCall(call) => {
                shared.stats.lock().tool_calls += 1;
                shared.called_tool.store(true, Ordering::SeqCst);
                let controls = shared.controls.clone();
                let call_id = call.call_id;
                shared
                    .tools
                    .start(call.name, call.arguments, None, move |outcome| {
                        // Declared before the result, so the answer it asks for can call
                        // what a `load_tools` call loaded.
                        if let Some(declarations) = outcome.changed_tools {
                            let _ = controls.send(Control::Input(realtime::VoiceInput::Functions(
                                functions(&declarations),
                            )));
                        }
                        let result = realtime::FunctionResult {
                            call_id,
                            output: outcome.output,
                        };
                        let _ = controls
                            .send(Control::Input(realtime::VoiceInput::FunctionResult(result)));
                    });
            }
            realtime::VoiceEvent::SpeechStarted => {
                if shared.playback.is_speaking() {
                    shared.stats.lock().interruptions += 1;
                }
                shared.playback.flush();
            }
            realtime::VoiceEvent::ResponseDone(usage) => {
                shared.response.fetch_add(1, Ordering::SeqCst);
                shared.stats.lock().responses += 1;
                record_realtime_usage(&shared.options.spend, &model, Some(&usage_json(&usage)));
                // An answer that called a function hands its result to the next answer, so
                // the agent is still at work. Otherwise the answer's function calls can
                // still be running, and one may be using the computer this hands back.
                let called_tool = shared.called_tool.swap(false, Ordering::SeqCst);
                if !called_tool && let Some(finished) = shared.options.on_response_finished.clone()
                {
                    shared.tools.after_running(finished());
                }
            }
        }
    };
    let _ = session.resource_drop_async(&mut instance.store).await;
    if let Some(reason) = failure
        && !shared.stopped.swap(true, Ordering::SeqCst)
    {
        log_warn!(
            "[Extensions] the realtime session of {} ended: {reason}",
            extension.details.id
        );
        shared.playback.dispose();
        if let Some(lost) = &shared.options.on_session_lost {
            lost(reason);
        }
    }
}

struct DictationShared {
    provider: String,
    options: DictationOptions,
    controls: mpsc::UnboundedSender<Control<realtime::DictationInput>>,
    receiver: Mutex<Option<mpsc::UnboundedReceiver<Control<realtime::DictationInput>>>>,
    ended: AtomicBool,
    started_at: std::time::Instant,
    /// The audio passed to the extension.
    audio_bytes: AtomicU64,
    spend: RealtimeSpend,
}

impl DictationShared {
    /// Ends the dictation once with the outcome `status`, telling the client why when
    /// it failed.
    fn end(&self, status: &str, error: Option<&str>) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Some(message) = error {
            self.options.signal.error(message);
        }
        track_dictation_finished(
            &self.options.user_id,
            status,
            (self.audio_bytes.load(Ordering::SeqCst) / DICTATION_BYTES_PER_MS) as i64,
            self.started_at.elapsed().as_millis() as i64,
        );
        if let Some(on_end) = &self.options.on_end {
            on_end();
        }
    }

    fn fail(&self, message: &str) {
        self.end("failed", Some(message));
    }
}

pub struct ExtensionDictation {
    shared: Arc<DictationShared>,
}

impl ExtensionDictation {
    fn new(provider: &str, options: DictationOptions) -> Self {
        let (controls, receiver) = mpsc::unbounded_channel();
        Self {
            shared: Arc::new(DictationShared {
                provider: provider.to_string(),
                options,
                controls,
                receiver: Mutex::new(Some(receiver)),
                ended: AtomicBool::new(false),
                started_at: std::time::Instant::now(),
                audio_bytes: AtomicU64::new(0),
                spend: RealtimeSpend::new(RealtimePurpose::Dictation, None),
            }),
        }
    }
}

#[async_trait]
impl Dictation for ExtensionDictation {
    async fn start(&self) -> bool {
        let shared = self.shared.clone();
        track_dictation_started(&shared.options.user_id);
        let Some((extension, provider)) = EXTENSION_SERVICE.realtime_provider(&shared.provider)
        else {
            shared.fail("The dictation provider is not available.");
            return false;
        };
        let config = realtime::DictationConfig {
            provider: provider.name.clone(),
            model: provider.default_model.clone(),
            sample_rate: REALTIME_SAMPLE_RATE,
        };
        let mut instance = match extension.instantiate().await {
            Ok(instance) => instance,
            Err(err) => {
                shared.fail(&format!("{err:#}"));
                return false;
            }
        };
        let opened = engine::within(
            engine::CALL_DEADLINE,
            instance
                .bindings
                .prism_extension_realtime()
                .call_open_dictation(&mut instance.store, &config),
        )
        .await;
        let session = match opened {
            Ok(Ok(session)) => session,
            Ok(Err(err)) => {
                shared.fail(&err.message);
                return false;
            }
            Err(err) => {
                report_failure(&extension.details, engine::failure_kind(&err));
                shared.fail(&instance.describe(err).to_string());
                return false;
            }
        };
        let Some(receiver) = shared.receiver.lock().take() else {
            return false;
        };
        if shared.ended.load(Ordering::SeqCst) {
            return false;
        }
        shared.options.signal.ready();
        let model = config.model;
        tokio::spawn(run_dictation(
            shared, extension, instance, session, receiver, model,
        ));
        true
    }

    fn push_audio(&self, pcm: &[u8]) {
        let _ = self
            .shared
            .controls
            .send(Control::Input(realtime::DictationInput::Audio(
                pcm.to_vec(),
            )));
    }

    fn commit(&self) {
        let _ = self
            .shared
            .controls
            .send(Control::Input(realtime::DictationInput::Commit));
    }

    fn cancel(&self, reason: DictationCancelReason) {
        let _ = self.shared.controls.send(Control::Stop);
        let status = match reason {
            DictationCancelReason::Cancelled => "cancelled",
            DictationCancelReason::Disconnected => "disconnected",
        };
        self.shared.end(status, None);
    }
}

async fn run_dictation(
    shared: Arc<DictationShared>,
    extension: Arc<LoadedExtension>,
    mut instance: Instance,
    session: wasmtime::component::ResourceAny,
    mut receiver: mpsc::UnboundedReceiver<Control<realtime::DictationInput>>,
    model: String,
) {
    let result_timeout = std::time::Duration::from_millis(
        shared
            .options
            .result_timeout_ms
            .unwrap_or(DICTATION_RESULT_TIMEOUT_MS),
    );
    let max_audio_ms = shared
        .options
        .max_audio_ms
        .unwrap_or(MAX_DICTATION_AUDIO_MS);
    let max_audio = std::time::Duration::from_millis(max_audio_ms);
    let mut deadline: Option<tokio::time::Instant> = None;
    let ended: Result<&'static str, String> = 'dictation: loop {
        let mut inputs = Vec::new();
        while let Ok(control) = receiver.try_recv() {
            match control {
                Control::Stop => break 'dictation Ok("cancelled"),
                // Audio after the commit is not transcribed.
                Control::Input(realtime::DictationInput::Audio(_)) if deadline.is_some() => {}
                Control::Input(input) => inputs.push(input),
            }
        }
        // The cap stands in for the user letting go: by the audio received, and by
        // the clock, for a client that stops sending without letting go.
        let audio_bytes = shared.audio_bytes.load(Ordering::SeqCst)
            + inputs
                .iter()
                .map(|input| match input {
                    realtime::DictationInput::Audio(pcm) => pcm.len() as u64,
                    realtime::DictationInput::Commit => 0,
                })
                .sum::<u64>();
        if deadline.is_none()
            && (audio_bytes >= max_audio_ms * DICTATION_BYTES_PER_MS
                || shared.started_at.elapsed() >= max_audio)
            && !inputs
                .iter()
                .any(|input| matches!(input, realtime::DictationInput::Commit))
        {
            inputs.push(realtime::DictationInput::Commit);
        }
        for input in inputs {
            match &input {
                realtime::DictationInput::Audio(pcm) if deadline.is_none() => {
                    shared
                        .audio_bytes
                        .fetch_add(pcm.len() as u64, Ordering::SeqCst);
                }
                realtime::DictationInput::Audio(_) => continue,
                realtime::DictationInput::Commit if deadline.is_some() => continue,
                realtime::DictationInput::Commit => {
                    deadline = Some(tokio::time::Instant::now() + result_timeout);
                }
            }
            let _ = instance.refuel();
            let sent = engine::within(
                engine::STEP_DEADLINE,
                instance
                    .bindings
                    .prism_extension_realtime()
                    .dictation_session()
                    .call_send(&mut instance.store, session, &input),
            )
            .await;
            if let Err(reason) = outcome(sent, &instance, &extension) {
                break 'dictation Err(reason);
            }
        }
        if shared.ended.load(Ordering::SeqCst) {
            break Ok("cancelled");
        }
        if deadline.is_some_and(|at| tokio::time::Instant::now() > at) {
            break Err("The transcript did not arrive in time.".to_string());
        }
        let _ = instance.refuel();
        let next = engine::within(
            engine::STEP_DEADLINE,
            instance
                .bindings
                .prism_extension_realtime()
                .dictation_session()
                .call_next(&mut instance.store, session, POLL_MS),
        )
        .await;
        match outcome(next, &instance, &extension) {
            Ok(None) => {}
            Ok(Some(realtime::DictationEvent::Delta(text))) => shared.options.signal.delta(&text),
            Ok(Some(realtime::DictationEvent::Result(result))) => {
                if let Some(usage) = &result.usage {
                    record_realtime_usage(&shared.spend, &model, Some(&usage_json(usage)));
                }
                shared.options.signal.result(&result.text);
                break Ok(if result.text.trim().is_empty() {
                    "empty"
                } else {
                    "transcribed"
                });
            }
            Err(reason) => break Err(reason),
        }
    };
    let _ = session.resource_drop_async(&mut instance.store).await;
    match ended {
        Ok(status) => shared.end(status, None),
        Err(reason) => shared.fail(&reason),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_usage_in_the_realtime_api_shape() {
        let usage = usage_json(&realtime::Usage {
            input_text_tokens: 300,
            input_audio_tokens: 700,
            cached_text_tokens: 100,
            cached_audio_tokens: 100,
            output_text_tokens: 50,
            output_audio_tokens: 250,
        });
        assert_eq!(usage["input_tokens"], 1000);
        assert_eq!(usage["output_tokens"], 300);
        assert_eq!(usage["input_token_details"]["cached_tokens"], 200);
        assert_eq!(usage["output_token_details"]["audio_tokens"], 250);
    }

    #[test]
    fn keeps_one_copy_of_each_name() {
        let first = intern("marin".to_string());
        let second = intern("marin".to_string());
        assert!(std::ptr::eq(first, second));
    }
}
