//! A scheduled task's workflow, as `GET /agents/cron-tasks` returns it on each task.

use serde::Deserialize;
use serde_json::Value;

/// The id and name the runtime gives the one step of a task stored without a workflow.
const INSTRUCTION_STEP_ID: &str = "instruction";
const INSTRUCTION_STEP_NAME: &str = "Instruction";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    Code,
    Agent,
}

impl StepKind {
    pub fn as_str(self) -> &'static str {
        match self {
            StepKind::Code => "code",
            StepKind::Agent => "agent",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowStep {
    pub id: String,
    pub name: String,
    pub kind: StepKind,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub output_schema: Option<Value>,
    /// The steps this one may go to; none ends the run.
    #[serde(default)]
    pub next: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Workflow {
    pub start: String,
    pub steps: Vec<WorkflowStep>,
}

impl Workflow {
    /// The task's workflow, or for a runtime that sends none, one agent step on the instruction.
    pub(super) fn parse(task: &Value, instruction: Option<&str>) -> Workflow {
        task.get("workflow")
            .and_then(|workflow| Workflow::deserialize(workflow).ok())
            .unwrap_or_else(|| Workflow::single(instruction.unwrap_or_default()))
    }

    fn single(instruction: &str) -> Workflow {
        Workflow {
            start: INSTRUCTION_STEP_ID.to_string(),
            steps: vec![WorkflowStep {
                id: INSTRUCTION_STEP_ID.to_string(),
                name: INSTRUCTION_STEP_NAME.to_string(),
                kind: StepKind::Agent,
                code: None,
                prompt: Some(instruction.to_string()),
                output_schema: None,
                next: Vec::new(),
            }],
        }
    }

    pub fn step(&self, id: &str) -> Option<&WorkflowStep> {
        self.steps.iter().find(|step| step.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_the_workflow_a_task_returns() {
        let task = json!({
            "instruction": "unused",
            "workflow": {
                "start": "fetch",
                "steps": [
                    { "id": "fetch", "name": "Fetch", "kind": "code", "code": "return {};", "next": ["sum"] },
                    { "id": "sum", "name": "Sum", "kind": "agent", "prompt": "Sum", "outputSchema": { "type": "object" } }
                ]
            }
        });
        let workflow = Workflow::parse(&task, Some("unused"));
        assert_eq!(workflow.start, "fetch");
        assert_eq!(workflow.steps[0].kind, StepKind::Code);
        assert_eq!(workflow.steps[0].next, vec!["sum".to_string()]);
        assert_eq!(
            workflow.steps[1].output_schema,
            Some(json!({ "type": "object" }))
        );
        assert!(workflow.steps[1].next.is_empty());
    }

    #[test]
    fn a_task_without_a_workflow_runs_its_instruction() {
        let workflow = Workflow::parse(&json!({ "instruction": "noop" }), Some("noop"));
        assert_eq!(workflow.start, "instruction");
        assert_eq!(workflow.steps.len(), 1);
        assert_eq!(workflow.steps[0].name, "Instruction");
        assert_eq!(workflow.steps[0].kind, StepKind::Agent);
        assert_eq!(workflow.steps[0].prompt.as_deref(), Some("noop"));
    }
}
