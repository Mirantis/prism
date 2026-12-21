//! The `/usage` report: what each coding agent runs on and, on a subscription,
//! a meter of how much of the plan's limit is used.

use serde::{Deserialize, Serialize};

use crate::api::{CodingAgent, CodingAgentUsage};
use crate::protocol::TuiMessage;
use crate::term::style::Style;
use crate::term::text::{Line, Span, str_width};
use crate::term::theme::{self, theme};

/// The `triggeredBy` of the report's system line. The line's `blocks` hold the rows.
pub const USAGE_REPORT: &str = "USAGE_REPORT";

/// The columns between the name, what it runs on, and the meter.
const GAP: usize = 3;
const METER_WIDTH: usize = 24;
/// The narrowest meter drawn. A narrower terminal shows the figure alone.
const MIN_METER_WIDTH: usize = 8;
/// `100% used`.
const FIGURE_WIDTH: usize = 9;

/// What a coding agent's tasks run on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RunsOn {
    Deployment,
    /// The subscription is on and nobody is signed in, so tasks fail.
    SignedOut,
    Plan {
        name: String,
        #[serde(rename = "usedPercent")]
        used_percent: Option<u8>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UsageRow {
    pub name: String,
    pub runs_on: RunsOn,
}

/// One row for each coding agent installed here, with the usage the runtime knows.
pub fn usage_rows(agents: Vec<CodingAgent>, usage: &[CodingAgentUsage]) -> Vec<UsageRow> {
    agents
        .into_iter()
        .filter(|agent| agent.available)
        .map(|agent| {
            let runs_on = match (agent.subscription, agent.account) {
                (false, _) => RunsOn::Deployment,
                (true, None) => RunsOn::SignedOut,
                (true, Some(account)) => RunsOn::Plan {
                    name: account.plan,
                    used_percent: usage
                        .iter()
                        .find(|known| known.agent == agent.agent)
                        .map(|known| known.used_percent),
                },
            };
            UsageRow {
                name: agent.name,
                runs_on,
            }
        })
        .collect()
}

/// The report as plain text, which `/copy` copies.
pub fn report_text(rows: &[UsageRow]) -> String {
    let mut lines = vec!["Subscription usage".to_string()];
    for row in rows {
        let mut line = format!("{} · {}", row.name, runs_on_text(&row.runs_on));
        if let RunsOn::Plan {
            used_percent: Some(percent),
            ..
        } = row.runs_on
        {
            line.push_str(&format!(" · {percent}% used"));
        }
        lines.push(line);
    }
    lines.extend(footer(rows).map(str::to_string));
    lines.join("\n")
}

/// The report's rows, or `None` when the line holds no report.
pub fn report_lines(message: &TuiMessage, width: usize) -> Option<Vec<Line>> {
    let rows: Vec<UsageRow> = serde_json::from_value(message.blocks.clone()).ok()?;
    Some(lines(&rows, width))
}

fn lines(rows: &[UsageRow], width: usize) -> Vec<Line> {
    let name_width = rows.iter().map(|r| str_width(&r.name)).max().unwrap_or(0);
    let runs_on_width = rows
        .iter()
        .map(|r| str_width(&runs_on_text(&r.runs_on)))
        .max()
        .unwrap_or(0);
    // The figure follows what the agent runs on when it fits there. On a narrower
    // terminal it goes on a line of its own, under what the agent runs on.
    let beside = name_width + GAP + runs_on_width + GAP;
    let start = if beside + FIGURE_WIDTH <= width {
        beside
    } else {
        name_width + GAP
    };
    let meter_width = width
        .saturating_sub(start + 1 + FIGURE_WIDTH)
        .min(METER_WIDTH);

    let mut out = vec![
        Line::styled("Subscription usage", Style::new().bold()),
        Line::new(),
    ];
    for row in rows {
        let mut line = Line::styled(row.name.clone(), Style::new().bold());
        line.pad_to(name_width + GAP);
        line.push(Span::new(
            runs_on_text(&row.runs_on),
            runs_on_style(&row.runs_on),
        ));
        if let RunsOn::Plan {
            used_percent: Some(percent),
            ..
        } = row.runs_on
        {
            if start != beside {
                out.push(line);
                line = Line::new();
            }
            line.pad_to(start);
            if meter_width >= MIN_METER_WIDTH {
                line.append(meter(percent, meter_width));
                line.push(Span::plain(" "));
            }
            line.append(figure(percent));
        }
        out.push(line);
    }
    if let Some(footer) = footer(rows) {
        out.push(Line::new());
        out.push(Line::styled(footer, theme::dim()));
    }
    out
}

fn runs_on_text(runs_on: &RunsOn) -> String {
    match runs_on {
        RunsOn::Deployment => "The deployment's models".into(),
        RunsOn::SignedOut => "Signed out, so its tasks fail".into(),
        RunsOn::Plan { name, .. } => name.clone(),
    }
}

fn runs_on_style(runs_on: &RunsOn) -> Style {
    match runs_on {
        RunsOn::Deployment => theme::dim(),
        RunsOn::SignedOut => theme::warn(),
        RunsOn::Plan { .. } => Style::new(),
    }
}

fn at_limit(percent: u8) -> bool {
    percent >= 100
}

/// `width` cells with the used share filled to the half cell, in the colour of a
/// chart's bars, or red once the limit is reached.
fn meter(percent: u8, width: usize) -> Line {
    let halves = (usize::from(percent.min(100)) * width * 2 + 50) / 100;
    let (full, half) = (halves / 2, halves % 2);
    let color = if at_limit(percent) {
        theme().err
    } else {
        theme().info
    };
    let fill = Style::new().fg(color);
    Line::from_spans(vec![
        Span::new("━".repeat(full), fill),
        Span::new("╸".repeat(half), fill),
        Span::new("━".repeat(width - full - half), theme::faint()),
    ])
}

/// ` 16% used`, right-aligned, red and bold once the limit is reached.
fn figure(percent: u8) -> Line {
    let number = format!("{percent:>3}%");
    if at_limit(percent) {
        return Line::styled(format!("{number} used"), theme::err().bold());
    }
    Line::from_spans(vec![
        Span::new(number, Style::new().bold()),
        Span::new(" used", theme::dim()),
    ])
}

/// The line under the rows. `None` when a row is on a plan and no row shows a
/// figure.
fn footer(rows: &[UsageRow]) -> Option<&'static str> {
    // The runtime lists the coding agents that can run on a subscription. Another
    // one, such as Antigravity CLI, may be installed and run tasks.
    if rows.is_empty() {
        return Some(
            "No coding agent that can run on your own plan is installed where the agent runs its commands.",
        );
    }
    let plans: Vec<Option<u8>> = rows
        .iter()
        .filter_map(|r| match r.runs_on {
            RunsOn::Plan { used_percent, .. } => Some(used_percent),
            _ => None,
        })
        .collect();
    if plans.is_empty() {
        return Some(
            "Sign in from Profile → Coding agents in the web UI to run coding tasks on your own plan.",
        );
    }
    plans
        .iter()
        .any(Option::is_some)
        .then_some("Each figure is the most-used limit of the plan.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::coding_agents::CodingAgentAccount;

    fn agent(id: &str, name: &str, plan: Option<&str>) -> CodingAgent {
        CodingAgent {
            agent: id.into(),
            name: name.into(),
            available: true,
            subscription: plan.is_some(),
            account: plan.map(|plan| CodingAgentAccount { plan: plan.into() }),
        }
    }

    fn rows() -> Vec<UsageRow> {
        usage_rows(
            vec![
                agent("claude-code", "Claude Code", Some("Claude Max")),
                agent("codex", "Codex", Some("ChatGPT Plus")),
                CodingAgent {
                    subscription: true,
                    ..agent("agy", "Antigravity CLI", None)
                },
            ],
            &[CodingAgentUsage {
                agent: "claude-code".into(),
                used_percent: 16,
            }],
        )
    }

    #[test]
    fn says_what_each_installed_agent_runs_on_with_the_known_usage() {
        let mut agents = vec![agent("codex", "Codex", None)];
        agents.push(CodingAgent {
            available: false,
            ..agent("claude-code", "Claude Code", None)
        });
        assert_eq!(
            usage_rows(agents, &[]),
            vec![UsageRow {
                name: "Codex".into(),
                runs_on: RunsOn::Deployment
            }]
        );
        assert_eq!(
            rows()[1].runs_on,
            RunsOn::Plan {
                name: "ChatGPT Plus".into(),
                used_percent: None
            }
        );
    }

    #[test]
    fn names_no_plan_when_no_subscription_agent_is_installed() {
        // On an install with only Antigravity CLI, the runtime lists Claude Code and
        // Codex as not installed.
        let agents = vec![
            CodingAgent {
                available: false,
                ..agent("claude-code", "Claude Code", None)
            },
            CodingAgent {
                available: false,
                ..agent("codex", "Codex", None)
            },
        ];
        assert_eq!(
            report_text(&usage_rows(agents, &[])),
            "Subscription usage\n\
No coding agent that can run on your own plan is installed where the agent runs its commands."
        );
    }

    #[test]
    fn says_nothing_of_figures_when_no_plan_has_one() {
        let rows = usage_rows(
            vec![
                agent("claude-code", "Claude Code", Some("Claude Max")),
                agent("codex", "Codex", None),
            ],
            &[],
        );
        assert_eq!(
            report_text(&rows),
            "Subscription usage\n\
Claude Code · Claude Max\n\
Codex · The deployment's models"
        );
        let text: Vec<String> = lines(&rows, 100).iter().map(Line::text).collect();
        assert_eq!(text.len(), 4, "{text:?}");
    }

    #[test]
    fn writes_the_report_as_text() {
        assert_eq!(
            report_text(&rows()),
            "Subscription usage\n\
Claude Code · Claude Max · 16% used\n\
Codex · ChatGPT Plus\n\
Antigravity CLI · Signed out, so its tasks fail\n\
Each figure is the most-used limit of the plan."
        );
    }

    #[test]
    fn draws_a_meter_only_for_a_known_figure() {
        let text: Vec<String> = lines(&rows(), 100).iter().map(Line::text).collect();
        assert_eq!(
            text[2],
            format!(
                "Claude Code{}Claude Max{}{}  16% used",
                " ".repeat(3 + 4),
                " ".repeat(19 + 3),
                "━".repeat(24)
            )
        );
        assert_eq!(text[3], format!("Codex{}ChatGPT Plus", " ".repeat(10 + 3)));
    }

    #[test]
    fn fills_the_meter_by_the_share_used_and_turns_red_at_the_limit() {
        assert_eq!(meter(16, 24).spans[0].text, "━━━━");
        assert_eq!(meter(19, 24).spans[0].text, "━━━━╸");
        assert_eq!(meter(50, 24).spans[0].text, "━".repeat(12));
        assert_eq!(meter(0, 24).spans[0].style.fg, Some(theme().faint));
        assert_eq!(meter(100, 24).spans.len(), 1);
        assert_eq!(meter(100, 24).spans[0].style.fg, Some(theme().err));
        assert_eq!(meter(99, 24).spans[0].style.fg, Some(theme().info));
        assert_eq!(figure(100).spans[0].style, theme::err().bold());
    }

    #[test]
    fn shows_the_figure_alone_on_a_narrow_terminal() {
        let text: Vec<String> = lines(&rows(), 60).iter().map(Line::text).collect();
        assert!(text[2].ends_with("  16% used"), "{}", text[2]);
        assert!(!text[2].contains('━'));
    }

    #[test]
    fn puts_the_figure_under_the_row_when_it_does_not_fit_beside_it() {
        // "Antigravity CLI" and "Signed out, so its tasks fail" leave 9 of 58 cells.
        let text: Vec<String> = lines(&rows(), 58).iter().map(Line::text).collect();
        assert_eq!(
            text[2],
            format!("Claude Code{}Claude Max", " ".repeat(4 + 3))
        );
        assert_eq!(
            text[3],
            format!("{}{}  16% used", " ".repeat(18), "━".repeat(24))
        );
        assert_eq!(text[4], format!("Codex{}ChatGPT Plus", " ".repeat(10 + 3)));
        let narrow: Vec<String> = lines(&rows(), 30).iter().map(Line::text).collect();
        assert_eq!(narrow[3], format!("{} 16% used", " ".repeat(18)));
    }

    #[test]
    fn reads_the_rows_back_from_the_report_line() {
        let message = crate::protocol::coerce_message(&serde_json::json!({
            "id": "system-1",
            "role": "SYSTEM",
            "content": report_text(&rows()),
            "triggeredBy": USAGE_REPORT,
            "blocks": rows(),
        }))
        .unwrap();
        assert_eq!(report_lines(&message, 100).unwrap().len(), rows().len() + 4);
    }
}
