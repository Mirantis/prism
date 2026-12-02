//! An event check's jq expression runs in a `prism-server jq-filter` process, so
//! its timeout stops an expression that never ends.

use std::path::Path;
use std::time::{Duration, Instant};

use prism_runtime::services::event_check::jq_filter::run_jq_with;
use serde_json::json;

fn prism_server() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_prism-server"))
}

#[tokio::test]
async fn outputs_each_value_of_the_expression() {
    let input = json!({ "pull_requests": [{ "number": 7 }, { "number": 8 }] });
    let out = run_jq_with(
        prism_server(),
        ".pull_requests[] | {id: .number}",
        &input,
        Duration::from_secs(10),
    )
    .await
    .unwrap();
    assert_eq!(out, vec![json!({ "id": 7 }), json!({ "id": 8 })]);
}

#[tokio::test]
async fn reports_why_the_expression_failed() {
    let failed = run_jq_with(
        prism_server(),
        ".[] | .id",
        &json!({ "a": 1 }),
        Duration::from_secs(10),
    )
    .await
    .unwrap_err();
    assert!(failed.starts_with("The jq expression failed"), "{failed}");
}

#[tokio::test]
async fn the_timeout_stops_an_expression_that_never_ends() {
    let started = Instant::now();
    let failed = run_jq_with(
        prism_server(),
        "last(range(infinite))",
        &json!(null),
        Duration::from_secs(1),
    )
    .await
    .unwrap_err();
    assert!(failed.contains("ran longer than 1 seconds"), "{failed}");
    assert!(started.elapsed() < Duration::from_secs(5));
}
