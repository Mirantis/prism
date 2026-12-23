//! The events the chat session's loop handles, and the handles that tasks use to
//! send them.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use tokio::sync::{mpsc, oneshot};

use crate::api::{
    ApiClient, ContextBreakdown, ExtensionCommand, Goal, LlmProviderStatus, RuntimeInfo,
    WorkspaceDiff,
};
use crate::images::bitmap::Bitmap;
use crate::panels::PanelMsg;
use crate::protocol::{AttachmentMeta, ContextUsage, TuiMessage};
use crate::term::terminal::TermInput;
use crate::ui::usage_report::UsageRow;
use crate::ws_client::WsEvent;

/// A full-screen panel a command opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelId {
    Schedules,
    Config,
    Webhooks,
    Extensions,
    Feedback,
}

/// The conversation the session opened at launch.
pub struct Opened {
    pub thread_id: String,
    /// A single-thread agent's one conversation, shown with its history.
    pub existing: bool,
    pub context_usage: Option<ContextUsage>,
}

pub enum AppEvent {
    Term(TermInput),
    /// A lone Escape or an unfinished paste waited long enough for the rest of its input.
    FlushInput,
    Ws(WsEvent),
    /// The launch conversation, or `None` when the runtime did not answer yet.
    Opened(Option<Opened>),
    RetryOpen,
    History {
        generation: u64,
        messages: Option<Vec<TuiMessage>>,
    },
    /// A line for the conversation, from this client.
    System(String),
    /// A slash command finished, with its line for the conversation (empty for none).
    CommandDone(String),
    /// Send a message to the agent, as the user.
    SendMessage(String),
    OpenPanel(PanelId),
    /// Open the `/theme` picker in the composer's place.
    OpenThemePicker,
    /// `/clear` started this conversation: show it in place of the current one.
    Cleared(String),
    /// What fills a conversation's context, for `/context`.
    ContextReport {
        thread_id: String,
        breakdown: ContextBreakdown,
    },
    /// What each coding agent runs on and how much of its plan is used, for `/usage`.
    UsageReport(Vec<UsageRow>),
    /// Show or hide the `/diff` panel.
    ToggleDiff,
    /// The uncommitted changes the `/diff` panel shows, or why there are none, as
    /// read for the panel's request `request` in conversation `thread_id`.
    DiffLoaded {
        thread_id: String,
        request: u64,
        diff: Result<WorkspaceDiff, String>,
    },
    /// What the runtime said about itself when this session's conversation opened.
    Runtime(RuntimeInfo),
    /// Whether feedback reaches the Prism team, so `/feedback` can send it.
    FeedbackOffered(bool),
    /// A file in `~/.prism/themes/` was added, changed or removed.
    ThemesChanged,
    /// The commands of the loaded, enabled extensions, read when the command popup opens.
    ExtensionCommands(Vec<ExtensionCommand>),
    /// The extension commands read for a submitted slash draft no command matched, or why they could not be read.
    SlashDiscovered {
        draft: String,
        commands: Result<Vec<ExtensionCommand>, String>,
    },
    /// An upload for the next message ended, with the line that says why it failed.
    Uploaded {
        batch: u64,
        result: Result<AttachmentMeta, String>,
    },
    Shutdown,
    /// A panel request's result, with the id of the panel that sent the request.
    Panel(u64, PanelMsg),
    /// Hand the terminal to a child process; answer once it is free.
    Suspend(oneshot::Sender<()>),
    /// Take the terminal back; answer once the screen is drawn again.
    Resume(oneshot::Sender<()>),
    UpdateHint(String),
    LlmProvider(LlmProviderStatus),
    /// The runtime's product telemetry goes to the Prism team, and no client has shown the notice.
    TelemetryNotice,
    ImageLoaded {
        id: String,
        bitmap: Option<Arc<Bitmap>>,
    },
    SpinnerTick,
    /// What the agent runs on its own, read from the runtime.
    Life(LifeReport),
    /// A generated UI's button press was refused, with why.
    PressFailed {
        ui_id: String,
        error: String,
    },
    /// A question card's answers were posted; `Some` holds why they were not taken.
    CardAnswered {
        card_id: String,
        error: Option<String>,
    },
}

/// Which optional commands the runtime offers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Offered {
    /// The agent keeps one conversation, so `/clear` cannot start another.
    pub single_thread: bool,
    /// Feedback reaches the Prism team, so `/feedback` can send it.
    pub feedback: bool,
}

/// What the agent runs on its own, as the runtime reported it.
#[derive(Clone, Debug, Default)]
pub struct LifeReport {
    /// The agent's name and model as the runtime has them.
    pub name: Option<String>,
    pub model: Option<String>,
    pub schedules: usize,
    /// The conversation's goal, while it works toward it.
    pub goal: Option<Goal>,
}

pub type AppTx = mpsc::UnboundedSender<AppEvent>;

/// What a background task needs to talk to the runtime and back to the session.
#[derive(Clone)]
pub struct Ctx {
    pub api: Arc<ApiClient>,
    pub tx: AppTx,
    /// The terminal is a TTY, so a child process has to be handed it.
    pub interactive: bool,
    /// The id of the open full-screen panel. Each opened panel gets a new one.
    pub open_panel: Arc<AtomicU64>,
}

impl Ctx {
    pub fn send(&self, event: AppEvent) {
        let _ = self.tx.send(event);
    }

    /// Run `f` (a child process that needs the terminal) with the session's own
    /// input and drawing stopped.
    pub async fn suspended<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> T {
        if !self.interactive {
            return tokio::task::spawn_blocking(f)
                .await
                .expect("the child process task panicked");
        }
        let (ack, wait) = oneshot::channel();
        self.send(AppEvent::Suspend(ack));
        let _ = wait.await;
        let result = tokio::task::spawn_blocking(f).await;
        let (ack, wait) = oneshot::channel();
        self.send(AppEvent::Resume(ack));
        let _ = wait.await;
        result.expect("the child process task panicked")
    }
}
