//! The set of Prism Extensions this runtime knows: the installed ones in the data
//! dir and the development ones in the agent's development directory. It owns
//! install, enable, disable and uninstall, and hands out what an enabled extension
//! provides. A change takes effect at once; a call already running finishes on the
//! instance it started on.
//!
//! An extension runs only after the owner enabled it with the hosts and environment
//! variables it declares now; an install is the owner's act and enables it. A
//! development extension is keyed `dev:<id>`, so its enabled state, its store and
//! the names it claims are never an installed extension's.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use indexmap::IndexMap;
use parking_lot::RwLock;
use regex::Regex;
use serde::Serialize;
use serde_json::json;
use tokio::time::Instant;

use super::details::{ExtensionDetails, PageDeclaration, access_fingerprint, read_details};
use super::engine::{self, Instance};
use super::host::{CallScope, commands, embeddings, llm, realtime};
use super::http_host::HostAllowlist;
use super::page_service::FailingPages;
use super::{kv_store, state_store, trigger_service};
use crate::config::{CONFIG, EMBEDDING_PROVIDERS, LLM_PROVIDERS, REALTIME_PROVIDERS};
use crate::db::models::Extension;
use crate::lib::data_dir::resolve_extensions_dir;
use crate::lib::execution_environments::execution_environment::ExecutionFiles;
use crate::lib::execution_environments::get_execution_environment::get_execution_environment;
use crate::lib::log_redaction::err_json;
use crate::lib::telemetry::{agent_props, track_event};
use crate::prompts::task_notification_prompt::render_extension_command;
use crate::services::task_notification_service::TaskNotificationTarget;
use crate::services::web_turn::web_conversation;
use crate::{log_info, log_warn};
use futures::future::BoxFuture;
use std::marker::PhantomData;

/// The largest component install accepts.
pub const MAX_EXTENSION_BYTES: usize = 64 * 1024 * 1024;

/// The key prefix of a development extension.
pub const DEVELOPMENT_PREFIX: &str = "dev:";

/// The least time between two stats of the development directory for page reads.
/// Under the Docker environment a stat is one `docker exec`, and every visible page
/// with a refresh interval reads the registry at that interval.
pub(super) const DEV_DIR_STAT_INTERVAL: Duration = Duration::from_secs(2);

/// Why an enabled extension does not run.
const ACCESS_CHANGED: &str =
    "The access it declares changed since it was enabled. Enable it again to allow it.";

/// The built-in command names of the web UI and the terminal UI. An extension
/// command with one of these names is not added.
pub const RESERVED_COMMANDS: &[&str] = &[
    "agent-guide",
    "attach",
    "compact",
    "config",
    "copy",
    "detach",
    "exit",
    "extensions",
    "goal",
    "heartbeat",
    "heartbeat-model",
    "help",
    "model",
    "model-mode",
    "plugins",
    "rename",
    "save",
    "skills",
    "task-model",
    "tasks",
    "update",
    "webhooks",
];

static COMMAND_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{0,31}$").unwrap());
static PROVIDER_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9-]{0,63}$").unwrap());

pub static EXTENSION_SERVICE: LazyLock<ExtensionService> = LazyLock::new(ExtensionService::new);

/// A running extension and what it declared when it loaded.
pub struct LoadedExtension {
    pub details: Arc<ExtensionDetails>,
    pre: engine::Prepared,
    scope: CallScope,
    pub commands: Vec<commands::Command>,
    pub llm_providers: Vec<llm::Provider>,
    pub embedding_providers: Vec<embeddings::Provider>,
    pub realtime_providers: Vec<realtime::Provider>,
    /// The pages whose last read failed. A new version or a new install starts with none.
    pub failing_pages: FailingPages,
}

impl LoadedExtension {
    /// A fresh instance for one call.
    pub async fn instantiate(&self) -> anyhow::Result<Instance> {
        engine::instantiate(&self.pre, self.scope.clone()).await
    }

    /// The registry key: the details' id, with `dev:` before it for a development
    /// extension.
    pub fn key(&self) -> &str {
        &self.scope.extension_id
    }

    /// Runs `call` on a fresh instance within the call deadline, with
    /// `conversation` as the call's conversation. A trap or the deadline is
    /// reported as the extension's failure, and the text says what happened.
    pub async fn run<'c, T>(
        &self,
        conversation: Option<TaskNotificationTarget>,
        // The second argument bounds `'a` by `'c`, so `call` may borrow what the
        // caller holds for `'c`.
        call: impl for<'a> FnOnce(
            &'a mut Instance,
            PhantomData<&'a &'c ()>,
        ) -> BoxFuture<'a, wasmtime::Result<T>>,
    ) -> Result<T, String> {
        self.run_unreported(conversation, call)
            .await
            .map_err(|failure| {
                if let Some(kind) = failure.kind {
                    report_failure(&self.details, kind);
                }
                failure.text
            })
    }

    /// Runs `call` as [`run`](Self::run) does. The caller reports a trap or the deadline.
    pub async fn run_unreported<'c, T>(
        &self,
        conversation: Option<TaskNotificationTarget>,
        call: impl for<'a> FnOnce(
            &'a mut Instance,
            PhantomData<&'a &'c ()>,
        ) -> BoxFuture<'a, wasmtime::Result<T>>,
    ) -> Result<T, CallFailure> {
        let mut instance = self.instantiate().await.map_err(|err| CallFailure {
            kind: None,
            text: format!("{err:#}"),
        })?;
        if let Some(target) = conversation {
            instance.store.data_mut().set_conversation(target);
        }
        let result = engine::within(engine::CALL_DEADLINE, call(&mut instance, PhantomData)).await;
        result.map_err(|err| CallFailure {
            kind: Some(engine::failure_kind(&err)),
            text: instance.describe(err).to_string(),
        })
    }
}

/// A call on a fresh instance that failed.
pub struct CallFailure {
    /// `trap` or `timeout` once the instance started, `None` when it could not start.
    pub kind: Option<&'static str>,
    /// What happened, for the user.
    pub text: String,
}

#[derive(Clone)]
enum Origin {
    Installed,
    Development { path: String },
}

#[derive(Clone)]
struct Slot {
    /// The details' id, with `dev:` before it for a development extension.
    id: String,
    details: Option<Arc<ExtensionDetails>>,
    origin: Origin,
    bytes: Arc<Vec<u8>>,
    /// `None` while disabled: a disabled extension runs no code.
    loaded: Option<Result<Arc<LoadedExtension>, String>>,
}

#[derive(Default, Clone)]
struct Registry {
    installed: BTreeMap<String, Slot>,
    /// By `dev:<id>`.
    development: BTreeMap<String, Slot>,
    /// Enabled state, approved access and install time, by key.
    rows: HashMap<String, Extension>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Approval {
    Enabled,
    Disabled,
    /// Enabled, but for other access than it declares now.
    AccessChanged,
}

/// Whether `row` enables an extension with `details`. No row is disabled.
fn approval(row: Option<&Extension>, details: &ExtensionDetails) -> Approval {
    let Some(row) = row.filter(|row| row.enabled) else {
        return Approval::Disabled;
    };
    if row.approved_access.as_deref() == Some(access_fingerprint(details).as_str()) {
        Approval::Enabled
    } else {
        Approval::AccessChanged
    }
}

impl Registry {
    fn approval(&self, slot: &Slot) -> Approval {
        match &slot.details {
            Some(details) => approval(self.rows.get(&slot.id), details),
            None => Approval::Disabled,
        }
    }

    /// The installed extensions in the order they were first installed, then the
    /// development ones, which is the order they claim names in. An extension keeps a
    /// name until it stops providing it.
    fn effective(&self) -> Vec<&Slot> {
        let mut installed: Vec<&Slot> = self.installed.values().collect();
        installed.sort_by_key(|slot| {
            let installed_at = self.rows.get(&slot.id).and_then(|row| row.installed_at);
            (installed_at.is_none(), installed_at, slot.id.clone())
        });
        installed
            .into_iter()
            .chain(self.development.values())
            .collect()
    }

    /// Each provider the configuration selects, with the extension that serves it.
    fn selections(&self) -> Vec<Selection> {
        let offers = offers(&self.loaded());
        let mut selections = Vec::new();
        if let Some(name) = CONFIG.llm_provider_extension.as_deref() {
            let holder = holder_of(&offers.llm, name);
            selections.push(Selection::new("LLM", "LLM_PROVIDER", name, holder));
        }
        if let Some(name) = CONFIG.embedding_provider_extension.as_deref() {
            let holder = holder_of(&offers.embeddings, name);
            selections.push(Selection::new(
                "embedding",
                "EMBEDDING_PROVIDER",
                name,
                holder,
            ));
        }
        if let Some(name) = CONFIG.realtime_provider_extension.as_deref() {
            let holder = holder_of(&offers.realtime, name);
            selections.push(Selection::new(
                "realtime",
                "REALTIME_PROVIDER",
                name,
                holder,
            ));
        }
        selections
    }

    fn find(&self, id: &str) -> Option<&Slot> {
        self.installed.get(id).or_else(|| self.development.get(id))
    }

    fn loaded(&self) -> Vec<Arc<LoadedExtension>> {
        self.effective()
            .into_iter()
            .filter(|slot| self.approval(slot) == Approval::Enabled)
            .filter_map(|slot| slot.loaded.as_ref()?.as_ref().ok().cloned())
            .collect()
    }
}

/// A provider the configuration selects, and the extension that serves it.
struct Selection {
    kind: &'static str,
    variable: &'static str,
    name: String,
    holder: Option<String>,
}

impl Selection {
    fn new(kind: &'static str, variable: &'static str, name: &str, holder: Option<String>) -> Self {
        Self {
            kind,
            variable,
            name: name.to_string(),
            holder,
        }
    }
}

fn holder_of<T>(
    offered: &BTreeMap<String, (Arc<LoadedExtension>, T)>,
    name: &str,
) -> Option<String> {
    offered
        .get(name)
        .map(|(extension, _)| extension.scope.extension_id.clone())
}

/// Refuses a change after which a selected provider is no longer served by the
/// extension that serves it now: a disable, an uninstall, an update that drops it,
/// or another extension that would take its name.
fn refuse_if_selection_moves(before: &Registry, after: &Registry) -> Result<(), ChangeError> {
    for (was, now) in before.selections().into_iter().zip(after.selections()) {
        let Some(holder) = &was.holder else {
            continue;
        };
        if now.holder.as_ref() == Some(holder) {
            continue;
        }
        return Err(ChangeError::Conflict(format!(
            "`{holder}` provides the {} provider `{}`, which {} selects, and this change would stop that. Change {} first.",
            was.kind, was.name, was.variable, was.variable
        )));
    }
    Ok(())
}

/// The row a change writes, before it is written: enabled when `access` is set.
fn planned_row(
    existing: Option<&Extension>,
    id: &str,
    access: Option<String>,
    install: bool,
) -> Extension {
    let now = Utc::now();
    let installed_at = existing.and_then(|row| row.installed_at);
    Extension {
        id: id.to_string(),
        enabled: access.is_some(),
        approved_access: access,
        installed_at: if install {
            installed_at.or(Some(now))
        } else {
            installed_at
        },
        updated_at: now,
    }
}

/// What the runtime offers from the loaded extensions after name clashes, and why
/// an extension's command or provider was left out.
#[derive(Default)]
struct Offers {
    commands: BTreeMap<String, (Arc<LoadedExtension>, commands::Command)>,
    llm: BTreeMap<String, (Arc<LoadedExtension>, llm::Provider)>,
    embeddings: BTreeMap<String, (Arc<LoadedExtension>, embeddings::Provider)>,
    realtime: BTreeMap<String, (Arc<LoadedExtension>, realtime::Provider)>,
    notes: HashMap<String, Vec<String>>,
}

fn offers(loaded: &[Arc<LoadedExtension>]) -> Offers {
    let mut offers = Offers::default();
    let built_in_llm: HashSet<&str> = LLM_PROVIDERS.iter().map(|p| p.as_str()).collect();
    let built_in_embeddings: HashSet<&str> =
        EMBEDDING_PROVIDERS.iter().map(|p| p.as_str()).collect();
    let built_in_realtime: HashSet<&str> = REALTIME_PROVIDERS.iter().map(|p| p.as_str()).collect();
    let reserved_commands: HashSet<&str> = RESERVED_COMMANDS.iter().copied().collect();
    for extension in loaded {
        let mut notes = Vec::new();
        for command in &extension.commands {
            let rules = NameRules::new("command", &COMMAND_NAME, &reserved_commands);
            notes.extend(claim(
                &mut offers.commands,
                extension,
                &command.name,
                command,
                rules,
            ));
        }
        for provider in &extension.llm_providers {
            let rules = NameRules::new("LLM provider", &PROVIDER_NAME, &built_in_llm);
            notes.extend(claim(
                &mut offers.llm,
                extension,
                &provider.name,
                provider,
                rules,
            ));
        }
        for provider in &extension.embedding_providers {
            let rules = NameRules::new("embedding provider", &PROVIDER_NAME, &built_in_embeddings);
            notes.extend(claim(
                &mut offers.embeddings,
                extension,
                &provider.name,
                provider,
                rules,
            ));
        }
        for provider in &extension.realtime_providers {
            let rules = NameRules::new("realtime provider", &PROVIDER_NAME, &built_in_realtime);
            notes.extend(claim(
                &mut offers.realtime,
                extension,
                &provider.name,
                provider,
                rules,
            ));
        }
        if !notes.is_empty() {
            offers
                .notes
                .insert(extension.scope.extension_id.clone(), notes);
        }
    }
    offers
}

/// What a name of one kind must be, and the names the runtime keeps for itself.
struct NameRules<'a> {
    kind: &'static str,
    pattern: &'a Regex,
    built_in: &'a HashSet<&'a str>,
}

impl<'a> NameRules<'a> {
    fn new(kind: &'static str, pattern: &'a Regex, built_in: &'a HashSet<&'a str>) -> Self {
        Self {
            kind,
            pattern,
            built_in,
        }
    }
}

/// Offers `item` under `name` unless a rule leaves it out, and says why it was left out.
fn claim<T: Clone>(
    offered: &mut BTreeMap<String, (Arc<LoadedExtension>, T)>,
    extension: &Arc<LoadedExtension>,
    name: &str,
    item: &T,
    rules: NameRules<'_>,
) -> Option<String> {
    let kind = rules.kind;
    if !rules.pattern.is_match(name) {
        return Some(format!("{kind} `{name}` is not a valid name"));
    }
    if rules.built_in.contains(name) {
        return Some(format!("{kind} `{name}` is built in"));
    }
    if let Some((other, _)) = offered.get(name) {
        return Some(format!(
            "{kind} `{name}` is already provided by {}",
            other.scope.extension_id
        ));
    }
    offered.insert(name.to_string(), (extension.clone(), item.clone()));
    None
}

/// One extension as `GET /agents/extensions` lists it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionSummary {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub author: Option<String>,
    pub license: Option<String>,
    pub source: Option<String>,
    pub description: Option<String>,
    pub interface_version: Option<String>,
    pub hosts: Vec<String>,
    pub env: Vec<EnvStatus>,
    /// The hosts and environment variables as one string, which an enable sends
    /// back to approve what the owner saw.
    pub access: String,
    pub enabled: bool,
    pub development: bool,
    pub status: ExtensionStatus,
    pub error: Option<String>,
    pub commands: Vec<CommandSummary>,
    pub llm_providers: Vec<ProviderSummary>,
    pub embedding_providers: Vec<ProviderSummary>,
    pub realtime_providers: Vec<ProviderSummary>,
    /// The tools, as `ext__<id>__<name>` names them to the model.
    pub tools: Vec<ToolSummary>,
    pub triggers: Vec<TriggerSummary>,
    /// The pages the web UI lists in its sidebar.
    pub pages: Vec<PageDeclaration>,
    /// Calls the agent's model.
    pub model: bool,
    /// Sees every tool call and may refuse it.
    pub tool_policy: bool,
    /// Sees every tool result and may replace its text.
    pub result_filter: bool,
    pub worker: bool,
    /// The hooks Prism calls, by name.
    pub hooks: Vec<String>,
    /// The section the extension adds to the system prompt.
    pub prompt: Option<String>,
    #[serde(with = "crate::support::serde_iso::option")]
    pub installed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ToolSummary {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriggerSummary {
    pub name: String,
    pub description: String,
    /// Seconds between polls; `None` for a webhook trigger.
    pub interval_seconds: Option<u64>,
    /// The path of a webhook trigger on the webhook listener.
    pub webhook_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnvStatus {
    pub name: String,
    pub set: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ExtensionStatus {
    Loaded,
    Disabled,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandSummary {
    pub name: String,
    pub description: String,
    pub argument_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderSummary {
    pub name: String,
    pub models: Vec<String>,
    pub selected: bool,
}

/// One command of `GET /agents/extensions/commands`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfferedCommand {
    pub name: String,
    pub description: String,
    pub argument_hint: Option<String>,
    pub extension_id: String,
}

/// Why a change to the set of extensions was refused.
#[derive(Debug)]
pub enum ChangeError {
    /// The file is not an extension this runtime can run.
    Invalid(String),
    NotFound(String),
    /// The change conflicts with the configuration or the development directory.
    Conflict(String),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for ChangeError {
    fn from(err: anyhow::Error) -> Self {
        ChangeError::Failed(err)
    }
}

/// The longest request a command may return for the agent.
pub const MAX_COMMAND_PROMPT_CHARS: usize = 20_000;

/// What running a command produced.
pub enum CommandRun {
    Reply(String),
    /// A request for the agent, rendered as the runtime's notification.
    Prompt(String),
}

#[derive(Debug)]
pub enum CommandError {
    NotFound(String),
    /// The extension reported an error or failed; the text is for the user.
    Failed(String),
}

pub struct ExtensionService {
    registry: RwLock<Registry>,
    workers: tokio::sync::Mutex<super::worker::Workers>,
    /// Serializes changes, so two of them never build on the same old state.
    changes: tokio::sync::Mutex<()>,
    /// The size and mtime each development file had when it was last loaded.
    dev_files: parking_lot::Mutex<HashMap<String, (u64, f64)>>,
    /// The development directory's mtime at the last scan.
    dev_dir_mtime: parking_lot::Mutex<Option<f64>>,
    /// When the development directory was last stated.
    dev_dir_stated: parking_lot::Mutex<Option<Instant>>,
}

impl ExtensionService {
    fn new() -> Self {
        Self {
            registry: RwLock::new(Registry::default()),
            workers: Default::default(),
            changes: tokio::sync::Mutex::new(()),
            dev_files: parking_lot::Mutex::new(HashMap::new()),
            dev_dir_mtime: parking_lot::Mutex::new(None),
            dev_dir_stated: parking_lot::Mutex::new(None),
        }
    }

    /// Loads the installed extensions and the development directory. Runs once at
    /// boot, before the first turn.
    pub async fn start(&self) -> anyhow::Result<()> {
        let rows = state_store::all().await?;
        self.registry.write().rows = rows.into_iter().map(|row| (row.id.clone(), row)).collect();
        let dir = resolve_extensions_dir();
        tokio::fs::create_dir_all(&dir).await?;
        let mut entries = tokio::fs::read_dir(&dir).await?;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            let Some(stem) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            if path.extension().and_then(|e| e.to_str()) != Some("wasm") {
                continue;
            }
            let bytes = tokio::fs::read(&path).await?;
            let row = self.registry.read().rows.get(&stem).cloned();
            let slot = load_slot(stem.clone(), bytes, Origin::Installed, |details| {
                approval(row.as_ref(), details) == Approval::Enabled
            })
            .await;
            self.registry.write().installed.insert(stem, slot);
        }
        self.refresh().await;
        self.sync_workers().await;
        let loaded = self.registry.read().loaded().len();
        log_info!("[Extensions] {loaded} extension(s) loaded");
        Ok(())
    }

    /// Loads the changes in the development directory. A read of the registry
    /// that has to see them calls it first, and a turn starts it without waiting. It
    /// stats the directory only, unless the directory's mtime moved since the last
    /// scan, which adding, moving or removing a file does.
    pub async fn refresh(&self) {
        self.load_development_changes(false).await;
    }

    /// `refresh` for a page read: a call within `DEV_DIR_STAT_INTERVAL` of the last
    /// stat does nothing.
    pub async fn refresh_throttled(&self) {
        self.load_development_changes(true).await;
    }

    async fn load_development_changes(&self, throttled: bool) {
        // A change in progress, such as an install that is compiling, is not waited
        // for: the next read scans.
        let Ok(_change) = self.changes.try_lock() else {
            return;
        };
        {
            let mut stated = self.dev_dir_stated.lock();
            if throttled && stated.is_some_and(|at| at.elapsed() < DEV_DIR_STAT_INTERVAL) {
                return;
            }
            *stated = Some(Instant::now());
        }
        let environment = get_execution_environment();
        let dir = environment.paths().extensions_dev_dir;
        let files = environment.files();
        let mtime = match files.stat(&dir).await {
            Ok(stat) => Some(stat.mtime_ms),
            Err(_) => {
                let _ = files.mkdir(&dir).await;
                None
            }
        };
        {
            let mut seen = self.dev_dir_mtime.lock();
            if mtime.is_some() && *seen == mtime {
                return;
            }
            *seen = mtime;
        }
        self.scan_development(&dir, files.as_ref()).await;
        self.sync_workers().await;
    }

    async fn sync_workers(&self) {
        self.workers
            .lock()
            .await
            .sync(self.enabled_extensions())
            .await;
    }

    pub async fn shutdown(&self) {
        self.workers.lock().await.shutdown().await;
    }

    pub fn summaries(&self) -> Vec<ExtensionSummary> {
        let registry = self.registry.read();
        let offers = offers(&registry.loaded());
        registry
            .effective()
            .into_iter()
            .map(|slot| summarize(slot, &registry, &offers))
            .collect()
    }

    pub fn summary(&self, id: &str) -> Option<ExtensionSummary> {
        self.summaries()
            .into_iter()
            .find(|summary| summary.id == id)
    }

    /// Installs or updates the extension in `bytes`. The file is checked, compiled
    /// and asked what it provides before anything is written.
    pub async fn install(&self, bytes: Vec<u8>) -> Result<ExtensionSummary, ChangeError> {
        if bytes.len() > MAX_EXTENSION_BYTES {
            return Err(ChangeError::Invalid(too_large()));
        }
        let details =
            read_details(&bytes).map_err(|err| ChangeError::Invalid(format!("{err:#}")))?;
        let _change = self.changes.lock().await;
        let slot = load_slot(details.id.clone(), bytes, Origin::Installed, |_| true).await;
        if let Some(Err(reason)) = &slot.loaded {
            return Err(ChangeError::Invalid(reason.clone()));
        }
        {
            let before = self.registry.read();
            let mut after = before.clone();
            let row = planned_row(
                before.rows.get(&details.id),
                &details.id,
                Some(access_fingerprint(&details)),
                true,
            );
            after.rows.insert(details.id.clone(), row);
            after.installed.insert(details.id.clone(), slot.clone());
            refuse_if_selection_moves(&before, &after)?;
        }
        let dir = resolve_extensions_dir();
        tokio::fs::create_dir_all(&dir)
            .await
            .map_err(anyhow::Error::from)?;
        let path = format!("{dir}/{}.wasm", details.id);
        let temp = format!("{path}.tmp");
        tokio::fs::write(&temp, slot.bytes.as_slice())
            .await
            .map_err(anyhow::Error::from)?;
        tokio::fs::rename(&temp, &path)
            .await
            .map_err(anyhow::Error::from)?;
        let row = state_store::record_install(&details.id, access_fingerprint(&details)).await?;
        {
            let mut registry = self.registry.write();
            registry.rows.insert(row.id.clone(), row);
            registry.installed.insert(details.id.clone(), slot);
        }
        self.sync_workers().await;
        let mut props = extension_props(&details);
        props.insert("extension.development".into(), "false".into());
        track_event(
            "extension installed",
            Some(&CONFIG.owner_user_id()),
            Some(props),
        );
        log_info!("[Extensions] installed {} {}", details.id, details.version);
        Ok(self
            .summary(&details.id)
            .expect("an installed extension is listed"))
    }

    /// Enables the extension and approves `seen_access`: the `access` of the summary
    /// the owner saw. Refused when the extension declares other access now.
    pub async fn enable(
        &self,
        id: &str,
        seen_access: &str,
    ) -> Result<ExtensionSummary, ChangeError> {
        self.set_enabled(id, Some(seen_access)).await
    }

    pub async fn disable(&self, id: &str) -> Result<ExtensionSummary, ChangeError> {
        self.set_enabled(id, None).await
    }

    /// Enables the extension when `seen_access` is set, else disables it.
    async fn set_enabled(
        &self,
        id: &str,
        seen_access: Option<&str>,
    ) -> Result<ExtensionSummary, ChangeError> {
        let enabled = seen_access.is_some();
        let _change = self.changes.lock().await;
        let Some(slot) = self.registry.read().find(id).cloned() else {
            return Err(ChangeError::NotFound(format!(
                "No extension with id `{id}`."
            )));
        };
        let access = seen_access.map(|_| {
            slot.details
                .as_deref()
                .map(access_fingerprint)
                .unwrap_or_default()
        });
        if access.as_deref() != seen_access {
            return Err(ChangeError::Conflict(
                "The access the extension declares changed. Review it and enable it again.".into(),
            ));
        }
        let reloaded = load_slot(
            slot.id.clone(),
            slot.bytes.to_vec(),
            slot.origin.clone(),
            |_| enabled,
        )
        .await;
        {
            let before = self.registry.read();
            let mut after = before.clone();
            let row = planned_row(before.rows.get(id), id, access.clone(), false);
            after.rows.insert(id.to_string(), row);
            match reloaded.origin {
                Origin::Installed => after.installed.insert(id.to_string(), reloaded.clone()),
                Origin::Development { .. } => {
                    after.development.insert(id.to_string(), reloaded.clone())
                }
            };
            refuse_if_selection_moves(&before, &after)?;
        }
        let row = state_store::set_enabled(id, access).await?;
        {
            let mut registry = self.registry.write();
            registry.rows.insert(row.id.clone(), row);
            match reloaded.origin {
                Origin::Installed => registry.installed.insert(id.to_string(), reloaded),
                Origin::Development { .. } => registry.development.insert(id.to_string(), reloaded),
            };
        }
        self.sync_workers().await;
        Ok(self.summary(id).expect("the extension is listed"))
    }

    pub async fn uninstall(&self, id: &str) -> Result<(), ChangeError> {
        let _change = self.changes.lock().await;
        let Some(slot) = self.registry.read().find(id).cloned() else {
            return Err(ChangeError::NotFound(format!(
                "No extension with id `{id}`."
            )));
        };
        if let Origin::Development { path } = &slot.origin {
            return Err(ChangeError::Conflict(format!(
                "`{id}` is a development extension; remove {path} to unload it."
            )));
        }
        {
            let before = self.registry.read();
            let mut after = before.clone();
            after.rows.remove(id);
            after.installed.remove(id);
            refuse_if_selection_moves(&before, &after)?;
        }
        let path = format!("{}/{id}.wasm", resolve_extensions_dir());
        match tokio::fs::remove_file(&path).await {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                return Err(anyhow::Error::from(err).into());
            }
            _ => {}
        }
        state_store::remove(id).await?;
        {
            let mut registry = self.registry.write();
            registry.rows.remove(id);
            registry.installed.remove(id);
        }
        self.sync_workers().await;
        kv_store::clear(id).await?;
        trigger_service::forget(id).await?;
        let props = slot
            .details
            .as_deref()
            .map(extension_props)
            .unwrap_or_default();
        track_event(
            "extension uninstalled",
            Some(&CONFIG.owner_user_id()),
            Some(props),
        );
        log_info!("[Extensions] uninstalled {id}");
        Ok(())
    }

    pub fn commands(&self) -> Vec<OfferedCommand> {
        let offers = offers(&self.registry.read().loaded());
        offers
            .commands
            .into_iter()
            .map(|(name, (extension, command))| OfferedCommand {
                name,
                description: command.description,
                argument_hint: command.argument_hint,
                extension_id: extension.scope.extension_id.clone(),
            })
            .collect()
    }

    pub async fn run_command(
        &self,
        name: &str,
        arguments: &str,
        conversation_id: &str,
    ) -> Result<CommandRun, CommandError> {
        let started = std::time::Instant::now();
        let found = offers(&self.registry.read().loaded()).commands.remove(name);
        let Some((extension, _)) = found else {
            return Err(CommandError::NotFound(format!(
                "No extension command named /{name}."
            )));
        };
        let invocation = commands::Invocation {
            name: name.to_string(),
            arguments: arguments.trim().to_string(),
            conversation_id: conversation_id.to_string(),
        };
        let result = call_command(&extension, &invocation)
            .await
            .and_then(|run| match run {
                CommandRun::Prompt(request) if request.chars().count() > MAX_COMMAND_PROMPT_CHARS => {
                    Err(format!(
                        "/{name} returned a request longer than {MAX_COMMAND_PROMPT_CHARS} characters."
                    ))
                }
                CommandRun::Prompt(request) => {
                    let command_line = format!("/{name} {}", invocation.arguments);
                    Ok(CommandRun::Prompt(render_extension_command(
                        &extension.scope.extension_id,
                        command_line.trim_end(),
                        &request,
                    )))
                }
                reply => Ok(reply),
            });
        let status = match &result {
            Ok(_) => "success",
            Err(_) => "error",
        };
        let mut props = extension_props(&extension.details);
        props.insert("command.status".into(), status.into());
        props.insert(
            "command.elapsed_ms".into(),
            started.elapsed().as_millis().to_string(),
        );
        track_event(
            "extension command run",
            Some(&CONFIG.owner_user_id()),
            Some(props),
        );
        result.map_err(CommandError::Failed)
    }

    /// The enabled, loaded extensions in the order they claim names.
    pub fn enabled_extensions(&self) -> Vec<Arc<LoadedExtension>> {
        self.registry.read().loaded()
    }

    /// The loaded extension that provides the LLM provider `name`.
    pub fn llm_provider(&self, name: &str) -> Option<(Arc<LoadedExtension>, llm::Provider)> {
        offers(&self.registry.read().loaded()).llm.remove(name)
    }

    /// The loaded extension that provides the realtime provider `name`.
    pub fn realtime_provider(
        &self,
        name: &str,
    ) -> Option<(Arc<LoadedExtension>, realtime::Provider)> {
        offers(&self.registry.read().loaded()).realtime.remove(name)
    }

    /// The loaded extension that provides the embedding provider `name`.
    pub fn embedding_provider(
        &self,
        name: &str,
    ) -> Option<(Arc<LoadedExtension>, embeddings::Provider)> {
        offers(&self.registry.read().loaded())
            .embeddings
            .remove(name)
    }

    /// Loads new and changed `.wasm` files of the development directory and unloads
    /// the ones that are gone. The caller holds the change lock.
    async fn scan_development(&self, dir: &str, files: &dyn ExecutionFiles) {
        let entries = files.read_dir(dir).await.unwrap_or_default();
        let mut present: HashMap<String, (u64, f64)> = HashMap::new();
        for entry in entries
            .into_iter()
            .filter(|e| e.is_file && e.name.ends_with(".wasm"))
        {
            let path = format!("{dir}/{}", entry.name);
            if let Ok(stat) = files.stat(&path).await {
                present.insert(path, (stat.size, stat.mtime_ms));
            }
        }
        let changed: Vec<String> = {
            let known = self.dev_files.lock();
            present
                .iter()
                .filter(|(path, seen)| known.get(*path) != Some(seen))
                .map(|(p, _)| p.clone())
                .collect()
        };
        let removed: Vec<String> = {
            let known = self.dev_files.lock();
            known
                .keys()
                .filter(|path| !present.contains_key(*path))
                .cloned()
                .collect()
        };
        for path in removed {
            self.dev_files.lock().remove(&path);
            let mut registry = self.registry.write();
            registry.development.retain(
                |_, slot| !matches!(&slot.origin, Origin::Development { path: p } if *p == path),
            );
            log_info!("[Extensions] unloaded the development extension {path}");
        }
        for path in changed {
            // Checked before the read: the agent's own commands write this directory.
            if present[&path].0 > MAX_EXTENSION_BYTES as u64 {
                self.dev_files.lock().insert(path.clone(), present[&path]);
                let key = format!("{DEVELOPMENT_PREFIX}{}", file_stem(&path));
                let slot = Slot {
                    id: key.clone(),
                    details: None,
                    origin: Origin::Development { path: path.clone() },
                    bytes: Arc::new(Vec::new()),
                    loaded: Some(Err(too_large())),
                };
                let mut registry = self.registry.write();
                registry.development.retain(
                    |_, other| !matches!(&other.origin, Origin::Development { path: p } if *p == path),
                );
                registry.development.insert(key, slot);
                continue;
            }
            let Ok(bytes) = files.read_bytes(&path).await else {
                continue;
            };
            self.dev_files.lock().insert(path.clone(), present[&path]);
            let id = read_details(&bytes)
                .map(|details| details.id)
                .unwrap_or_else(|_| file_stem(&path));
            let key = format!("{DEVELOPMENT_PREFIX}{id}");
            let row = self.registry.read().rows.get(&key).cloned();
            let slot = load_slot(
                key.clone(),
                bytes,
                Origin::Development { path: path.clone() },
                |details| approval(row.as_ref(), details) == Approval::Enabled,
            )
            .await;
            let mut registry = self.registry.write();
            registry.development.retain(
                |_, other| !matches!(&other.origin, Origin::Development { path: p } if *p == path),
            );
            registry.development.insert(key.clone(), slot);
            log_info!("[Extensions] loaded the development extension {key} from {path}");
        }
    }
}

fn too_large() -> String {
    format!(
        "the file is larger than {} MiB",
        MAX_EXTENSION_BYTES / 1024 / 1024
    )
}

fn file_stem(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_string()
}

async fn call_command(
    extension: &LoadedExtension,
    invocation: &commands::Invocation,
) -> Result<CommandRun, String> {
    let conversation = web_conversation(&invocation.conversation_id);
    let result = extension
        .run(Some(conversation), |instance, _| {
            Box::pin(
                instance
                    .bindings
                    .prism_extension_commands()
                    .call_run(&mut instance.store, invocation),
            )
        })
        .await?;
    match result {
        Ok(commands::Outcome::Reply(text)) => Ok(CommandRun::Reply(text)),
        Ok(commands::Outcome::Prompt(text)) => Ok(CommandRun::Prompt(text)),
        Err(err) => Err(err.message),
    }
}

/// Reads, compiles and declares the extension keyed `key`. One that `enabled`
/// refuses is not run.
async fn load_slot(
    key: String,
    bytes: Vec<u8>,
    origin: Origin,
    enabled: impl FnOnce(&ExtensionDetails) -> bool,
) -> Slot {
    let details = read_details(&bytes).map(Arc::new);
    let bytes = Arc::new(bytes);
    let loaded = match &details {
        Err(err) => Some(Err(format!("{err:#}"))),
        Ok(details) if !enabled(details) => None,
        Ok(details) => Some(
            load(&key, details.clone(), bytes.to_vec())
                .await
                .map_err(|err| {
                    log_warn!(
                        json!({ "err": err_json(&err) }),
                        "[Extensions] {} did not load",
                        details.id
                    );
                    report_failure(details, "load");
                    format!("{err:#}")
                }),
        ),
    };
    Slot {
        id: key,
        details: details.ok(),
        origin,
        bytes,
        loaded,
    }
}

async fn load(
    key: &str,
    details: Arc<ExtensionDetails>,
    bytes: Vec<u8>,
) -> anyhow::Result<Arc<LoadedExtension>> {
    let pre = engine::compile(bytes).await?;
    pre.check_exports(&details)?;
    let env: Vec<(String, String)> = details
        .env
        .iter()
        .filter_map(|name| std::env::var(name).ok().map(|value| (name.clone(), value)))
        .collect();
    let scope = CallScope {
        extension_id: key.to_string(),
        allowlist: Arc::new(HostAllowlist::resolve(&details.hosts, &env)),
        env: Arc::new(env),
        model: details.model,
        pages: Arc::new(details.pages.iter().map(|page| page.name.clone()).collect()),
    };
    let mut instance = engine::instantiate(&pre, scope.clone()).await?;
    let declared = engine::within(engine::CALL_DEADLINE, declare(&mut instance))
        .await
        .map_err(|err| instance.describe(err))?;
    Ok(Arc::new(LoadedExtension {
        details,
        pre,
        scope,
        commands: declared.commands,
        llm_providers: declared.llm,
        embedding_providers: declared.embeddings,
        realtime_providers: declared.realtime,
        failing_pages: FailingPages::default(),
    }))
}

/// What an extension says it provides when it loads.
struct Declared {
    commands: Vec<commands::Command>,
    llm: Vec<llm::Provider>,
    embeddings: Vec<embeddings::Provider>,
    realtime: Vec<realtime::Provider>,
}

async fn declare(instance: &mut Instance) -> wasmtime::Result<Declared> {
    let commands = instance
        .bindings
        .prism_extension_commands()
        .call_list(&mut instance.store)
        .await?;
    instance.refuel()?;
    let llm = instance
        .bindings
        .prism_extension_llm()
        .call_providers(&mut instance.store)
        .await?;
    instance.refuel()?;
    let embeddings = instance
        .bindings
        .prism_extension_embeddings()
        .call_providers(&mut instance.store)
        .await?;
    instance.refuel()?;
    let realtime = instance
        .bindings
        .prism_extension_realtime()
        .call_providers(&mut instance.store)
        .await?;
    Ok(Declared {
        commands,
        llm,
        embeddings,
        realtime,
    })
}

fn summarize(slot: &Slot, registry: &Registry, offers: &Offers) -> ExtensionSummary {
    let approval = registry.approval(slot);
    let enabled = approval == Approval::Enabled;
    let details = slot.details.as_deref();
    let (status, mut error) = match (&slot.loaded, approval) {
        (Some(Err(reason)), _) => (ExtensionStatus::Failed, Some(reason.clone())),
        (_, Approval::AccessChanged) => (ExtensionStatus::Disabled, Some(ACCESS_CHANGED.into())),
        (Some(Ok(_)), Approval::Enabled) => (ExtensionStatus::Loaded, None),
        _ => (ExtensionStatus::Disabled, None),
    };
    if status == ExtensionStatus::Loaded
        && let Some(notes) = offers.notes.get(&slot.id)
    {
        error = Some(notes.join("; "));
    }
    let selected_llm = CONFIG.llm_provider_extension.as_deref();
    let selected_embedding = CONFIG.embedding_provider_extension.as_deref();
    let selected_realtime = CONFIG.realtime_provider_extension.as_deref();
    ExtensionSummary {
        id: slot.id.clone(),
        name: details
            .map(|d| d.name.clone())
            .unwrap_or_else(|| slot.id.clone()),
        version: details.map(|d| d.version.clone()),
        author: details.map(|d| d.author.clone()),
        license: details.map(|d| d.license.clone()),
        source: details
            .and_then(|d| d.source.clone())
            .filter(|s| !s.is_empty()),
        description: details
            .and_then(|d| d.description.clone())
            .filter(|s| !s.is_empty()),
        interface_version: details.map(|d| d.interface.clone()),
        hosts: details.map(|d| d.hosts.clone()).unwrap_or_default(),
        access: details.map(access_fingerprint).unwrap_or_default(),
        env: details
            .map(|d| {
                d.env
                    .iter()
                    .map(|name| EnvStatus {
                        name: name.clone(),
                        set: std::env::var(name).is_ok_and(|v| !v.is_empty()),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        enabled,
        development: matches!(slot.origin, Origin::Development { .. }),
        status,
        error,
        commands: offered_by(&offers.commands, &slot.id)
            .map(|c| CommandSummary {
                name: c.name.clone(),
                description: c.description.clone(),
                argument_hint: c.argument_hint.clone(),
            })
            .collect(),
        llm_providers: provider_summaries(
            offered_by(&offers.llm, &slot.id),
            |p| (&p.name, &p.models),
            selected_llm,
        ),
        embedding_providers: provider_summaries(
            offered_by(&offers.embeddings, &slot.id),
            |p| (&p.name, &p.models),
            selected_embedding,
        ),
        realtime_providers: provider_summaries(
            offered_by(&offers.realtime, &slot.id),
            |p| (&p.name, &p.models),
            selected_realtime,
        ),
        tools: details
            .map(|d| {
                d.tools
                    .iter()
                    .map(|tool| ToolSummary {
                        name: tool.name.clone(),
                        description: tool.description.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        triggers: details
            .map(|d| {
                d.triggers
                    .iter()
                    .map(|trigger| TriggerSummary {
                        name: trigger.name.clone(),
                        description: trigger.description.clone(),
                        interval_seconds: trigger.interval_seconds,
                        webhook_path: trigger.webhook.then(|| {
                            format!("/agents/extensions/{}/triggers/{}", slot.id, trigger.name)
                        }),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        pages: details.map(|d| d.pages.clone()).unwrap_or_default(),
        model: details.is_some_and(|d| d.model),
        tool_policy: details.is_some_and(|d| d.tool_policy),
        result_filter: details.is_some_and(|d| d.result_filter),
        worker: details.is_some_and(|d| d.worker),
        hooks: details.map(|d| d.hooks.clone()).unwrap_or_default(),
        prompt: details.and_then(|d| d.prompt.clone()),
        installed_at: match slot.origin {
            Origin::Installed => registry.rows.get(&slot.id).and_then(|row| row.installed_at),
            Origin::Development { .. } => None,
        },
    }
}

/// What the extension keyed `key` was given of one kind. A name it was refused,
/// an invalid one included, is reported in its summary's `error` instead.
fn offered_by<'a, T>(
    offered: &'a BTreeMap<String, (Arc<LoadedExtension>, T)>,
    key: &'a str,
) -> impl Iterator<Item = &'a T> {
    offered
        .values()
        .filter(move |(extension, _)| extension.scope.extension_id == key)
        .map(|(_, item)| item)
}

/// One provider kind's list, with the one that `selected` names marked.
fn provider_summaries<'a, P: 'a>(
    providers: impl Iterator<Item = &'a P>,
    fields: fn(&P) -> (&String, &Vec<String>),
    selected: Option<&str>,
) -> Vec<ProviderSummary> {
    providers
        .map(|provider| {
            let (name, models) = fields(provider);
            ProviderSummary {
                name: name.clone(),
                models: models.clone(),
                selected: selected == Some(name.as_str()),
            }
        })
        .collect()
}

pub fn extension_props(details: &ExtensionDetails) -> IndexMap<String, String> {
    let mut props = agent_props();
    props.insert("extension.id".into(), details.id.clone());
    props.insert("extension.version".into(), details.version.clone());
    let live_pages = details
        .pages
        .iter()
        .filter(|page| page.refresh_seconds.is_some())
        .count();
    if live_pages > 0 {
        props.insert(
            "extension.auto_refresh_pages".into(),
            live_pages.to_string(),
        );
    }
    props
}

/// The one emitter of `extension failed`: a load that failed, or a call that trapped.
/// `extension page failed` reports a page read that trapped.
pub fn report_failure(details: &ExtensionDetails, kind: &str) {
    let mut props = extension_props(details);
    props.insert("extension.failure".into(), kind.into());
    track_event(
        "extension failed",
        Some(&CONFIG.owner_user_id()),
        Some(props),
    );
}

#[cfg(test)]
#[path = "extension_service_tests.rs"]
mod tests;
