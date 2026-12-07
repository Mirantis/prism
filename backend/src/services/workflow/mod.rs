//! A scheduled task's workflow: the steps a run goes through. A code step is
//! JavaScript the runtime runs with no model call (`code_step`); an agent step is
//! one agent turn on its prompt. A task stored without a workflow runs one agent
//! step on its instruction.

pub mod code_step;

use std::collections::{HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::support::js;

/// The steps one run may take, loops included. The run fails at the next one.
pub const MAX_STEPS_PER_RUN: u32 = 50;
/// The largest output a step may hand to the next one.
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024;
/// The id and name of the one step of a task stored without a workflow.
const INSTRUCTION_STEP_ID: &str = "instruction";
const INSTRUCTION_STEP_NAME: &str = "Instruction";
/// The value of `next` that ends the run.
pub const END: &str = "end";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowStep {
    pub id: String,
    pub name: String,
    pub kind: StepKind,
    /// A code step's JavaScript: the body of an async function.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// An agent step's prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// A JSON schema an agent step's output matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// The steps this one may go to; none ends the run.
    #[serde(default)]
    pub next: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Workflow {
    pub start: String,
    pub steps: Vec<WorkflowStep>,
}

impl Workflow {
    /// The workflow of a task stored without one: one agent step on `instruction`.
    pub fn single(instruction: &str) -> Workflow {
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

    /// The stored workflow, if the task has one.
    pub fn from_stored(stored: Option<&str>) -> Option<Workflow> {
        serde_json::from_str(stored?).ok()
    }

    /// The workflow a task runs: its stored one, else one agent step on its instruction.
    pub fn of_task(stored: Option<&str>, instruction: &str) -> Workflow {
        Workflow::from_stored(stored).unwrap_or_else(|| Workflow::single(instruction))
    }

    pub fn stored(&self) -> String {
        serde_json::to_string(self).expect("a workflow serializes")
    }

    /// The workflow `input` describes, or why it cannot be one.
    pub fn from_input(input: Value) -> Result<Workflow, String> {
        let workflow: Workflow =
            serde_json::from_value(input).map_err(|err| format!("Invalid workflow: {err}"))?;
        workflow.check()?;
        Ok(workflow)
    }

    pub fn step(&self, id: &str) -> Option<&WorkflowStep> {
        self.steps.iter().find(|step| step.id == id)
    }

    pub fn code_steps(&self) -> usize {
        self.steps
            .iter()
            .filter(|step| step.kind == StepKind::Code)
            .count()
    }

    fn check(&self) -> Result<(), String> {
        if self.steps.is_empty() {
            return Err("A workflow needs at least one step".to_string());
        }
        if self.steps.len() > MAX_STEPS_PER_RUN as usize {
            return Err(format!("A workflow has at most {MAX_STEPS_PER_RUN} steps"));
        }
        let mut ids = HashSet::new();
        for step in &self.steps {
            let valid_id = !step.id.is_empty()
                && step.id != END
                && step
                    .id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if !valid_id {
                return Err(format!(
                    "Step id \"{}\" must use only letters, digits, _ and -, and not be \"{END}\"",
                    step.id
                ));
            }
            if !ids.insert(step.id.as_str()) {
                return Err(format!("Two steps have the id \"{}\"", step.id));
            }
            if js::trim(&step.name).is_empty() {
                return Err(format!("Step \"{}\" needs a name", step.id));
            }
        }
        if !ids.contains(self.start.as_str()) {
            return Err(format!("The start step \"{}\" does not exist", self.start));
        }
        for step in &self.steps {
            check_step(step, &ids)?;
        }
        let reached = self.reachable();
        if let Some(step) = self
            .steps
            .iter()
            .find(|step| !reached.contains(step.id.as_str()))
        {
            return Err(format!(
                "Step \"{}\" cannot be reached from the start step",
                step.id
            ));
        }
        Ok(())
    }

    fn reachable(&self) -> HashSet<&str> {
        let mut reached = HashSet::from([self.start.as_str()]);
        let mut queue = VecDeque::from([self.start.as_str()]);
        while let Some(id) = queue.pop_front() {
            for next in self
                .step(id)
                .map(|step| step.next.as_slice())
                .unwrap_or_default()
            {
                if reached.insert(next.as_str()) {
                    queue.push_back(next.as_str());
                }
            }
        }
        reached
    }
}

fn check_step(step: &WorkflowStep, ids: &HashSet<&str>) -> Result<(), String> {
    let id = &step.id;
    let mut seen = HashSet::new();
    for next in &step.next {
        if !ids.contains(next.as_str()) {
            return Err(format!(
                "Step \"{id}\" goes to \"{next}\", which does not exist"
            ));
        }
        if !seen.insert(next.as_str()) {
            return Err(format!("Step \"{id}\" lists \"{next}\" twice in next"));
        }
    }
    match step.kind {
        StepKind::Code => {
            if step.prompt.is_some() || step.output_schema.is_some() {
                return Err(format!(
                    "Code step \"{id}\" takes code, not a prompt or an outputSchema"
                ));
            }
            let code = step.code.as_deref().unwrap_or_default();
            if js::trim(code).is_empty() {
                return Err(format!("Code step \"{id}\" needs code"));
            }
            if let Some(error) = code_step::compile_error(code) {
                return Err(format!(
                    "The code of step \"{id}\" does not compile: {error}"
                ));
            }
        }
        StepKind::Agent => {
            if step.code.is_some() {
                return Err(format!("Agent step \"{id}\" takes a prompt, not code"));
            }
            if js::trim(step.prompt.as_deref().unwrap_or_default()).is_empty() {
                return Err(format!("Agent step \"{id}\" needs a prompt"));
            }
            if step.next.len() > 1 {
                return Err(format!(
                    "Agent step \"{id}\" can go to one step at most; a code step chooses between steps"
                ));
            }
            if let Some(schema) = &step.output_schema {
                jsonschema::validator_for(schema).map_err(|err| {
                    format!("The outputSchema of step \"{id}\" is not a JSON schema: {err}")
                })?;
            }
        }
    }
    Ok(())
}

/// The data a run hands from step to step: the new items of a task triggered by
/// event, and the last output of each step that ran.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunState {
    pub trigger: Value,
    pub steps: Map<String, Value>,
}

impl RunState {
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("a run state serializes")
    }
}

/// Where a run is, as its `pending_work` row keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunProgress {
    /// The step that runs next, or that a restart stopped.
    pub step: String,
    pub state: RunState,
    pub steps_run: u32,
    /// Whether the current code step did something a second run of it would repeat.
    pub acted: bool,
    /// Whether a step that already finished did something a second run would repeat,
    /// so a failed run gives up its items rather than run them again.
    #[serde(default)]
    pub run_acted: bool,
    /// The ids of the items an event task's run is for. A resumed run marks only these
    /// handled: items a check recorded since stay pending for the next run.
    #[serde(default)]
    pub item_ids: Vec<String>,
}

/// The step after `step`, given the `next` its code returned: one of its `next`
/// steps, or `None` to end the run. A step with one or no `next` step may leave it out.
pub fn next_step(step: &WorkflowStep, chosen: Option<&str>) -> Result<Option<String>, String> {
    match chosen {
        Some(END) => Ok(None),
        Some(id) if step.next.iter().any(|next| next == id) => Ok(Some(id.to_string())),
        Some(id) => Err(format!(
            "Step \"{}\" returned next \"{id}\", which is not one of its next steps ({})",
            step.id,
            if step.next.is_empty() {
                END.to_string()
            } else {
                format!("{}, {END}", step.next.join(", "))
            }
        )),
        None if step.next.len() <= 1 => Ok(step.next.first().cloned()),
        None => Err(format!(
            "Step \"{}\" has several next steps, so its code must return one as next",
            step.id
        )),
    }
}

/// Why `output` cannot be a step's output, if it cannot: it is too large.
pub fn output_refusal(step: &WorkflowStep, output: &Value) -> Option<String> {
    let size = output.to_string().len();
    (size > MAX_OUTPUT_BYTES).then(|| {
        format!(
            "Step \"{}\" output {} KB; a step output is at most {} KB",
            step.id,
            size / 1024,
            MAX_OUTPUT_BYTES / 1024
        )
    })
}

/// An agent step's output from its final text: the text, or with an `outputSchema`
/// the JSON value the text holds, which has to match the schema.
pub fn agent_output(step: &WorkflowStep, text: &str) -> Result<Value, String> {
    let Some(schema) = &step.output_schema else {
        return Ok(Value::String(text.to_string()));
    };
    let json = js::trim(text);
    let json = json
        .strip_prefix("```json")
        .or_else(|| json.strip_prefix("```"))
        .and_then(|rest| rest.strip_suffix("```"))
        .map(js::trim)
        .unwrap_or(json);
    let value: Value = serde_json::from_str(json).map_err(|_| {
        format!(
            "Step \"{}\" ended without a JSON value that matches its outputSchema",
            step.id
        )
    })?;
    let validator = jsonschema::validator_for(schema).map_err(|err| err.to_string())?;
    if let Some(error) = validator.iter_errors(&value).next() {
        return Err(format!(
            "The output of step \"{}\" does not match its outputSchema: {error}",
            step.id
        ));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn workflow(steps: Value) -> Result<Workflow, String> {
        Workflow::from_input(json!({ "start": "fetch", "steps": steps }))
    }

    fn fetch_then_summarize() -> Value {
        json!([
            { "id": "fetch", "name": "Fetch", "kind": "code", "code": "return { next: 'summarize', output: [1] };", "next": ["summarize"] },
            { "id": "summarize", "name": "Summarize", "kind": "agent", "prompt": "Summarize", "outputSchema": { "type": "object", "required": ["text"] } }
        ])
    }

    #[test]
    fn accepts_a_graph_whose_steps_all_hang_together() {
        let parsed = workflow(fetch_then_summarize()).unwrap();
        assert_eq!(parsed.code_steps(), 1);
        assert_eq!(Workflow::from_stored(Some(&parsed.stored())), Some(parsed));
    }

    #[test]
    fn refuses_a_graph_that_does_not_hang_together() {
        let refused = |steps: Value, why: &str| {
            let error = workflow(steps).unwrap_err();
            assert!(error.contains(why), "{error}");
        };
        refused(json!([]), "at least one step");
        refused(
            json!([{ "id": "fetch", "name": "A", "kind": "agent", "prompt": "x", "next": ["gone"] }]),
            "\"gone\", which does not exist",
        );
        refused(
            json!([
                { "id": "fetch", "name": "A", "kind": "agent", "prompt": "x" },
                { "id": "lost", "name": "B", "kind": "agent", "prompt": "y" }
            ]),
            "\"lost\" cannot be reached",
        );
        refused(
            json!([
                { "id": "fetch", "name": "A", "kind": "agent", "prompt": "x", "next": ["a", "b"] },
                { "id": "a", "name": "B", "kind": "agent", "prompt": "y" },
                { "id": "b", "name": "C", "kind": "agent", "prompt": "z" }
            ]),
            "can go to one step at most",
        );
        refused(
            json!([{ "id": "fetch", "name": "A", "kind": "code", "code": "return {" }]),
            "does not compile",
        );
        refused(
            json!([{ "id": "end", "name": "A", "kind": "agent", "prompt": "x" }]),
            "must use only letters",
        );
    }

    #[test]
    fn a_task_without_a_workflow_is_one_agent_step_on_its_instruction() {
        let single = Workflow::of_task(None, "Post the weather");
        assert_eq!(single.steps.len(), 1);
        assert_eq!(single.steps[0].kind, StepKind::Agent);
        assert_eq!(single.steps[0].prompt.as_deref(), Some("Post the weather"));
    }

    #[test]
    fn next_is_one_of_the_steps_next_steps_or_the_end() {
        let parsed = workflow(fetch_then_summarize()).unwrap();
        let fetch = parsed.step("fetch").unwrap();
        assert_eq!(
            next_step(fetch, None).unwrap(),
            Some("summarize".to_string())
        );
        assert_eq!(next_step(fetch, Some("end")).unwrap(), None);
        assert!(next_step(fetch, Some("other")).is_err());
        let summarize = parsed.step("summarize").unwrap();
        assert_eq!(next_step(summarize, None).unwrap(), None);
    }

    #[test]
    fn an_agent_output_with_a_schema_is_json_that_matches_it() {
        let parsed = workflow(fetch_then_summarize()).unwrap();
        let summarize = parsed.step("summarize").unwrap();
        assert_eq!(
            agent_output(summarize, "```json\n{\"text\": \"ok\"}\n```").unwrap(),
            json!({ "text": "ok" })
        );
        assert!(
            agent_output(summarize, "{}")
                .unwrap_err()
                .contains("does not match")
        );
        assert!(
            agent_output(summarize, "Done.")
                .unwrap_err()
                .contains("without a JSON value")
        );
        let fetch = Workflow::single("x");
        assert_eq!(
            agent_output(&fetch.steps[0], "Done.").unwrap(),
            json!("Done.")
        );
    }
}
