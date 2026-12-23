//! The chat session: its state, the events that change it, and the loop that
//! draws it.
//!
//! Everything the session shows lives in `App` and changes only on this loop.
//! Network requests, commands and child processes run as tasks and report back
//! as `AppEvent`s, so the state is never touched from two places at once.

pub mod adapter;
mod keys;
mod themes;
mod uploads;
mod view;

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};

use self::adapter::{Adapter, Out};
use self::uploads::Uploads;
use crate::api::{ApiClient, ExtensionCommand, LlmProviderStatus, RuntimeInfo};
use crate::attachments::{PathSuggestion, list_path_suggestions};
use crate::commands::{ATTACH_COMMAND, CommandId, list_commands, new_conversation};
use crate::config::{PrismConfig, ws_url_from_http_url};
use crate::event::LifeReport;
use crate::event::{AppEvent, AppTx, Ctx, Offered, Opened, PanelId};
use crate::images::graphics::TerminalGraphics;
use crate::panels::config::ConfigPanel;
use crate::panels::extensions::ExtensionsPanel;
use crate::panels::feedback::FeedbackPanel;
use crate::panels::resume::ResumeList;
use crate::panels::schedules::SchedulesPanel;
use crate::panels::sign_in::SignInPanel;
use crate::panels::webhooks::WebhooksPanel;
use crate::panels::{PanelAction, PanelMsg};
use crate::program_resume::{ResumeRecord, ResumeReporting, report};
use crate::protocol::{
    AttachmentMeta, ContextUsage, Role, SignInRequest, TURN_FAILED_TEXT, ThreadMode, ThreadSummary,
    TuiMessage, TurnEvent, TurnOutcome, TurnState, Viewer, now_iso,
};
use crate::status_report::{ProgramStatus, program_status_sequence};
use crate::term::input::{Input, InputParser, PasteBuffer};
use crate::term::renderer::Renderer;
use crate::term::terminal::{self, Reader, TermInput};
use crate::theming::choice::ThemeSettings;
use crate::theming::custom::{self, themes_dir};
use crate::theming::session::ThemeSession;
use crate::theming::terminal_colors;
use crate::transcript::{ChatEntry, append_local, mark_failed, upsert_message, with_history};
use crate::ui::command_popup::PopupItem;
use crate::ui::context_report::{CONTEXT_REPORT, report_text};
use crate::ui::diff_panel::DiffPanel;
use crate::ui::layout::DrawnText;
use crate::ui::logo::LogoImage;
use crate::ui::message_list::{RowCache, SHOWN_ENTRIES, TURN_END, TURN_FAILED, is_turn_marker};
use crate::ui::question_card::{Card, QuestionPanel, card_of};
use crate::ui::render_cache::{ImageStore, MarkdownCache};
use crate::ui::spinner::{INTERVAL_MS, clock};
use crate::ui::status_bar::prettify_model_id;
use crate::ui::text_input::TextInput;
use crate::ui::theme_editor::ThemeEditor;
use crate::ui::theme_picker::ThemePicker;
use crate::ui::tool_call::count;
use crate::ui::usage_report::{USAGE_REPORT, report_text as usage_report_text};

/// What the agent's model reads as while Auto mode picks one per turn.
const AUTO_MODELS: &str = "Auto models";

/// Shown once per install while the runtime's product telemetry goes to the Prism team.
const TELEMETRY_NOTICE: &str = "Prism sends usage data to Mirantis. What is sent: \
     https://github.com/Mirantis/prism/blob/main/docs/configuration.md#observability";

/// Where the telemetry notice is between the runtime's answer and its record.
#[derive(Debug, Default, PartialEq)]
enum NoticeState {
    #[default]
    None,
    /// In the transcript, but no chat view has drawn it yet.
    Queued,
    Recorded,
}

impl NoticeState {
    /// True once: at the first chat view drawn after the notice was queued. The
    /// `--resume` picker, a sign-in and a full-screen panel hide the chat, so leaving
    /// the picker with Escape records nothing.
    fn drawn(&mut self) -> bool {
        let first = *self == NoticeState::Queued;
        if first {
            *self = NoticeState::Recorded;
        }
        first
    }
}

/// How long to wait before asking the runtime again for this session's conversation.
const THREAD_RETRY: Duration = Duration::from_millis(2_000);

/// Ctrl+V, as the terminal sends it.
const PASTE_KEY: &str = "\x16";

/// How long a lone Escape waits for the rest of a sequence.
const ESCAPE_FLUSH: Duration = Duration::from_millis(20);

/// How long an unfinished paste waits for its next bytes.
const PASTE_FLUSH: Duration = Duration::from_secs(1);

pub enum Panel {
    Schedules(SchedulesPanel),
    Config(ConfigPanel),
    Webhooks(WebhooksPanel),
    Extensions(ExtensionsPanel),
    Feedback(FeedbackPanel),
}

pub struct Options {
    pub cfg: PrismConfig,
    pub version: String,
    pub graphics: TerminalGraphics,
    pub resume: Option<(Vec<ThreadSummary>, String)>,
    /// The conversation the launch flags named (`--resume <id>`, `--continue`), opened with no picker.
    pub thread: Option<Opened>,
    /// What the runtime said about itself, when the launch flags asked it. Without it
    /// the session asks as it opens its conversation.
    pub runtime: Option<RuntimeInfo>,
    /// Set when the terminal can resume this session after it restarts (OSC 7577).
    pub resume_reporting: Option<ResumeReporting>,
    /// Keys typed while the terminal answered the start-up probe.
    pub typed_early: String,
    pub interactive: bool,
}

pub struct App {
    cfg: PrismConfig,
    graphics: TerminalGraphics,
    ctx: Ctx,
    adapter: Adapter,
    reader: Option<Reader>,
    parser: InputParser,
    paste: PasteBuffer,
    /// When the held input, a lone Escape or an unfinished paste, is read as it stands.
    input_deadline: Option<Instant>,

    entries: Vec<ChatEntry>,
    /// The `--resume` picker, until a conversation is picked.
    resume: Option<ResumeList>,
    /// The conversation the launch named, until `start` opens it.
    launch_thread: Option<Opened>,
    resume_reporting: Option<ResumeReporting>,
    /// The conversation and suspension the last resume report was written for.
    reported: (Option<String>, bool),
    /// A conversation was picked and its history is loading.
    resuming: bool,
    active_thread_id: Option<String>,
    /// The latest read of the `/diff` panel's changes; an answer to an earlier one
    /// is out of date.
    diff_request: u64,
    status_error: Option<Option<String>>,
    last_turn: Option<TurnEvent>,
    me: Option<Viewer>,
    context_usage: Option<ContextUsage>,
    shutting_down: bool,
    composer: TextInput,
    command_index: usize,
    /// The extension commands as last read, listed in the popup while it is open.
    extension_commands: Vec<ExtensionCommand>,
    /// A submitted slash draft waits for the extension commands to be read.
    discovering: bool,
    /// The `/attach` suggestions and the draft they were listed for, so a frame reads the
    /// directory only when the draft changes.
    path_cache: RefCell<Option<(String, Arc<Vec<PathSuggestion>>)>>,
    expanded_message_id: Option<String>,
    panel: Option<Panel>,
    /// The `/diff` panel, while it is shown.
    diff: Option<DiffPanel>,
    offered: Offered,
    sign_in: Option<SignInRequest>,
    closed_sign_in_id: Option<String>,
    sign_in_panel: Option<SignInPanel>,
    staged: Vec<AttachmentMeta>,
    uploads: Uploads,
    history: Vec<String>,
    history_index: Option<usize>,
    /// The composer's value when Up entered history, which Down past the newest entry brings back.
    draft: String,
    /// How the composer's text was drawn in the last frame, for Up and Down.
    composer_text: DrawnText,
    compacting: bool,
    update_available: Option<String>,
    llm_provider: Option<LlmProviderStatus>,
    telemetry_notice: NoticeState,
    suspended: bool,
    spinner_frame: usize,
    life: LifeReport,
    /// When the running or queued turn, or the compaction, began.
    turn_started: Option<Instant>,
    /// The newest entry when the running turn began: the turn's rows come after it.
    turn_from: Option<String>,
    compact_started: Option<Instant>,
    /// The panel answering the newest waiting question card.
    question: Option<QuestionPanel>,
    /// The cards that had their one automatic opening. Tab opens one again.
    offered_cards: std::collections::HashSet<String>,
    /// The generated UI whose buttons have the keyboard, and the button it is on.
    ui_focus: Option<(String, usize)>,
    /// The generated UIs pressed here, whose pressed state has not arrived yet.
    pressed_uis: std::collections::HashSet<String>,
    themes: ThemeSession,
    /// The `/theme` picker, in the composer's place while it is open.
    theme_picker: Option<ThemePicker>,
    /// The custom theme editor, opened from the picker.
    theme_editor: Option<ThemeEditor>,
    /// The terminal is a TTY both ways, so it answers colour queries and takes colour sequences.
    term_colors: bool,
    /// What the theme settings and files said at start-up, for the first frames.
    theme_notices: Vec<String>,

    logo: LogoImage,
    /// The working folder as the welcome card names it, read once.
    folder: String,
    images: ImageStore,
    markdown: MarkdownCache,
    rows_cache: RowCache,
    renderer: Renderer,
    program_status: String,
    columns: usize,
    rows: usize,
}

fn system_message(text: &str) -> TuiMessage {
    TuiMessage {
        id: format!("system-{}", uuid::Uuid::new_v4()),
        thread_id: String::new(),
        role: Role::System,
        content: text.to_string(),
        triggered_by: "USER_INPUT".into(),
        tool_calls: serde_json::Value::Null,
        blocks: serde_json::Value::Null,
        created_at: now_iso(),
        attachments: None,
        sender_id: None,
        sender_name: None,
        agent_message_kind: None,
    }
}

/// The tool calls of the agent rows after the entry `from`, the newest entry when the
/// turn began. A message sent while the agent works is in the same turn, so it does
/// not restart the count. Without `from` (a turn already running when this session
/// opened), the count starts after your last message.
fn calls_after(entries: &[ChatEntry], from: Option<&str>) -> usize {
    let began = from.and_then(|id| entries.iter().position(|e| e.message.id == id));
    let start = match began {
        Some(at) => at + 1,
        None => entries
            .iter()
            .rposition(|e| e.message.role == Role::User)
            .map_or(0, |at| at + 1),
    };
    entries[start..]
        .iter()
        .filter(|e| e.message.role == Role::Agent)
        .map(|e| e.message.tool_calls.as_array().map_or(0, Vec::len))
        .sum()
}

/// What Ctrl+O opens, in turn, among the entries on screen: the newest agent message
/// with tool calls or thinking, then the newest one with tool calls when that first
/// message has none.
fn details_targets(entries: &[ChatEntry]) -> Vec<&TuiMessage> {
    let mut agents = entries
        .iter()
        .rev()
        .take(SHOWN_ENTRIES)
        .map(|e| &e.message)
        .filter(|m| m.role == Role::Agent);
    let Some(first) = agents.find(|m| has_calls(m) || crate::ui::reasoning::has_thinking(m)) else {
        return Vec::new();
    };
    if has_calls(first) {
        return vec![first];
    }
    std::iter::once(first)
        .chain(agents.find(|m| has_calls(m)))
        .collect()
}

/// The message the next Ctrl+O opens after `open`: the next target, and none after
/// the last, which closes the details.
fn next_target<'a>(targets: &[&'a TuiMessage], open: Option<&str>) -> Option<&'a TuiMessage> {
    let next = match targets.iter().position(|m| Some(m.id.as_str()) == open) {
        Some(i) => i + 1,
        None => 0,
    };
    targets.get(next).copied()
}

/// Whether the message lists tool calls.
fn has_calls(message: &TuiMessage) -> bool {
    message.tool_calls.as_array().is_some_and(|a| !a.is_empty())
}

/// The popup row that `draft` names in full, if any.
fn exact_row(rows: &[PopupItem], draft: &str) -> Option<usize> {
    rows.iter().position(|r| r.name == draft)
}

/// What `/copy` copies: the newest message, past the lines that end a turn.
fn last_message_content(entries: &[ChatEntry]) -> Option<String> {
    entries
        .iter()
        .rev()
        .find(|e| !is_turn_marker(&e.message))
        .map(|e| e.message.content.clone())
}

impl App {
    fn new(opts: Options, tx: AppTx, reader: Option<Reader>) -> App {
        let api = Arc::new(ApiClient::new(&opts.cfg.http_url));
        let ctx = Ctx {
            api: api.clone(),
            tx: tx.clone(),
            interactive: opts.interactive,
            open_panel: Arc::default(),
        };
        let (columns, rows) = terminal::size();
        let (settings, mut theme_notices) = ThemeSettings::from_config(&opts.cfg);
        let mut themes = ThemeSession::new(settings, opts.graphics.background);
        theme_notices.extend(themes.set_customs(custom::load(&themes_dir())));
        let mut adapter = Adapter::new(api, tx);
        adapter.connect(ws_url_from_http_url(&opts.cfg.http_url), &opts.version);
        App {
            themes,
            theme_picker: None,
            theme_editor: None,
            term_colors: opts.interactive && terminal::stdout_is_tty(),
            theme_notices,
            cfg: opts.cfg,
            graphics: opts.graphics,
            ctx,
            adapter,
            reader,
            parser: InputParser::new(),
            paste: PasteBuffer::default(),
            input_deadline: None,
            entries: Vec::new(),
            resume: opts
                .resume
                .map(|(sessions, cwd)| ResumeList::new(sessions, cwd)),
            launch_thread: opts.thread,
            resume_reporting: opts.resume_reporting,
            reported: (None, false),
            resuming: false,
            active_thread_id: None,
            diff_request: 0,
            status_error: None,
            last_turn: None,
            me: None,
            context_usage: None,
            shutting_down: false,
            composer: TextInput::default(),
            command_index: 0,
            extension_commands: Vec::new(),
            discovering: false,
            path_cache: RefCell::default(),
            expanded_message_id: None,
            panel: None,
            diff: None,
            offered: Offered::default(),
            sign_in: None,
            closed_sign_in_id: None,
            sign_in_panel: None,
            staged: Vec::new(),
            uploads: Uploads::default(),
            history: Vec::new(),
            history_index: None,
            draft: String::new(),
            composer_text: DrawnText::default(),
            compacting: false,
            update_available: None,
            llm_provider: None,
            telemetry_notice: NoticeState::None,
            suspended: false,
            spinner_frame: 0,
            life: LifeReport::default(),
            turn_started: None,
            turn_from: None,
            compact_started: None,
            question: None,
            offered_cards: std::collections::HashSet::new(),
            ui_focus: None,
            pressed_uis: std::collections::HashSet::new(),
            logo: LogoImage::new(),
            folder: std::env::current_dir()
                .map(|d| {
                    let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
                    view::tilde(&d, home.as_deref().map(std::path::Path::new))
                })
                .unwrap_or_default(),
            images: ImageStore::new(),
            markdown: MarkdownCache::default(),
            rows_cache: RowCache::default(),
            renderer: Renderer::new(),
            program_status: String::new(),
            columns,
            rows,
        }
    }

    fn start(&mut self, typed_early: &str) {
        if self.term_colors {
            terminal::write(terminal_colors::reports_on());
        }
        self.apply_theme();
        crate::theming::watch::watch(themes_dir(), self.ctx.tx.clone());
        // A thread the launch named is shown as the picker shows a picked one.
        if let Some(opened) = self.launch_thread.take() {
            self.open(opened);
        } else if self.resume.is_none() {
            self.open_conversation();
        }
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            // Unreachable or an older runtime: the `update` events remain the source.
            if let Ok(status) = ctx.api.update_status().await
                && status.enabled
                && status.update_available
                && let Some(version) = status.latest_version
            {
                ctx.send(AppEvent::UpdateHint(version));
            }
        });
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            let feedback = ctx.api.feedback_available().await;
            ctx.send(AppEvent::FeedbackOffered(feedback));
        });
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            // A runtime that cannot answer shows no warning; chat reports its own errors.
            if let Ok(status) = ctx.api.get_llm_provider().await {
                ctx.send(AppEvent::LlmProvider(status));
            }
        });
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            if let Ok(true) = ctx.api.telemetry_notice().await {
                ctx.send(AppEvent::TelemetryNotice);
            }
        });
        self.refresh_life();
        for notice in std::mem::take(&mut self.theme_notices) {
            self.append_system(&notice);
        }
        if !typed_early.is_empty() {
            self.on_text(typed_early);
        }
    }

    /// Read what the agent runs on its own: at start, after each turn and command, and
    /// when a panel closes.
    /// A request that fails leaves its part of the report empty.
    fn refresh_life(&self) {
        let ctx = self.ctx.clone();
        let thread_id = self.active_thread_id.clone();
        tokio::spawn(async move {
            let api = &ctx.api;
            let (details, selection, model, crons) = tokio::join!(
                api.get_details(),
                api.get_model_selection(),
                api.get_model(),
                api.list_cron_tasks(),
            );
            let goal = match &thread_id {
                Some(id) => api.get_thread_goal(id).await.ok().flatten(),
                None => None,
            };
            ctx.send(AppEvent::Life(LifeReport {
                name: details.ok().map(|d| d.name).filter(|n| !n.is_empty()),
                // In Auto mode each turn picks its model, so no one model is named.
                model: match selection {
                    Ok(s) if s.effective_mode == "auto" => Some(AUTO_MODELS.to_string()),
                    _ => model.ok().flatten(),
                },
                schedules: crons
                    .map(|c| c.iter().filter(|t| t.is_active).count())
                    .unwrap_or(0),
                goal: goal.filter(|g| g.status == "active"),
            }));
        });
    }

    /// The messages Ctrl+O shows in full, in the order it opens them.
    fn details_targets(&self) -> Vec<&TuiMessage> {
        details_targets(&self.entries)
    }

    /// The tool calls the agent made in this turn.
    fn calls_this_turn(&self) -> usize {
        calls_after(&self.entries, self.turn_from.as_deref())
    }

    /// The model the runtime last ran, or the one the settings name.
    /// The model the last turn ran, else the agent's, else the `modelId` setting.
    fn model_name(&self) -> Option<String> {
        self.context_usage
            .as_ref()
            .map(|u| u.model_id.as_str())
            .or(self.life.model.as_deref())
            .or(self.cfg.model_id.as_deref())
            .map(prettify_model_id)
    }

    /// The agent's name as the runtime has it, or the one the settings name.
    fn agent_name(&self) -> &str {
        self.life.name.as_deref().unwrap_or(&self.cfg.agent_name)
    }

    /// The newest question card still waiting for an answer.
    fn waiting_card(&self) -> Option<Card> {
        self.entries
            .iter()
            .rev()
            .find_map(|e| card_of(&e.message).filter(Card::waiting))
    }

    /// Open the panel for a card the first time it waits, unless the person is
    /// typing: a key meant for the draft must not answer the card. Close a panel
    /// whose card closed.
    fn sync_question(&mut self) {
        let Some(card) = self.waiting_card() else {
            self.question = None;
            return;
        };
        if self.question.as_ref().is_some_and(|q| q.card.id == card.id) {
            return;
        }
        let first = self.offered_cards.insert(card.id.clone());
        let open = self.question.is_some() || self.composer.value.is_empty();
        self.question = (first && open).then(|| QuestionPanel::new(card));
    }

    /// Open the panel for the newest waiting card, for Tab.
    fn open_question(&mut self) -> bool {
        let Some(card) = self.waiting_card() else {
            return false;
        };
        self.question = Some(QuestionPanel::new(card));
        true
    }

    /// Start a fresh conversation, or open the agent's one conversation in
    /// single-thread mode. A runtime that is not up yet is asked again until it answers.
    fn open_conversation(&self) {
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            let opened = async {
                let runtime = ctx.api.runtime_info().await?;
                ctx.send(AppEvent::Runtime(runtime));
                match runtime.thread_mode {
                    ThreadMode::Multi => {
                        let thread_id = new_conversation(&ctx.api, runtime).await?;
                        Some(Opened {
                            thread_id,
                            existing: false,
                            context_usage: None,
                        })
                    }
                    ThreadMode::Single => {
                        let conversation = ctx.api.list_threads(None).await?.into_iter().next()?;
                        Some(Opened {
                            thread_id: conversation.id,
                            existing: true,
                            context_usage: conversation.context_usage,
                        })
                    }
                }
            }
            .await;
            ctx.send(AppEvent::Opened(opened));
        });
    }

    /// Offer `/clear` only where a conversation can start, and name no folder for a
    /// runtime on another machine, whose commands do not run in it.
    fn on_runtime(&mut self, runtime: RuntimeInfo) {
        self.offered.single_thread = runtime.thread_mode == ThreadMode::Single;
        if !runtime.on_this_machine {
            self.folder.clear();
        }
        self.clamp_command_index();
    }

    /// Make `opened` the session's conversation: an existing one with its history.
    fn open(&mut self, opened: Opened) {
        if opened.existing {
            if let Some(usage) = opened.context_usage {
                self.context_usage = Some(usage);
            }
            let outs = self.adapter.resume_thread(&opened.thread_id);
            self.apply_outs(outs);
        } else {
            self.adapter.adopt(&opened.thread_id);
        }
        self.active_thread_id = Some(opened.thread_id);
        self.refresh_life();
    }

    /// Report to the terminal how to resume this session's conversation
    /// (`--resume <id>`), when the conversation changes and when a child process
    /// gives the terminal back.
    fn report_program_resume(&mut self) {
        let now = (self.active_thread_id.clone(), self.suspended);
        if now == self.reported {
            return;
        }
        self.reported = now;
        let (Some(reporting), Some(thread_id)) = (&self.resume_reporting, &self.active_thread_id)
        else {
            return;
        };
        if self.suspended {
            return;
        }
        let mut argv = reporting.command.clone();
        argv.extend(["--resume".to_string(), thread_id.clone()]);
        let record = ResumeRecord::Command {
            argv: &argv,
            cwd: &reporting.cwd,
        };
        report(&record, &reporting.token);
    }

    /// A user exit (Ctrl+C, /exit, Escape in the picker) clears the terminal's resume
    /// record. A hang-up or a termination leaves it.
    fn clear_program_resume(&self) {
        if let Some(reporting) = &self.resume_reporting {
            report(&ResumeRecord::Clear, &reporting.token);
        }
    }

    fn append_system(&mut self, text: &str) {
        append_local(&mut self.entries, system_message(text));
    }

    fn turn_state(&self) -> TurnState {
        self.last_turn
            .as_ref()
            .map(|t| t.state)
            .unwrap_or(TurnState::Idle)
    }

    fn sign_in_open(&self) -> bool {
        self.sign_in
            .as_ref()
            .is_some_and(|r| Some(&r.id) != self.closed_sign_in_id.as_ref())
    }

    fn show_sign_in(&self) -> bool {
        self.sign_in_open() && !self.suspended
    }

    // ---- the composer's popup ----

    fn slash_mode(&self) -> bool {
        let v = &self.composer.value;
        v.starts_with('/') && !v.contains(' ')
    }

    fn attach_prefix() -> String {
        format!("{ATTACH_COMMAND} ")
    }

    fn attach_mode(&self) -> bool {
        self.composer.value.starts_with(&Self::attach_prefix())
    }

    fn filtered_commands(&self) -> Vec<PopupItem> {
        if !self.slash_mode() {
            return Vec::new();
        }
        let v = &self.composer.value;
        list_commands(
            if v.len() == 1 { "/" } else { v },
            &self.extension_commands,
            &self.hidden_commands(),
        )
    }

    /// The commands this runtime does not offer.
    pub(super) fn hidden_commands(&self) -> Vec<CommandId> {
        let mut hidden = Vec::new();
        if self.offered.single_thread {
            hidden.push(CommandId::Clear);
        }
        if !self.offered.feedback {
            hidden.push(CommandId::Feedback);
        }
        hidden
    }

    /// Read the extension commands again, for a draft that just started a command.
    /// The last list stays until the answer arrives, and a failed read keeps it.
    fn refresh_extension_commands(&self) {
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            if let Ok(commands) = ctx.api.list_extension_commands().await {
                ctx.send(AppEvent::ExtensionCommands(commands));
            }
        });
    }

    fn path_suggestions(&self) -> Arc<Vec<PathSuggestion>> {
        if !self.attach_mode() {
            // The next attach mode reads the directory again.
            self.path_cache.take();
            return Arc::default();
        }
        let draft = &self.composer.value;
        if let Some((value, list)) = &*self.path_cache.borrow()
            && value == draft
        {
            return list.clone();
        }
        let partial = &draft[Self::attach_prefix().len()..];
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let list = Arc::new(list_path_suggestions(partial, &cwd));
        *self.path_cache.borrow_mut() = Some((draft.clone(), list.clone()));
        list
    }

    fn popup_len(&self) -> usize {
        if self.slash_mode() {
            self.filtered_commands().len()
        } else {
            self.path_suggestions().len()
        }
    }

    fn safe_index(&self) -> usize {
        let len = self.popup_len();
        if len == 0 {
            0
        } else {
            self.command_index.min(len - 1)
        }
    }

    /// Keep the popup's selection inside the list as it shrinks.
    fn clamp_command_index(&mut self) {
        if self.command_index >= self.popup_len() {
            self.command_index = 0;
        }
    }

    /// After an edit, highlight the row the draft now names in full, else keep the
    /// selection inside the list. The list can reorder as the user types, so the
    /// edit that finishes a command's name selects that command rather than the
    /// row that now sits at the old index.
    fn select_after_edit(&mut self) {
        if let Some(row) = exact_row(&self.filtered_commands(), &self.composer.value) {
            self.command_index = row;
        }
        self.clamp_command_index();
    }

    // ---- events ----

    fn handle(&mut self, event: AppEvent) {
        match event {
            AppEvent::Term(TermInput::Text(text)) => self.on_text(&text),
            AppEvent::Term(TermInput::Resize) => self.on_resize(),
            AppEvent::FlushInput => {
                self.input_deadline = None;
                let mut events = self.paste.release();
                events.extend(self.parser.flush_pending_escape());
                for event in events {
                    self.on_input_event(&event);
                }
            }
            AppEvent::Ws(e) => {
                let outs = self.adapter.on_ws(e);
                self.apply_outs(outs);
            }
            AppEvent::Opened(None) => {
                let tx = self.ctx.tx.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(THREAD_RETRY).await;
                    let _ = tx.send(AppEvent::RetryOpen);
                });
            }
            AppEvent::RetryOpen => self.open_conversation(),
            AppEvent::Opened(Some(opened)) => self.open(opened),
            AppEvent::History {
                generation,
                messages,
            } => {
                let outs = self.adapter.on_history(generation, messages);
                self.apply_outs(outs);
            }
            AppEvent::System(text) => {
                if !text.is_empty() {
                    self.append_system(&text);
                }
            }
            AppEvent::CommandDone(text) => {
                if !text.is_empty() {
                    self.append_system(&text);
                }
                // A command can rename the agent, change its model, its schedules or the goal.
                self.refresh_life();
            }
            AppEvent::SendMessage(text) => self.send_message(text, Vec::new()),
            AppEvent::OpenThemePicker => self.open_theme_picker(),
            AppEvent::Cleared(thread_id) => self.clear_conversation(thread_id),
            AppEvent::ContextReport {
                thread_id,
                breakdown,
            } => {
                // `/clear` or `/resume` can open another conversation before the answer.
                if self.active_thread_id.as_ref() != Some(&thread_id) {
                    return;
                }
                let mut message = system_message(&report_text(&breakdown));
                message.triggered_by = CONTEXT_REPORT.into();
                message.blocks = serde_json::to_value(&breakdown).unwrap_or_default();
                append_local(&mut self.entries, message);
            }
            AppEvent::UsageReport(rows) => {
                let mut message = system_message(&usage_report_text(&rows));
                message.triggered_by = USAGE_REPORT.into();
                message.blocks = serde_json::to_value(&rows).unwrap_or_default();
                append_local(&mut self.entries, message);
            }
            AppEvent::ToggleDiff => {
                self.diff = match self.diff {
                    Some(_) => None,
                    None => Some(DiffPanel::new()),
                };
                self.refresh_diff();
            }
            AppEvent::DiffLoaded {
                thread_id,
                request,
                diff,
            } => {
                let current = request == self.diff_request
                    && self.active_thread_id.as_ref() == Some(&thread_id);
                if let Some(panel) = self.diff.as_mut().filter(|_| current) {
                    panel.loaded(diff);
                }
            }
            AppEvent::Runtime(runtime) => self.on_runtime(runtime),
            AppEvent::FeedbackOffered(feedback) => {
                self.offered.feedback = feedback;
                self.clamp_command_index();
            }
            AppEvent::ThemesChanged => self.on_themes_changed(),
            AppEvent::OpenPanel(id) => {
                self.ctx.open_panel.fetch_add(1, Ordering::Relaxed);
                self.panel = Some(match id {
                    PanelId::Schedules => Panel::Schedules(SchedulesPanel::open(&self.ctx)),
                    PanelId::Config => Panel::Config(ConfigPanel::open(&self.ctx)),
                    PanelId::Webhooks => Panel::Webhooks(WebhooksPanel::open(&self.ctx)),
                    PanelId::Extensions => Panel::Extensions(ExtensionsPanel::open(&self.ctx)),
                    PanelId::Feedback => Panel::Feedback(FeedbackPanel::open()),
                });
            }
            AppEvent::SlashDiscovered { draft, commands } => {
                self.discovering = false;
                match commands {
                    Ok(commands) => {
                        self.extension_commands = commands;
                        self.submit_slash(draft, true);
                    }
                    // The draft stays in the composer and nothing reaches the model.
                    Err(error) => self.append_system(&format!(
                        "Could not read the extension commands, so {draft} was not sent: {error}"
                    )),
                }
            }
            AppEvent::ExtensionCommands(commands) => {
                self.extension_commands = commands;
                self.clamp_command_index();
            }
            AppEvent::Uploaded { batch, result } => self.on_uploaded(batch, result),
            AppEvent::Shutdown => self.shutting_down = true,
            AppEvent::Panel(panel, msg) => self.on_panel_msg(panel, msg),
            AppEvent::Suspend(ack) => {
                self.suspended = true;
                self.sign_in_panel = None;
                let mut out = String::new();
                self.renderer.clear(&mut out);
                out.push_str(terminal::SHOW_CURSOR);
                if self.term_colors {
                    out.push_str(&self.themes.suspend());
                }
                terminal::write(&out);
                terminal_colors::mark_painted(false);
                if let Some(r) = &self.reader {
                    r.pause();
                }
                terminal::disable_raw();
                let _ = ack.send(());
            }
            AppEvent::Resume(ack) => {
                terminal::enable_raw();
                if let Some(r) = &self.reader {
                    r.resume();
                }
                terminal::write(terminal::HIDE_CURSOR);
                if self.term_colors {
                    terminal::write(&self.themes.resume());
                    terminal_colors::mark_painted(self.themes.painted());
                }
                self.suspended = false;
                let _ = ack.send(());
            }
            AppEvent::UpdateHint(version) => self.update_available = Some(version),
            AppEvent::LlmProvider(status) => self.llm_provider = Some(status),
            AppEvent::TelemetryNotice => {
                self.append_system(TELEMETRY_NOTICE);
                self.telemetry_notice = NoticeState::Queued;
            }
            AppEvent::ImageLoaded { id, bitmap } => self.images.loaded(id, bitmap),
            AppEvent::SpinnerTick => self.spinner_frame = self.spinner_frame.wrapping_add(1),
            AppEvent::Life(report) => {
                self.life = report;
            }
            AppEvent::PressFailed { ui_id, error } => {
                self.pressed_uis.remove(&ui_id);
                self.append_system(&format!("The button press was not sent: {error}"));
            }
            AppEvent::CardAnswered { card_id, error } => {
                if let Some(error) = error {
                    if let Some(q) = self.question.as_mut().filter(|q| q.card.id == card_id) {
                        q.sending = false;
                    }
                    self.append_system(&format!("The answers were not sent: {error}"));
                }
            }
        }
    }

    fn on_resize(&mut self) {
        let (columns, rows) = terminal::size();
        // A narrower terminal reflows what is on screen, so the frame is erased and drawn again.
        if columns < self.columns {
            let mut out = String::new();
            self.renderer.clear(&mut out);
            terminal::write(&out);
        }
        self.columns = columns;
        self.rows = rows;
    }

    fn on_text(&mut self, text: &str) {
        self.input_deadline = None;
        for event in self.parser.push(text) {
            match self.paste.push(event) {
                Some(Input::Event(event)) => self.on_input_event(&event),
                Some(Input::Paste(events)) => self.on_paste(events),
                None => {}
            }
        }
        if self.paste.is_open() {
            self.input_deadline = Some(Instant::now() + PASTE_FLUSH);
        } else if self.parser.has_pending_escape() {
            self.input_deadline = Some(Instant::now() + ESCAPE_FLUSH);
        }
    }

    fn on_panel_msg(&mut self, panel: u64, msg: PanelMsg) {
        let ctx = self.ctx.clone();
        // A result for a panel that has closed since its request started is dropped.
        let current = panel == ctx.open_panel.load(Ordering::Relaxed);
        match (msg, &mut self.panel) {
            (
                PanelMsg::Schedules(_)
                | PanelMsg::Config(_)
                | PanelMsg::Webhooks(_)
                | PanelMsg::Extensions(_)
                | PanelMsg::Feedback(_),
                _,
            ) if !current => {}
            (PanelMsg::Schedules(m), Some(Panel::Schedules(p))) => p.on_msg(m, &ctx),
            (PanelMsg::Config(m), Some(Panel::Config(p))) => p.on_msg(m),
            (PanelMsg::Webhooks(m), Some(Panel::Webhooks(p))) => p.on_msg(m),
            (PanelMsg::Extensions(m), Some(Panel::Extensions(p))) => p.on_msg(m, &ctx),
            (PanelMsg::Feedback(m), Some(Panel::Feedback(p))) => {
                if p.on_msg(m, &ctx) == PanelAction::Close {
                    self.close_panel();
                }
            }
            (PanelMsg::SignIn(m), _) => {
                if let Some(p) = &mut self.sign_in_panel
                    && p.on_msg(m) == PanelAction::Close
                {
                    self.close_sign_in();
                }
            }
            _ => {}
        }
    }

    fn close_sign_in(&mut self) {
        self.closed_sign_in_id = self.sign_in.as_ref().map(|r| r.id.clone());
        self.sign_in_panel = None;
    }

    fn close_panel(&mut self) {
        self.panel = None;
        // A panel can change the schedules.
        self.refresh_life();
        let value = self.composer.value.clone();
        self.composer.reset(&value);
    }

    fn apply_outs(&mut self, outs: Vec<Out>) {
        for out in outs {
            match out {
                Out::Status(detail) => self.status_error = detail.map(Some),
                Out::Welcome(you) => self.me = Some(you),
                Out::History(messages) => self.entries = with_history(&self.entries, messages),
                Out::Message(msg) => upsert_message(&mut self.entries, msg),
                Out::Turn(turn) => self.on_turn(turn),
                Out::SendFailed {
                    message_id,
                    message,
                } => mark_failed(&mut self.entries, &message_id, &message),
                Out::ContextUsage(usage) => self.context_usage = Some(usage),
                Out::Compaction(event) => {
                    self.compacting = event.status == "started";
                    self.compact_started = self.compacting.then(Instant::now);
                    match event.status.as_str() {
                        "completed" => {
                            let n = event.messages_compacted.unwrap_or(0.0);
                            let when = if event.idle { " while idle" } else { "" };
                            let plural = if n == 1.0 { "" } else { "s" };
                            self.append_system(&format!(
                                "Conversation compacted{when} — {} older message{plural} summarized.",
                                crate::util::js_number(n)
                            ));
                        }
                        "skipped" if event.trigger == "manual" => {
                            let text = event
                                .detail
                                .unwrap_or_else(|| "Nothing to compact yet.".into());
                            self.append_system(&text);
                        }
                        "failed" if event.trigger == "manual" => {
                            let text = format!(
                                "Compaction failed: {}",
                                event.error.unwrap_or_else(|| "unknown error".into())
                            );
                            self.append_system(&text);
                        }
                        _ => {}
                    }
                }
                Out::Update(u) => match u.status.as_str() {
                    "available" => self.update_available = Some(u.version),
                    "updating" => {
                        self.update_available = None;
                        self.append_system(&format!(
                            "Backend updating to {} — reconnecting when it's back…",
                            u.version
                        ));
                    }
                    "failed" => {
                        let code = u.error_code.unwrap_or_else(|| "unknown error".into());
                        self.append_system(&format!("Update to {} failed ({code}).", u.version));
                    }
                    _ => {}
                },
                Out::SignIn(request) => self.sign_in = Some(request),
                Out::SignInEnded(id) => {
                    if self.sign_in.as_ref().is_some_and(|r| r.id == id) {
                        self.sign_in = None;
                        self.sign_in_panel = None;
                    }
                }
                Out::Unsupported(notice) => self.append_system(&notice),
                Out::Resynced => {
                    if self.resuming {
                        self.resuming = false;
                        self.resume = None;
                    }
                }
            }
        }
        self.sync_question();
    }

    fn on_turn(&mut self, turn: TurnEvent) {
        // Each reconnect restates an idle conversation without an outcome, which keeps
        // how its last turn ended.
        let keep = turn.state == TurnState::Idle
            && turn.outcome.is_none()
            && self
                .last_turn
                .as_ref()
                .is_some_and(|t| t.state == TurnState::Idle);
        let outcome = turn.outcome;
        let error = turn.error.clone();
        let working = turn.state != TurnState::Idle;
        if working && self.turn_started.is_none() {
            self.turn_started = Some(Instant::now());
            self.turn_from = self.entries.last().map(|e| e.message.id.clone());
        }
        let took = (!working)
            .then(|| self.turn_started.take())
            .flatten()
            .map(|at| clock(at.elapsed()));
        if !keep {
            self.last_turn = Some(turn);
        }
        let calls = match self.calls_this_turn() {
            0 => None,
            n => Some(count(n, "tool call")),
        };
        match outcome {
            Some(TurnOutcome::Completed) => {
                let mut parts: Vec<String> =
                    took.map(|t| format!("Worked {t}")).into_iter().collect();
                parts.extend(calls);
                parts.extend(self.model_name());
                self.append_marked(&parts.join(" · "), TURN_END);
            }
            Some(TurnOutcome::Cancelled) => {
                let took = took.map(|t| format!(" after {t}")).unwrap_or_default();
                let mut parts = vec![format!("Response stopped{took}")];
                parts.extend(calls);
                self.append_marked(&parts.join(" · "), TURN_END);
            }
            Some(TurnOutcome::Failed) => {
                let text = error.unwrap_or_else(|| TURN_FAILED_TEXT.into());
                self.append_marked(&text, TURN_FAILED);
            }
            None => {}
        }
        if !working {
            self.turn_from = None;
            self.refresh_life();
            // A turn can change the files.
            self.refresh_diff();
        }
    }

    /// Read the changes the `/diff` panel shows, while it is shown.
    fn refresh_diff(&mut self) {
        let (Some(_), Some(thread_id)) = (&self.diff, self.active_thread_id.clone()) else {
            return;
        };
        self.diff_request += 1;
        let request = self.diff_request;
        let ctx = self.ctx.clone();
        tokio::spawn(async move {
            let diff = ctx
                .api
                .thread_diff(&thread_id)
                .await
                .map_err(|e| e.detail_or_message());
            ctx.send(AppEvent::DiffLoaded {
                thread_id,
                request,
                diff,
            });
        });
    }

    /// Show the conversation `/clear` started in place of this one, which stays
    /// on the runtime for `--resume`.
    fn clear_conversation(&mut self, thread_id: String) {
        let mut out = String::new();
        self.renderer.clear(&mut out);
        terminal::write(&out);
        self.entries.clear();
        self.context_usage = None;
        self.last_turn = None;
        self.turn_started = None;
        self.turn_from = None;
        self.compacting = false;
        self.compact_started = None;
        self.expanded_message_id = None;
        self.question = None;
        self.offered_cards.clear();
        self.ui_focus = None;
        self.pressed_uis.clear();
        self.open(Opened {
            thread_id,
            existing: false,
            context_usage: None,
        });
        self.refresh_diff();
    }

    /// A line of this client's, drawn as `kind` (`TURN_END`, `TURN_FAILED`).
    fn append_marked(&mut self, text: &str, kind: &str) {
        let mut message = system_message(text);
        message.triggered_by = kind.into();
        append_local(&mut self.entries, message);
    }

    /// Drawn at once under the id it is sent with. The runtime's copy arrives with
    /// the same id and takes this row's place.
    fn send_message(&mut self, text: String, attachments: Vec<AttachmentMeta>) {
        let id = uuid::Uuid::new_v4().to_string();
        let ids: Vec<String> = attachments.iter().map(|a| a.id.clone()).collect();
        let mut msg = system_message(&text);
        msg.id = id.clone();
        msg.thread_id = self.active_thread_id.clone().unwrap_or_default();
        msg.role = Role::User;
        msg.attachments = if attachments.is_empty() {
            None
        } else {
            Some(attachments)
        };
        append_local(&mut self.entries, msg);
        self.adapter.submit(id, text, ids);
    }

    fn program_status(&self) -> ProgramStatus {
        if let Some(request) = &self.sign_in {
            return ProgramStatus::BlockedAuth(request.reason.clone());
        }
        let turn = self.last_turn.as_ref();
        match turn.map(|t| t.state) {
            Some(TurnState::Running) => return ProgramStatus::Working("Thinking".into()),
            Some(TurnState::Queued) => {
                return ProgramStatus::Working("Waiting for another conversation to finish".into());
            }
            _ => {}
        }
        if self.compacting {
            return ProgramStatus::Working("Compacting the conversation".into());
        }
        match turn.and_then(|t| t.outcome) {
            Some(TurnOutcome::Completed) => ProgramStatus::Done("Reply ready".into()),
            Some(TurnOutcome::Failed) => ProgramStatus::Error(
                turn.and_then(|t| t.error.clone())
                    .unwrap_or_else(|| TURN_FAILED_TEXT.into()),
            ),
            _ => ProgramStatus::Idle,
        }
    }

    /// A spinner is on screen.
    fn spinning(&self) -> bool {
        if self.shutting_down || self.suspended || self.resume.is_some() {
            return false;
        }
        if let Some(panel) = &self.panel {
            if self.show_sign_in() {
                return false;
            }
            return match panel {
                Panel::Schedules(p) => p.busy(),
                Panel::Config(p) => p.busy(),
                Panel::Webhooks(p) => p.busy(),
                Panel::Extensions(p) => p.busy(),
                Panel::Feedback(_) => false,
            };
        }
        !self.show_sign_in() && (self.turn_state() != TurnState::Idle || self.compacting)
    }

    fn render(&mut self) {
        if self.show_sign_in()
            && self.sign_in_panel.is_none()
            && let Some(request) = &self.sign_in
        {
            self.sign_in_panel = Some(SignInPanel::new(request));
        }
        if !self.show_sign_in() {
            self.sign_in_panel = None;
        }
        let mut out = String::new();
        if terminal::stdout_is_tty() {
            let sequence = program_status_sequence(&self.program_status());
            if sequence != self.program_status {
                out.push_str(&sequence);
                self.program_status = sequence;
            }
        }
        let lines = self.frame();
        for attachment in self.images.take_wanted() {
            let ctx = self.ctx.clone();
            tokio::spawn(async move {
                let bitmap = match ctx.api.download_attachment(&attachment.id).await {
                    Ok(bytes) => {
                        let media_type = attachment.media_type.clone();
                        tokio::task::spawn_blocking(move || {
                            crate::images::decode::decode_image(&bytes, &media_type).ok()
                        })
                        .await
                        .ok()
                        .flatten()
                        .map(Arc::new)
                    }
                    Err(_) => None,
                };
                ctx.send(AppEvent::ImageLoaded {
                    id: attachment.id,
                    bitmap,
                });
            });
        }
        if !self.suspended {
            out.push_str(&self.logo.take_transmission());
            out.push_str(&self.images.take_transmissions());
            self.renderer.render(&lines, self.rows, &mut out);
        }
        terminal::write(&out);
    }

    fn finish(&mut self) {
        let mut out = String::new();
        self.renderer.release(&mut out);
        out.push_str(terminal::SHOW_CURSOR);
        if self.term_colors {
            out.push_str(&self.themes.suspend());
        }
        if terminal::stdout_is_tty() {
            out.push_str(&program_status_sequence(&ProgramStatus::Clear));
        }
        terminal::write(&out);
        terminal_colors::mark_painted(false);
        self.adapter.disconnect();
        // Stdin is free for a question after the session.
        if let Some(reader) = &self.reader {
            reader.pause();
        }
    }
}

/// Run the chat session until it shuts down. Returns the exit code.
pub async fn run(
    opts: Options,
    reader: Option<Reader>,
    mut term_rx: mpsc::UnboundedReceiver<TermInput>,
) -> i32 {
    let (tx, mut rx) = mpsc::unbounded_channel::<AppEvent>();
    let typed_early = opts.typed_early.clone();
    let runtime = opts.runtime;
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            while let Some(input) = term_rx.recv().await {
                if tx.send(AppEvent::Term(input)).is_err() {
                    return;
                }
            }
        });
    }
    #[cfg(unix)]
    {
        let tx = tx.clone();
        tokio::spawn(async move {
            let Ok(mut winch) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())
            else {
                return;
            };
            while winch.recv().await.is_some() {
                let _ = tx.send(AppEvent::Term(TermInput::Resize));
            }
        });
    }
    let mut app = App::new(opts, tx.clone(), reader);
    terminal::write(terminal::HIDE_CURSOR);
    // Before the first frame, so a history that arrives next finds the final header.
    if let Some(runtime) = runtime {
        app.on_runtime(runtime);
    }
    app.start(&typed_early);
    app.report_program_resume();
    app.render();
    let mut next_tick = Instant::now() + Duration::from_millis(INTERVAL_MS);
    loop {
        let spinning = app.spinning();
        let flush_at = app.input_deadline;
        let event = tokio::select! {
            ev = rx.recv() => match ev {
                Some(ev) => ev,
                None => break,
            },
            _ = sleep_until(next_tick), if spinning => {
                next_tick = Instant::now() + Duration::from_millis(INTERVAL_MS);
                AppEvent::SpinnerTick
            }
            _ = sleep_until(flush_at.unwrap_or_else(Instant::now)), if flush_at.is_some() => AppEvent::FlushInput,
        };
        if !spinning {
            next_tick = Instant::now() + Duration::from_millis(INTERVAL_MS);
        }
        app.handle(event);
        while let Ok(ev) = rx.try_recv() {
            app.handle(ev);
        }
        app.report_program_resume();
        app.render();
        if app.shutting_down {
            app.clear_program_resume();
            break;
        }
    }
    app.finish();
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(id: &str, role: &str, calls: usize) -> ChatEntry {
        let tool_calls: Vec<_> = (0..calls)
            .map(|_| json!({"tool":"shell_exec","input":{"command":"ls"}}))
            .collect();
        ChatEntry {
            message: crate::protocol::coerce_message(
                &json!({"id": id, "role": role, "content": "x", "toolCalls": tool_calls}),
            )
            .unwrap(),
            local: false,
            failed: None,
        }
    }

    fn thinking(id: &str, calls: usize) -> ChatEntry {
        let mut e = entry(id, "AGENT", calls);
        e.message.blocks = json!([{"type": "reasoning", "text": "Check CI first."}]);
        e
    }

    fn ids(targets: &[&TuiMessage]) -> Vec<String> {
        targets.iter().map(|m| m.id.clone()).collect()
    }

    #[test]
    fn ctrl_o_opens_the_newest_thinking_then_the_newest_tool_calls_then_closes() {
        let entries = vec![
            entry("ran", "AGENT", 1),
            entry("thanks", "USER", 0),
            thinking("thought", 0),
        ];
        let targets = details_targets(&entries);
        assert_eq!(ids(&targets), ["thought", "ran"]);
        let next = |open| next_target(&targets, open).map(|m| m.id.as_str());
        assert_eq!(next(None), Some("thought"));
        assert_eq!(next(Some("thought")), Some("ran"));
        assert_eq!(next(Some("ran")), None);
    }

    #[test]
    fn ctrl_o_opens_no_tool_calls_the_message_list_does_not_show() {
        let mut entries = vec![entry("ran", "AGENT", 1)];
        entries.extend((0..SHOWN_ENTRIES - 1).map(|i| entry(&format!("u{i}"), "USER", 0)));
        entries.push(thinking("thought", 0));
        assert_eq!(ids(&details_targets(&entries)), ["thought"]);
        entries.remove(1);
        assert_eq!(ids(&details_targets(&entries)), ["thought", "ran"]);
    }

    #[test]
    fn ctrl_o_opens_one_message_when_the_newest_has_tool_calls() {
        let entries = vec![entry("ran", "AGENT", 1), thinking("both", 2)];
        let targets = details_targets(&entries);
        assert_eq!(ids(&targets), ["both"]);
        assert!(next_target(&targets, Some("both")).is_none());
        let only_thinking = vec![thinking("thought", 0)];
        assert_eq!(ids(&details_targets(&only_thinking)), ["thought"]);
        assert!(details_targets(&[entry("plain", "AGENT", 0)]).is_empty());
    }

    #[test]
    fn copy_takes_the_reply_not_the_line_that_ends_its_turn() {
        let mut end = entry("end", "SYSTEM", 0);
        end.message.content = "Worked 11s · 2 tool calls".into();
        end.message.triggered_by = TURN_END.into();
        let mut reply = entry("r", "AGENT", 0);
        reply.message.content = "Here is the plan.".into();
        let entries = vec![entry("ask", "USER", 0), reply, end];
        assert_eq!(
            last_message_content(&entries).as_deref(),
            Some("Here is the plan.")
        );
    }

    #[test]
    fn finishing_a_commands_name_highlights_it_after_the_list_reorders() {
        let ext = |name: &str| ExtensionCommand {
            name: name.into(),
            description: String::new(),
            argument_hint: None,
        };
        let extensions = [ext("web"), ext("web-search")];
        let names = |rows: &[PopupItem]| rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        // `/we` lists the built-in first; Down highlights `/web`.
        let rows = list_commands("/we", &extensions, &[]);
        assert_eq!(names(&rows), ["/webhooks", "/web", "/web-search"]);
        let mut index = 1;
        assert_eq!(exact_row(&rows, "/we"), None);
        // Typing `b` puts `/web` first; the old index would now be `/web-search`.
        let rows = list_commands("/web", &extensions, &[]);
        assert_eq!(names(&rows), ["/web", "/web-search", "/webhooks"]);
        if let Some(row) = exact_row(&rows, "/web") {
            index = row;
        }
        assert_eq!(rows[index].name, "/web");
    }

    #[test]
    fn the_telemetry_notice_is_recorded_once_a_chat_view_draws_it() {
        let mut notice = NoticeState::None;
        assert!(!notice.drawn());
        notice = NoticeState::Queued;
        assert!(notice.drawn());
        assert_eq!(notice, NoticeState::Recorded);
        assert!(!notice.drawn());
    }

    #[test]
    fn a_message_sent_mid_turn_keeps_the_turns_count() {
        let entries = vec![
            entry("old", "AGENT", 9),
            entry("ask", "USER", 0),
            entry("a1", "AGENT", 4),
            entry("steer", "USER", 0),
            entry("a2", "AGENT", 2),
        ];
        assert_eq!(calls_after(&entries, Some("ask")), 6);
        assert_eq!(calls_after(&entries, None), 2);
    }
}
