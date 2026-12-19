use std::sync::Arc;

use futures::StreamExt;
use parking_lot::Mutex;
use tokio::sync::Notify;

use super::*;
use crate::types::StepUsage;

/// What the voice was told: the delegation, the words, and whether to say them now.
type Told = Arc<Mutex<Vec<(Option<String>, String, bool)>>>;

struct Harness {
    backend: Arc<CallBackend>,
    requests: Arc<Mutex<Vec<InvokeRequest>>>,
    told: Told,
    /// Whether each run, as it ran, was spent on the call.
    on_call: Arc<Mutex<Vec<bool>>>,
}

fn step(text: &str) -> InvokeStep {
    InvokeStep {
        text: text.to_string(),
        ..Default::default()
    }
}

/// A backend whose runs answer with `steps`, each run once `gate` lets it when there is one.
fn harness(steps: Vec<InvokeStep>, gate: Option<Arc<Notify>>) -> Harness {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    let on_call = Arc::new(Mutex::new(Vec::new()));
    let spent = on_call.clone();
    let run: CallRunner = Arc::new(move |request| {
        seen.lock().push(request);
        let steps = steps.clone();
        let gate = gate.clone();
        let spent = spent.clone();
        futures::stream::once(async move {
            if let Some(gate) = gate {
                gate.notified().await;
            }
            spent
                .lock()
                .push(crate::lib::spend_context::spent_on_call());
            futures::stream::iter(steps.into_iter().map(anyhow::Ok))
        })
        .flatten()
        .boxed()
    });
    let backend = CallBackend::new(CallBackendOptions {
        user_id: "user-1".into(),
        agent_id: "agent-1".into(),
        session_instructions: "# Live Call".into(),
        request_id: "call-request-1".into(),
        run,
    });
    let told: Told = Arc::new(Mutex::new(Vec::new()));
    let record = told.clone();
    backend.attach(Arc::new(move |id: Option<&str>, text: &str, say: bool| {
        record
            .lock()
            .push((id.map(str::to_string), text.to_string(), say));
    }));
    Harness {
        backend,
        requests,
        told,
        on_call,
    }
}

impl Harness {
    async fn answered(&self, count: usize) {
        for _ in 0..200 {
            if self.told.lock().iter().filter(|(_, _, say)| *say).count() >= count {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the backend gave {count} answer(s): {:?}", self.told.lock());
    }

    fn prompt(&self, index: usize) -> String {
        self.requests.lock()[index].prompt.clone()
    }
}

#[tokio::test(start_paused = true)]
async fn highlights_the_words_said_by_the_hand_over_and_not_a_remark_after_it() {
    let h = harness(vec![step("Done.")], None);
    h.backend.hear(false, "Check COBALT391.", Some(200.0));
    h.backend.delegated("del_1", Some(810.0));
    // Said during the grace period, under two seconds after the request.
    h.backend.hear(false, " Ignore SIDECHAT820.", Some(920.0));
    h.answered(1).await;

    let prompt = h.prompt(0);
    assert!(
        prompt.ends_with("The last thing they said: \"Check COBALT391.\""),
        "{prompt}"
    );
    assert!(prompt.contains("[0:00] Them: Check COBALT391.\n[0:00] Them: Ignore SIDECHAT820."));
    assert!(prompt.contains("Your voice handed over a request at 0:00"));
}

#[tokio::test(start_paused = true)]
async fn highlights_only_the_fragments_by_the_hand_over_when_they_arrive_together() {
    let h = harness(vec![step("Done.")], None);
    // The transcript trails the audio: both fragments arrive after the hand-over.
    h.backend.delegated("del_1", Some(810.0));
    h.backend.hear(false, "Check COBALT391.", Some(200.0));
    h.backend.hear(false, " Ignore SIDECHAT820.", Some(920.0));
    h.answered(1).await;
    assert!(
        h.prompt(0)
            .ends_with("The last thing they said: \"Check COBALT391.\"")
    );
}

#[tokio::test(start_paused = true)]
async fn highlights_nothing_said_only_after_the_hand_over() {
    let h = harness(vec![step("Done.")], None);
    h.backend.delegated("del_1", Some(810.0));
    h.backend.hear(false, "Ignore SIDECHAT820.", Some(920.0));
    h.answered(1).await;
    assert!(!h.prompt(0).contains("The last thing they said"));
}

#[tokio::test(start_paused = true)]
async fn highlights_the_last_line_said_when_the_times_are_unknown() {
    let h = harness(vec![step("Done.")], None);
    h.backend.hear(false, "What is on my calendar?", None);
    h.backend.hear(true, "Let me look.", None);
    h.backend.hear(false, "Tomorrow, I mean.", None);
    h.backend.delegated("del_1", None);
    h.answered(1).await;
    let prompt = h.prompt(0);
    assert!(prompt.ends_with("The last thing they said: \"Tomorrow, I mean.\""));
    assert!(
        prompt
            .contains("Them: What is on my calendar?\nYou: Let me look.\nThem: Tomorrow, I mean.")
    );
}

#[tokio::test(start_paused = true)]
async fn bounds_a_transcript_that_is_one_long_line() {
    let h = harness(vec![step("Done.")], None);
    for i in 0..400 {
        h.backend.hear(
            false,
            &format!("word{i:04} {}", "x".repeat(60)),
            Some(i as f64 * 100.0),
        );
    }
    h.backend.hear(false, &"y".repeat(20_000), Some(40_000.0));
    h.backend.delegated("del_1", Some(41_000.0));
    h.answered(1).await;
    let prompt = h.prompt(0);
    assert!(
        prompt.len() < TRANSCRIPT_MAX_CHARS + 2_000,
        "{}",
        prompt.len()
    );
    assert!(!prompt.contains("word0000"));
}

#[tokio::test(start_paused = true)]
async fn runs_each_request_as_a_call_run_spent_on_the_call_and_answers_it_by_its_id() {
    let h = harness(
        vec![
            step("Looking at the calendar."),
            InvokeStep {
                usage: Some(StepUsage {
                    input_tokens: 900,
                    output_tokens: 30,
                    ..Default::default()
                }),
                ..step("You have two meetings tomorrow.")
            },
        ],
        None,
    );
    h.backend.hear(false, "What is on tomorrow?", Some(100.0));
    h.backend.delegated("del_1", Some(1_500.0));
    h.answered(1).await;

    let request = h.requests.lock()[0].clone();
    assert_eq!(request.mode, InvokeMode::Call);
    assert_eq!(request.session_instructions.as_deref(), Some("# Live Call"));
    assert_eq!(request.request_id.as_deref(), Some("call-request-1"));
    assert_eq!(request.search_scope_limit, SearchScope::Current);
    assert_eq!(request.thread_id, None);
    assert_eq!(*h.on_call.lock(), vec![true]);
    assert_eq!(
        request.prompt_source,
        Some(crate::types::PromptSource::Person)
    );
    assert_eq!(
        *h.told.lock(),
        vec![
            (
                Some("del_1".into()),
                "Looking at the calendar.".into(),
                false
            ),
            (
                Some("del_1".into()),
                "You have two meetings tomorrow.".into(),
                true
            ),
        ]
    );
    let stats = h.backend.statistics();
    assert_eq!(
        (stats.delegations, stats.input_tokens, stats.output_tokens),
        (1, 900, 30)
    );
}

#[tokio::test(start_paused = true)]
async fn serves_requests_one_at_a_time_in_order_and_reminds_each_of_earlier_answers() {
    let gate = Arc::new(Notify::new());
    let h = harness(vec![step("Done.")], Some(gate.clone()));
    h.backend.hear(false, "First.", Some(0.0));
    h.backend.delegated("del_1", Some(500.0));
    h.backend.hear(false, "Second.", Some(3_000.0));
    h.backend.delegated("del_2", Some(3_500.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(h.requests.lock().len(), 1);
    assert_eq!(
        h.told.lock()[0],
        (
            Some("del_2".into()),
            "Your backend is still on the previous request; this one is next.".into(),
            false
        )
    );
    gate.notify_one();
    h.answered(1).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    gate.notify_one();
    h.answered(2).await;
    assert!(
        h.prompt(1)
            .contains("What you answered earlier in this call, oldest first:\n- [0:00] Done."),
        "{}",
        h.prompt(1)
    );
    assert!(
        h.prompt(1)
            .ends_with("The last thing they said: \"Second.\"")
    );
}

#[tokio::test(start_paused = true)]
async fn separates_consecutive_requests_without_timestamps() {
    let h = harness(vec![step("Done.")], None);
    h.backend.hear(false, "First.", None);
    h.backend.delegated("del_1", None);
    h.backend.hear(false, "Second.", None);
    h.backend.delegated("del_2", None);
    h.backend.hear(false, "A later remark.", None);
    h.answered(2).await;

    assert!(
        h.prompt(0)
            .ends_with("The last thing they said: \"First.\"")
    );
    assert!(
        h.prompt(1)
            .ends_with("The last thing they said: \"Second.\"")
    );
    assert!(h.prompt(1).contains("Them: First.\nThem: Second."));
}

#[tokio::test(start_paused = true)]
async fn separates_untimed_words_even_when_the_voice_times_its_handovers() {
    let h = harness(vec![step("Done.")], None);
    h.backend.hear(false, "First.", Some(0.0));
    h.backend.delegated("del_1", Some(200.0));
    h.backend.hear(false, "Second.", None);
    h.backend.delegated("del_2", Some(600.0));
    h.backend.hear(false, "A later remark.", None);
    h.backend.hear(false, " And another.", Some(800.0));
    h.answered(2).await;

    assert!(
        h.prompt(0)
            .ends_with("The last thing they said: \"First.\"")
    );
    assert!(
        h.prompt(1)
            .ends_with("The last thing they said: \"Second.\"")
    );
}

#[tokio::test(start_paused = true)]
async fn keeps_a_queued_request_and_its_late_words_when_the_live_transcript_rolls_over() {
    let gate = Arc::new(Notify::new());
    let h = harness(vec![step("Done.")], Some(gate.clone()));
    h.backend.hear(false, "First.", Some(50.0));
    h.backend.delegated("del_1", Some(100.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.backend.hear(false, "Check the", Some(1100.0));
    h.backend.delegated("del_2", Some(1600.0));
    tokio::time::sleep(Duration::from_millis(100)).await;
    h.backend.hear(false, " calendar.", Some(1400.0));
    tokio::time::sleep(Duration::from_millis(500)).await;
    h.backend
        .hear(false, &"x".repeat(TRANSCRIPT_MAX_CHARS + 1), Some(2000.0));
    assert_eq!(h.requests.lock().len(), 1);
    gate.notify_one();
    h.answered(1).await;
    assert_eq!(h.requests.lock().len(), 2);
    assert!(
        h.prompt(1)
            .ends_with("The last thing they said: \"Check the calendar.\"")
    );
    assert!(h.prompt(1).contains("[0:00] Done."));
    assert!(!h.prompt(1).contains("xxxx"));
    gate.notify_one();
    h.answered(2).await;
}

#[tokio::test(start_paused = true)]
async fn says_a_plain_failure_and_never_the_runs_error_text() {
    let h = harness(
        vec![InvokeStep {
            error: Some(crate::types::InvokeError {
                kind: crate::types::InvokeErrorType::Generic,
                detail: Some("ThrottlingException".into()),
            }),
            ..step("Bedrock refused: ThrottlingException on us.anthropic.model")
        }],
        None,
    );
    h.backend.hear(false, "Deploy it.", Some(0.0));
    h.backend.delegated("del_1", Some(100.0));
    h.answered(1).await;
    assert_eq!(
        *h.told.lock(),
        vec![(Some("del_1".into()), FAILED_ANSWER.to_string(), true)]
    );
}

#[tokio::test(start_paused = true)]
async fn answers_a_request_of_the_runtimes_own_with_no_delegation() {
    let h = harness(vec![step("Signed in. Carrying on.")], None);
    h.backend
        .ask("Your user finished helping on the computer.".into());
    h.answered(1).await;
    assert!(h.prompt(0).ends_with(
        "The request, from the runtime rather than from anyone speaking: Your user finished helping on the computer."
    ));
    assert_eq!(h.told.lock()[0].0, None);
}

#[tokio::test(start_paused = true)]
async fn says_nothing_and_runs_nothing_more_once_stopped() {
    let gate = Arc::new(Notify::new());
    let h = harness(vec![step("Done.")], Some(gate.clone()));
    h.backend.delegated("del_1", Some(0.0));
    h.backend.delegated("del_2", Some(10.0));
    tokio::time::sleep(Duration::from_secs(1)).await;
    h.backend.stop_all();
    gate.notify_one();
    tokio::time::sleep(Duration::from_secs(2)).await;
    h.backend.delegated("del_3", Some(20.0));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(h.requests.lock().len(), 1);
    assert!(
        h.requests.lock()[0]
            .abort_signal
            .as_ref()
            .unwrap()
            .is_cancelled()
    );
    assert!(!h.told.lock().iter().any(|(_, _, say)| *say));
}

#[test]
fn cuts_a_long_answer_at_a_sentence() {
    let long = format!(
        "{} Then more. {}",
        "A sentence. ".repeat(100),
        "z".repeat(1_000)
    );
    let spoken = cut(&long);
    assert!(spoken.chars().count() <= ANSWER_MAX_CHARS);
    assert!(spoken.ends_with('.'));
    assert_eq!(cut("Short."), "Short.");
}
