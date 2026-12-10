//! What fills a thread's context, for the `/context` command: the request the
//! conversation last sent, split into parts and estimated per part. A turn records
//! its request as it sends it. A conversation with no request recorded since the
//! runtime started gets the request a turn would build from its stored history now.
//! When a turn has measured the thread, the total is that measurement and
//! `Messages` is what the other parts leave of it.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use parking_lot::Mutex;
use serde::Serialize;

use crate::ai::{ModelMessage, ToolSet};
use crate::config::CONFIG;
use crate::db::models::ConversationThread;
use crate::invoke::build_turn_request;
use crate::lib::context_window::context_window_for;
use crate::lib::llm_providers::create_provider::create_provider;
use crate::lib::model_routing::compaction_model;
use crate::lib::task_tool::{Subagent, never_invoke};
use crate::lib::tool_collection::{CollectToolsInput, collect_tools};
use crate::lib::tool_search::plan::{
    PlanToolSearchInput, ToolSearchTelemetry, definition_of, estimate_definition_tokens,
    plan_tool_search,
};
use crate::prompts::context_builder::{
    SystemPromptPart, build_plugins_section, build_skills_section,
};
use crate::services::compaction_service::STORED_CHARS_PER_TOKEN;
use crate::services::context_service::{AgentContextOptions, CONTEXT_SERVICE};
use crate::services::conversation_search_service::SearchScope;
use crate::services::memory_manager_service::MEMORY_MANAGER_SERVICE;
use crate::services::message_delivery_service::MESSAGE_DELIVERY_SERVICE;
use crate::services::skill_catalog_service::SKILL_CATALOG_SERVICE;
use crate::services::tool_ledger_service::TOOL_LEDGER_SERVICE;
use crate::support::js::{len16, stringify};
use crate::types::{AgentContext, InvokeMode, InvokeRequest};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextCategory {
    pub id: &'static str,
    pub label: &'static str,
    pub tokens: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextBreakdown {
    pub model_id: String,
    /// `None` when the model's window is unknown.
    pub window_tokens: Option<i64>,
    pub used_tokens: i64,
    /// `used_tokens` is the last turn's measurement, not the sum of estimates.
    pub measured: bool,
    /// The parts of the request, in the order a client shows them.
    pub categories: Vec<ContextCategory>,
    /// The window less what is in use.
    pub free_tokens: Option<i64>,
    pub compaction_threshold_percent: Option<i64>,
    pub mcp_tools: usize,
    /// The MCP tools sent deferred, which the model loads when it needs one.
    pub deferred_tools: usize,
    pub skills: usize,
}

/// A request as a turn sends it: what `/context` splits into parts.
pub struct SentRequest {
    pub model_id: String,
    pub context: Arc<AgentContext>,
    pub workspace_root: Option<String>,
    pub system_parts: Vec<SystemPromptPart>,
    /// The tool catalog in the system prompt, which counts with the MCP tools.
    pub catalog: String,
    /// The tools block, deferred tools left out.
    pub tools: ToolSet,
    /// The MCP and plugin tools among the tools the turn collected.
    pub mcp_names: Vec<String>,
    pub deferred_tools: usize,
    pub messages: Vec<ModelMessage>,
}

/// The parts of the request, in characters or estimated tokens.
#[derive(Debug, Clone)]
struct Parts {
    system_chars: usize,
    document_chars: usize,
    memory_chars: usize,
    skill_chars: usize,
    built_in_tool_tokens: i64,
    mcp_tool_tokens: i64,
    message_chars: usize,
}

/// A thread's last request, measured.
#[derive(Debug, Clone)]
struct Record {
    model_id: String,
    parts: Parts,
    mcp_tools: usize,
    deferred_tools: usize,
    skills: usize,
    /// When the request was recorded, so an older one measured later is not kept.
    sequence: u64,
}

static RECORDS: LazyLock<Mutex<HashMap<String, Record>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Keep `sent` as the thread's last request. Measuring it reads every tool
/// definition and the memories, so it runs after the request goes out.
pub fn record_sent(thread_id: &str, sent: SentRequest) {
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let thread_id = thread_id.to_string();
    tokio::spawn(async move {
        let record = record_of(sent, sequence).await;
        keep(thread_id, record);
    });
}

/// `record`, or the newer record the thread already has.
fn keep(thread_id: String, record: Record) -> Record {
    let mut records = RECORDS.lock();
    match records.get(&thread_id) {
        Some(kept) if kept.sequence > record.sequence => kept.clone(),
        _ => {
            records.insert(thread_id, record.clone());
            record
        }
    }
}

pub async fn context_breakdown(
    user_id: &str,
    agent_id: &str,
    thread: &ConversationThread,
) -> anyhow::Result<ContextBreakdown> {
    let kept = RECORDS.lock().get(&thread.id).cloned();
    let record = match kept {
        Some(record) => record,
        None => {
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let sent = request_from_history(user_id, agent_id, thread).await?;
            keep(thread.id.clone(), record_of(sent, sequence).await)
        }
    };
    let measured = thread.context_tokens;
    let window_tokens = context_window_for(&record.model_id).map(|window| window.tokens);
    let (categories, used_tokens) = categories(&record.parts, measured);
    Ok(ContextBreakdown {
        free_tokens: window_tokens.map(|window| (window - used_tokens).max(0)),
        model_id: record.model_id,
        window_tokens,
        used_tokens,
        measured: measured.is_some(),
        categories,
        compaction_threshold_percent: CONFIG.compaction_threshold_percent,
        mcp_tools: record.mcp_tools,
        deferred_tools: record.deferred_tools,
        skills: record.skills,
    })
}

async fn record_of(sent: SentRequest, sequence: u64) -> Record {
    let context = &sent.context;
    let workspace_root = sent.workspace_root.as_deref();
    let mcp_names: HashSet<&str> = sent.mcp_names.iter().map(String::as_str).collect();
    let (mcp_tools, built_in_tools): (ToolSet, ToolSet) = sent
        .tools
        .into_iter()
        .partition(|(name, _)| mcp_names.contains(name.as_str()));
    // The memories the prompt shows; a failed read counts none.
    let important_memories = MEMORY_MANAGER_SERVICE
        .build_important_memories(&context.agent_id)
        .await
        .unwrap_or_default();
    let messages = serde_json::to_value(&sent.messages).unwrap_or_default();
    let parts = Parts {
        system_chars: sent
            .system_parts
            .iter()
            .map(|part| len16(&part.text))
            .sum::<usize>()
            .saturating_sub(len16(&sent.catalog)),
        document_chars: [
            &context.soul_md,
            &context.agent_md,
            &context.user_md,
            &context.vision_md,
        ]
        .into_iter()
        .map(|doc| len16(doc))
        .sum(),
        memory_chars: len16(&context.memory_md) + len16(&important_memories),
        skill_chars: len16(&build_skills_section(workspace_root, context.locked_in).await)
            + len16(&build_plugins_section().await),
        built_in_tool_tokens: tool_tokens(&built_in_tools).await,
        mcp_tool_tokens: tool_tokens(&mcp_tools).await + text_tokens(len16(&sent.catalog)),
        message_chars: len16(&stringify(&messages)),
    };
    Record {
        model_id: sent.model_id,
        parts,
        mcp_tools: sent.mcp_names.len(),
        deferred_tools: sent.deferred_tools,
        skills: SKILL_CATALOG_SERVICE
            .get_catalog(workspace_root)
            .await
            .len(),
        sequence,
    }
}

/// The request a chat turn would build now from the thread's stored history, the
/// agent's documents and the tools it has.
async fn request_from_history(
    user_id: &str,
    agent_id: &str,
    thread: &ConversationThread,
) -> anyhow::Result<SentRequest> {
    let context = CONTEXT_SERVICE
        .get_agent_context(
            user_id,
            AgentContextOptions {
                agent_id: agent_id.to_string(),
                thread_id: Some(thread.id.clone()),
                include_conversation: Some(true),
                verbose: None,
            },
        )
        .await?;
    let provider = create_provider();
    let model_id = match thread.context_model.clone() {
        Some(model_id) => model_id,
        None => compaction_model(&context, &thread.id, &provider).await?,
    };
    let collected = collect_tools(CollectToolsInput {
        computer_use: None,
        user_id: user_id.to_string(),
        agent_id: agent_id.to_string(),
        thread_id: Some(thread.id.clone()),
        mode: "chat".to_string(),
        origin_channel: None,
        origin_channel_id: None,
        posting_ceiling: None,
        heartbeat_triggered: false,
        search_scope_limit: SearchScope::All,
        workspace_root: thread.workspace_root.clone(),
        task_invoker: never_invoke(),
        register_attachment_injection: None,
        pending_file_writes: None,
        image_limit: provider.image_limit,
        locked_in: context.locked_in,
    })
    .await?;
    let mcp_names = collected.deferrable.clone();
    let subagents: Vec<Subagent> = collected
        .subagents
        .iter()
        .map(|s| Subagent {
            name: s.name.clone(),
            description: s.description.clone(),
        })
        .collect();
    let plan = plan_tool_search(PlanToolSearchInput {
        tools: collected.tools,
        deferrable: collected.deferrable,
        protocol: provider.deferred_tools(&model_id),
        model_id: model_id.clone(),
        telemetry: ToolSearchTelemetry {
            user_id: user_id.to_string(),
            agent_id: agent_id.to_string(),
            mode: "chat".to_string(),
        },
    })
    .await;
    // A conversation with a declared tool list sends that list as its tools block,
    // and replays its announcements, as compaction does.
    let declared = provider
        .tool_changes(&model_id)
        .and_then(|protocol| TOOL_LEDGER_SERVICE.peek(&thread.id, &model_id, protocol));
    let tool_search = plan
        .prompt_for_sent(
            declared
                .as_ref()
                .map(|declared| (&declared.tools, &declared.deferred)),
        )
        .await;
    let (sent, deferred): (ToolSet, HashSet<String>) = match &declared {
        Some(declared) => (
            declared.tools.clone(),
            declared.deferred.iter().cloned().collect(),
        ),
        None => (plan.tools.clone(), plan.deferred.iter().cloned().collect()),
    };
    let channel_label = MESSAGE_DELIVERY_SERVICE
        .thread_context(&thread.id, None, None)
        .await?
        .channel_label
        .filter(|label| !label.is_empty());
    let request = InvokeRequest {
        user_id: user_id.to_string(),
        agent_id: agent_id.to_string(),
        mode: InvokeMode::Chat,
        thread_id: Some(thread.id.clone()),
        workspace_root: thread.workspace_root.clone(),
        channel_label,
        ..InvokeRequest::default()
    };
    let turn = build_turn_request(
        &context,
        &request,
        &subagents,
        declared
            .as_ref()
            .map(|declared| declared.tool_changes.as_slice()),
        Some(&tool_search),
    )
    .await?;
    Ok(SentRequest {
        model_id,
        context: Arc::new(context),
        workspace_root: thread.workspace_root.clone(),
        system_parts: turn.system_parts,
        catalog: tool_search.catalog.unwrap_or_default(),
        tools: sent
            .into_iter()
            .filter(|(name, _)| !deferred.contains(name))
            .collect(),
        mcp_names,
        deferred_tools: deferred.len(),
        messages: turn
            .messages
            .into_iter()
            .chain(turn.tool_change_messages)
            .collect(),
    })
}

/// The categories and their total. With a measurement, `Messages` takes what the
/// other parts leave of it, and every part shrinks in proportion when they
/// overshoot it.
fn categories(parts: &Parts, measured: Option<i64>) -> (Vec<ContextCategory>, i64) {
    let documents = text_tokens(parts.document_chars);
    let memory = text_tokens(parts.memory_chars);
    let skills = text_tokens(parts.skill_chars);
    let system = text_tokens(
        parts
            .system_chars
            .saturating_sub(parts.document_chars + parts.memory_chars + parts.skill_chars),
    );
    let mut fixed = [
        ("systemPrompt", "System prompt", system),
        ("tools", "Built-in tools", parts.built_in_tool_tokens),
        ("mcpTools", "MCP tools", parts.mcp_tool_tokens),
        ("documents", "Agent documents", documents),
        ("memory", "Memory", memory),
        ("skills", "Skills and plugins", skills),
    ];
    let fixed_total: i64 = fixed.iter().map(|(_, _, tokens)| tokens).sum();
    let messages_estimate = text_tokens(parts.message_chars);
    let (messages, total) = match measured {
        None => (messages_estimate, fixed_total + messages_estimate),
        Some(measured) if measured >= fixed_total => (measured - fixed_total, measured),
        Some(measured) => {
            let all = fixed_total + messages_estimate;
            for (_, _, tokens) in &mut fixed {
                *tokens = *tokens * measured / all;
            }
            let scaled: i64 = fixed.iter().map(|(_, _, tokens)| tokens).sum();
            (measured - scaled, measured)
        }
    };
    let mut categories: Vec<ContextCategory> = fixed
        .into_iter()
        .map(|(id, label, tokens)| ContextCategory { id, label, tokens })
        .collect();
    categories.push(ContextCategory {
        id: "messages",
        label: "Messages",
        tokens: messages,
    });
    (categories, total)
}

fn text_tokens(chars: usize) -> i64 {
    (chars as i64 + STORED_CHARS_PER_TOKEN - 1) / STORED_CHARS_PER_TOKEN
}

async fn tool_tokens(tools: &ToolSet) -> i64 {
    let mut definitions = Vec::with_capacity(tools.len());
    for (name, tool) in tools {
        definitions.push(definition_of(name, tool).await);
    }
    estimate_definition_tokens(&definitions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(model_id: &str, sequence: u64) -> Record {
        Record {
            model_id: model_id.into(),
            parts: parts(),
            mcp_tools: 0,
            deferred_tools: 0,
            skills: 0,
            sequence,
        }
    }

    #[test]
    fn keeps_the_newest_request_of_a_thread() {
        let thread = "thread-keeps-the-newest";
        keep(thread.into(), record("first", 1));
        keep(thread.into(), record("third", 3));
        // Measured last, but sent before the one kept.
        let kept = keep(thread.into(), record("second", 2));
        assert_eq!(kept.model_id, "third");
        assert_eq!(RECORDS.lock()[thread].model_id, "third");
    }

    fn parts() -> Parts {
        Parts {
            system_chars: 4_000,
            document_chars: 800,
            memory_chars: 400,
            skill_chars: 400,
            built_in_tool_tokens: 500,
            mcp_tool_tokens: 100,
            message_chars: 4_000,
        }
    }

    fn tokens(categories: &[ContextCategory]) -> Vec<(&'static str, i64)> {
        categories.iter().map(|c| (c.id, c.tokens)).collect()
    }

    #[test]
    fn estimates_every_part_without_a_measurement() {
        let (categories, total) = categories(&parts(), None);
        assert_eq!(
            tokens(&categories),
            vec![
                ("systemPrompt", 600),
                ("tools", 500),
                ("mcpTools", 100),
                ("documents", 200),
                ("memory", 100),
                ("skills", 100),
                ("messages", 1_000),
            ]
        );
        assert_eq!(total, 2_600);
    }

    #[test]
    fn gives_the_messages_what_the_measurement_leaves() {
        let (categories, total) = categories(&parts(), Some(5_000));
        assert_eq!(categories.last().unwrap().tokens, 3_400);
        assert_eq!(total, 5_000);
    }

    #[test]
    fn shrinks_every_part_when_the_estimates_overshoot_the_measurement() {
        let (categories, total) = categories(&parts(), Some(1_300));
        assert_eq!(total, 1_300);
        assert_eq!(categories.iter().map(|c| c.tokens).sum::<i64>(), 1_300);
        assert_eq!(categories[0].tokens, 300);
    }
}
