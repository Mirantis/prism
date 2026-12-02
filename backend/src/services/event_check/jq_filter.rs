//! The jq expression of an MCP tool check, run by `jaq` in a child process
//! (`prism-server jq-filter`).
//!
//! `jaq` has no way to stop a running filter, and an expression such as
//! `[range(1e15)] | length` loops or allocates for as long as it runs. In a child
//! process the timeout kills it, and on Linux an address-space limit stops it
//! sooner, so a runaway filter costs the runtime neither a thread nor its memory.

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use jaq_core::load::{Arena, File, Loader};
use jaq_core::{Compiler, Ctx, Vars, data, unwrap_valr};
use jaq_json::Val;
use serde_json::Value;
use tokio::io::AsyncWriteExt;

use super::items::MAX_CHECK_ITEMS;

/// `prism-server jq-filter <expression>`: reads the input JSON on stdin and prints
/// each output value on its own line.
pub const JQ_SUBCOMMAND: &str = "jq-filter";

/// How long one expression may run before its process is killed.
const JQ_TIMEOUT: Duration = Duration::from_secs(10);

/// The address space the filter's process may use on Linux. The tool result it
/// reads is a few MB at most.
#[cfg(target_os = "linux")]
const JQ_MEMORY_BYTES: libc::rlim_t = 1024 * 1024 * 1024;

/// `env` is left out: it reads the runtime's environment, which holds its secrets.
/// The filter's process also starts with an empty environment.
const WITHHELD_FUNCTIONS: [&str; 1] = ["env"];

/// The values `expression` outputs for `input`, at most one past `MAX_CHECK_ITEMS`.
pub async fn run_jq(expression: &str, input: &Value) -> Result<Vec<Value>, String> {
    let exe = std::env::current_exe()
        .map_err(|err| format!("The jq expression could not start: {err}"))?;
    run_jq_with(&exe, expression, input, JQ_TIMEOUT).await
}

/// `run_jq` with the `prism-server` executable that runs the filter and its
/// timeout given, so a test can pass the built binary.
pub async fn run_jq_with(
    exe: &Path,
    expression: &str,
    input: &Value,
    timeout: Duration,
) -> Result<Vec<Value>, String> {
    let mut child = tokio::process::Command::new(exe)
        .arg(JQ_SUBCOMMAND)
        .arg(expression)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("The jq expression could not start: {err}"))?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    let input = input.to_string();
    let run = async move {
        // A filter that never reads its input still exits; its closed pipe is no error.
        let _ = stdin.write_all(input.as_bytes()).await;
        drop(stdin);
        child.wait_with_output().await
    };
    // On timeout `run` is dropped with the child, and `kill_on_drop` kills it.
    let output = match tokio::time::timeout(timeout, run).await {
        Ok(Ok(output)) => output,
        Ok(Err(err)) => return Err(format!("The jq expression could not run: {err}")),
        Err(_) => {
            return Err(format!(
                "The jq expression ran longer than {} seconds",
                timeout.as_secs()
            ));
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = crate::support::js::trim(&stderr);
        return Err(if reason.is_empty() {
            "The jq expression stopped unexpectedly; it may have used too much memory".to_string()
        } else {
            crate::support::js::slice16(reason, 0, 500).to_string()
        });
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .map_err(|_| "The jq expression output a value that is not JSON".to_string())
        })
        .collect()
}

/// The `jq-filter` subcommand. Returns the process's exit code.
pub fn run_subcommand(args: &[String]) -> i32 {
    let [expression] = args else {
        eprintln!("usage: prism-server {JQ_SUBCOMMAND} <expression> < input.json");
        return 2;
    };
    #[cfg(target_os = "linux")]
    {
        let limit = libc::rlimit {
            rlim_cur: JQ_MEMORY_BYTES,
            rlim_max: JQ_MEMORY_BYTES,
        };
        // SAFETY: setrlimit reads the struct it is given and changes only this process.
        unsafe { libc::setrlimit(libc::RLIMIT_AS, &limit) };
    }
    let mut input = String::new();
    if let Err(err) = std::io::stdin().read_to_string(&mut input) {
        eprintln!("The tool result could not be read: {err}");
        return 1;
    }
    match run_blocking(expression, &input) {
        Ok(values) => {
            let mut stdout = std::io::stdout().lock();
            for value in values {
                if writeln!(stdout, "{value}").is_err() {
                    return 1;
                }
            }
            0
        }
        Err(reason) => {
            eprintln!("{reason}");
            1
        }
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

    #[test]
    fn outputs_each_value_of_the_expression() {
        let input = json!({ "pull_requests": [
            { "number": 7, "title": "Fix", "draft": false },
            { "number": 8, "title": "WIP", "draft": true },
        ]});
        let out = run_blocking(
            ".pull_requests[] | select(.draft | not) | {id: .number, title}",
            &input.to_string(),
        )
        .unwrap();
        assert_eq!(out, vec![json!({ "id": 7, "title": "Fix" })]);
    }

    #[test]
    fn reports_an_expression_that_does_not_compile_or_fails() {
        assert!(compiles(".[] | {id:").is_err());
        assert!(compiles("undefined_function").is_err());
        let failed = run_blocking(".[] | .id", "{\"a\": 1}").unwrap_err();
        assert!(failed.starts_with("The jq expression failed"), "{failed}");
    }

    #[test]
    fn has_no_access_to_the_environment() {
        assert!(compiles("env").is_err());
        assert!(compiles("$ENV").is_err());
    }

    #[test]
    fn stops_reading_one_value_past_the_limit() {
        let out = run_blocking("range(1000) | {id: .}", "null").unwrap();
        assert_eq!(out.len(), MAX_CHECK_ITEMS + 1);
    }
}
