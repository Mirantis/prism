//! The schedules panel's read-only view of a task's workflow: its steps in the
//! order a run can reach them, the links between them, and the selected step's
//! code or prompt.

use std::collections::{HashSet, VecDeque};

use super::PanelAction;
use crate::api::{CronTask, StepKind, Workflow};
use crate::term::input::KeyEvent;
use crate::term::style::{Color, Style};
use crate::term::text::Span;
use crate::ui::layout::{BorderKind, El, col, row, styled, text};

/// How the list draws one step's links.
#[derive(Debug, PartialEq, Eq)]
struct Links<'a> {
    /// The step listed next is one of its next steps, joined by an arrow down.
    arrow_down: bool,
    /// The names of the other steps it goes to, each drawn as `→ <name>`.
    jumps: Vec<&'a str>,
    /// It ends the run.
    ends: bool,
}

/// The indexes of the steps, breadth first from the start step.
fn bfs_order(workflow: &Workflow) -> Vec<usize> {
    let index = |id: &str| workflow.steps.iter().position(|step| step.id == id);
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from_iter(index(&workflow.start));
    while let Some(i) = queue.pop_front() {
        if !seen.insert(i) {
            continue;
        }
        order.push(i);
        queue.extend(workflow.steps[i].next.iter().filter_map(|id| index(id)));
    }
    order
}

/// The links of each step in `order`, as the list draws them.
fn links<'a>(workflow: &'a Workflow, order: &[usize]) -> Vec<Links<'a>> {
    order
        .iter()
        .enumerate()
        .map(|(position, &i)| {
            let step = &workflow.steps[i];
            let below = order
                .get(position + 1)
                .map(|&j| workflow.steps[j].id.as_str());
            let arrow_down = below.is_some_and(|id| step.next.iter().any(|next| next == id));
            let jumps = step
                .next
                .iter()
                .filter(|next| Some(next.as_str()) != below)
                .filter_map(|next| workflow.step(next))
                .map(|target| target.name.as_str())
                .collect();
            Links {
                arrow_down,
                jumps,
                ends: step.next.is_empty(),
            }
        })
        .collect()
}

pub struct WorkflowView {
    task_name: String,
    workflow: Workflow,
    order: Vec<usize>,
    /// The selected position in `order`.
    selected: usize,
}

impl WorkflowView {
    pub fn open(task: &CronTask) -> WorkflowView {
        WorkflowView {
            task_name: task.name.clone(),
            order: bfs_order(&task.workflow),
            workflow: task.workflow.clone(),
            selected: 0,
        }
    }

    pub fn handle_key(&mut self, ev: &KeyEvent) -> PanelAction {
        let k = &ev.key;
        if k.escape {
            return PanelAction::Close;
        }
        if k.up {
            self.selected = self.selected.saturating_sub(1);
        } else if k.down {
            self.selected = (self.selected + 1).min(self.order.len().saturating_sub(1));
        }
        PanelAction::None
    }

    pub fn view(&self) -> El {
        let link_style = Style::new().fg(Color::Cyan).dim();
        let mut children = vec![styled(
            format!("Workflow · {}", self.task_name),
            Style::new().bold().fg(Color::Cyan),
        )];
        let mut list = Vec::new();
        for (position, (&i, links)) in self
            .order
            .iter()
            .zip(links(&self.workflow, &self.order))
            .enumerate()
        {
            let step = &self.workflow.steps[i];
            let selected = position == self.selected;
            let name_style = Style {
                bold: selected,
                ..Style::default()
            };
            list.push(text(vec![
                Span::new(
                    if selected { "▸ " } else { "  " },
                    Style::new().fg(Color::Cyan).bold(),
                ),
                Span::new(format!("[{}] ", step.kind.as_str()), Style::new().dim()),
                Span::new(step.name.clone(), name_style),
            ]));
            for jump in links.jumps {
                list.push(styled(format!("    → {jump}"), link_style));
            }
            if links.ends {
                list.push(styled("    → end", link_style));
            }
            if links.arrow_down {
                list.push(styled("    ↓", link_style));
            }
        }
        children.push(col(list).margin_top(1).el());
        if let Some(&i) = self.order.get(self.selected) {
            children.push(self.detail(i));
        }
        children.push(
            row(vec![styled(
                "↑↓ select step · esc back",
                Style::new().dim(),
            )])
            .margin_top(1)
            .el(),
        );
        col(children)
            .border(BorderKind::Round, Color::Cyan)
            .pad_x(1)
            .el()
    }

    /// The step's code, or its prompt and output schema.
    fn detail(&self, i: usize) -> El {
        let step = &self.workflow.steps[i];
        let heading = |label: &str| styled(label, Style::new().bold());
        let body = |content: String| col(vec![text(vec![Span::plain(content)])]).pad_left(2).el();
        let mut parts = Vec::new();
        match step.kind {
            StepKind::Code => {
                parts.push(heading("Code"));
                parts.push(body(step.code.clone().unwrap_or_default()));
            }
            StepKind::Agent => {
                parts.push(heading("Prompt"));
                parts.push(body(step.prompt.clone().unwrap_or_default()));
                if let Some(schema) = &step.output_schema {
                    parts.push(heading("Output schema"));
                    parts.push(body(format!("{schema:#}")));
                }
            }
        }
        col(parts)
            .border_left_only(BorderKind::Single, Color::Gray)
            .pad_left(1)
            .margin_top(1)
            .el()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::layout::frame;
    use serde_json::{Value, json};

    fn step(id: &str, kind: StepKind, next: &[&str]) -> Value {
        let mut step =
            json!({ "id": id, "name": format!("Step {id}"), "kind": kind.as_str(), "next": next });
        match kind {
            StepKind::Code => step["code"] = json!(format!("return {{ next: '{id}' }};")),
            StepKind::Agent => step["prompt"] = json!(format!("Do {id}")),
        }
        step
    }

    fn workflow(start: &str, steps: Vec<Value>) -> Workflow {
        serde_json::from_value(json!({ "start": start, "steps": steps })).unwrap()
    }

    #[test]
    fn orders_steps_breadth_first_from_the_start() {
        let flow = workflow(
            "a",
            vec![
                step("d", StepKind::Agent, &[]),
                step("b", StepKind::Agent, &["d"]),
                step("a", StepKind::Code, &["b", "c"]),
                step("c", StepKind::Agent, &["a"]),
            ],
        );
        let ids: Vec<&str> = bfs_order(&flow)
            .into_iter()
            .map(|i| flow.steps[i].id.as_str())
            .collect();
        assert_eq!(ids, ["a", "b", "c", "d"]);
    }

    #[test]
    fn draws_an_arrow_to_the_next_line_and_names_every_other_link() {
        // a branches to b and c; b goes to d, which is not the line below it; c loops back to a.
        let flow = workflow(
            "a",
            vec![
                step("a", StepKind::Code, &["b", "c"]),
                step("b", StepKind::Agent, &["d"]),
                step("c", StepKind::Agent, &["a"]),
                step("d", StepKind::Agent, &[]),
            ],
        );
        let order = bfs_order(&flow);
        assert_eq!(
            links(&flow, &order),
            vec![
                Links {
                    arrow_down: true,
                    jumps: vec!["Step c"],
                    ends: false
                },
                Links {
                    arrow_down: false,
                    jumps: vec!["Step d"],
                    ends: false
                },
                Links {
                    arrow_down: false,
                    jumps: vec!["Step a"],
                    ends: false
                },
                Links {
                    arrow_down: false,
                    jumps: vec![],
                    ends: true
                },
            ]
        );
    }

    #[test]
    fn shows_the_steps_and_the_selected_steps_prompt_and_schema() {
        let mut summarize = step("sum", StepKind::Agent, &[]);
        summarize["outputSchema"] = json!({ "type": "object" });
        let task = CronTask {
            id: "t1".into(),
            name: "Daily PRs".into(),
            schedule: "0 9 * * *".into(),
            recurring: true,
            instruction: Some("unused".into()),
            is_active: true,
            next_run_at: None,
            last_run_at: None,
            check: None,
            check_interval_minutes: None,
            failed_checks: 0,
            has_workflow: true,
            workflow: workflow(
                "fetch",
                vec![step("fetch", StepKind::Code, &["sum"]), summarize],
            ),
        };
        let mut view = WorkflowView::open(&task);
        let screen = |view: &WorkflowView| {
            frame(&view.view(), 80)
                .iter()
                .map(|line| line.text())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let first = screen(&view);
        assert!(first.contains("Workflow · Daily PRs"), "{first}");
        assert!(first.contains("▸ [code] Step fetch"), "{first}");
        assert!(first.contains("↓"), "{first}");
        assert!(first.contains("return { next: 'fetch' };"), "{first}");

        let down = KeyEvent {
            input: String::new(),
            key: crate::term::input::Key {
                down: true,
                ..Default::default()
            },
        };
        assert_eq!(view.handle_key(&down), PanelAction::None);
        let second = screen(&view);
        assert!(second.contains("▸ [agent] Step sum"), "{second}");
        assert!(second.contains("→ end"), "{second}");
        assert!(second.contains("Do sum"), "{second}");
        assert!(second.contains("\"type\": \"object\""), "{second}");
    }
}
