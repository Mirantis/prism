//! The jq expression of an MCP tool check, run in process by `jaq`.

use std::time::Duration;

use jaq_core::load::{Arena, File, Loader};
use jaq_core::{Compiler, Ctx, Vars, data, unwrap_valr};
use jaq_json::Val;
use serde_json::Value;

use super::items::MAX_CHECK_ITEMS;

/// How long one expression may run. `jaq` has no way to stop a running filter, so
/// an expression that loops forever keeps one blocking thread until the process
/// ends. The check that creates the task runs the expression once and is refused
/// when it times out, so only data that first appears later can cause that.
const JQ_TIMEOUT: Duration = Duration::from_secs(10);

/// `env` is left out: it reads the runtime's environment, which holds its secrets.
const WITHHELD_FUNCTIONS: [&str; 1] = ["env"];

/// The values `expression` outputs for `input`, at most one past `MAX_CHECK_ITEMS`.
pub async fn run_jq(expression: &str, input: &Value) -> Result<Vec<Value>, String> {
    let expression = expression.to_string();
    let input = input.to_string();
    let run = tokio::task::spawn_blocking(move || run_blocking(&expression, &input));
    match tokio::time::timeout(JQ_TIMEOUT, run).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("The jq expression stopped unexpectedly".to_string()),
        Err(_) => Err(format!(
            "The jq expression ran longer than {} seconds",
            JQ_TIMEOUT.as_secs()
        )),
    }
}

/// Whether `expression` compiles; the error says why not.
pub fn compiles(expression: &str) -> Result<(), String> {
    compile(expression).map(|_| ())
}

fn compile(expression: &str) -> Result<jaq_core::Filter<data::JustLut<Val>>, String> {
    let program = File {
        code: expression,
        path: (),
    };
    let defs = jaq_core::defs()
        .chain(jaq_std::defs())
        .chain(jaq_json::defs());
    let funs = jaq_core::funs()
        .chain(jaq_std::funs())
        .chain(jaq_json::funs())
        .filter(|(name, _, _)| !WITHHELD_FUNCTIONS.contains(name));
    let loader = Loader::new(defs);
    let arena = Arena::default();
    let modules = loader
        .load(&arena, program)
        .map_err(|errors| format!("The jq expression does not parse: {errors:?}"))?;
    Compiler::default()
        .with_funs(funs)
        .compile(modules)
        .map_err(|errors| format!("The jq expression does not compile: {errors:?}"))
}

fn run_blocking(expression: &str, input: &str) -> Result<Vec<Value>, String> {
    let filter = compile(expression)?;
    let input = jaq_json::read::parse_single(input.as_bytes())
        .map_err(|err| format!("The tool result is not JSON: {err}"))?;
    let ctx = Ctx::<data::JustLut<Val>>::new(&filter.lut, Vars::new([]));
    filter
        .id
        .run((ctx, input))
        .map(unwrap_valr)
        .take(MAX_CHECK_ITEMS + 1)
        .map(|output| {
            let output = output.map_err(|err| format!("The jq expression failed: {err}"))?;
            serde_json::from_str(&output.to_string())
                .map_err(|_| format!("The jq expression output a value that is not JSON: {output}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn outputs_each_value_of_the_expression() {
        let input = json!({ "pull_requests": [
            { "number": 7, "title": "Fix", "draft": false },
            { "number": 8, "title": "WIP", "draft": true },
        ]});
        let out = run_jq(
            ".pull_requests[] | select(.draft | not) | {id: .number, title}",
            &input,
        )
        .await
        .unwrap();
        assert_eq!(out, vec![json!({ "id": 7, "title": "Fix" })]);
    }

    #[tokio::test]
    async fn reports_an_expression_that_does_not_compile_or_fails() {
        assert!(compiles(".[] | {id:").is_err());
        assert!(compiles("undefined_function").is_err());
        let failed = run_jq(".[] | .id", &json!({ "a": 1 })).await.unwrap_err();
        assert!(failed.starts_with("The jq expression failed"), "{failed}");
    }

    #[test]
    fn has_no_access_to_the_environment() {
        assert!(compiles("env").is_err());
        assert!(compiles("$ENV").is_err());
    }

    #[tokio::test]
    async fn stops_reading_one_value_past_the_limit() {
        let out = run_jq("range(1000) | {id: .}", &json!(null)).await.unwrap();
        assert_eq!(out.len(), MAX_CHECK_ITEMS + 1);
    }
}
