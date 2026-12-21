//! `/usage`: what each coding agent runs on, and how much of its plan is used.

use super::CommandContext;
use crate::event::AppEvent;
use crate::ui::usage_report::usage_rows;

pub async fn usage(c: &CommandContext) -> String {
    let api = &c.ctx.api;
    let (agents, usage) = tokio::join!(api.coding_agents(), api.coding_agent_usage());
    let agents = match agents {
        Ok(agents) => agents,
        Err(e) => return e.detail_or_message(),
    };
    // A figure shows only when the runtime knows it.
    let usage = usage.unwrap_or_default();
    c.ctx
        .send(AppEvent::UsageReport(usage_rows(agents, &usage)));
    String::new()
}
