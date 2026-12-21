use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;

use super::*;
use crate::services::meeting::audio_playback::PlaybackSink;
use crate::services::meeting::audio_stack::{CaptureHandler, LostHandler};

/// A desktop whose microphone a test opens and closes. Whatever it plays is beside the
/// point: the watch never listens to it.
#[derive(Default)]
struct Microphone {
    captured: AtomicBool,
}

#[async_trait]
impl CallAudio for Microphone {
    fn on_capture(&self, _handler: CaptureHandler) -> Unsubscribe {
        Box::new(|| {})
    }

    fn on_lost(&self, _handler: LostHandler) -> Unsubscribe {
        Box::new(|| {})
    }

    fn playback_sink(&self) -> Arc<dyn PlaybackSink> {
        unreachable!("the watch plays nothing")
    }

    async fn is_mic_captured(&self) -> bool {
        self.captured.load(Ordering::SeqCst)
    }

    async fn wait_for_mic_capture(&self, _timeout_ms: u64) -> bool {
        self.is_mic_captured().await
    }

    async fn mic_client(&self) -> Option<String> {
        None
    }
}

/// Runs the watch, and returns how the call ended and how long after the start.
async fn watched(
    microphone: Arc<Microphone>,
    limit: Duration,
    told: Arc<Mutex<Vec<String>>>,
) -> ((CallEndStatus, &'static str), Duration) {
    let started = Instant::now();
    let captured = microphone.captured.load(Ordering::SeqCst);
    let ending = watch_microphone(microphone.as_ref(), captured, limit, |text| {
        told.lock().push(text.to_string())
    })
    .await;
    (ending, started.elapsed())
}

#[tokio::test(start_paused = true)]
async fn hangs_up_two_minutes_after_the_call_app_lets_go_of_the_microphone() {
    let microphone = Arc::new(Microphone::default());
    microphone.captured.store(true, Ordering::SeqCst);
    let told = Arc::new(Mutex::new(Vec::new()));
    let watch = tokio::spawn(watched(
        microphone.clone(),
        Duration::from_secs(3600),
        told.clone(),
    ));
    // Muted for ten minutes: the app keeps the microphone, so the call goes on.
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert!(!watch.is_finished());
    // Another tab keeps playing on the desktop while the call app leaves the call.
    microphone.captured.store(false, Ordering::SeqCst);
    let ((status, reason), after) = watch.await.unwrap();
    assert_eq!(status, CallEndStatus::HungUp);
    assert_eq!(reason, "the call app let go of the microphone");
    assert!(after >= Duration::from_secs(600) + HANG_UP, "{after:?}");
    assert!(
        after <= Duration::from_secs(600) + HANG_UP + 2 * MIC_POLL,
        "{after:?}"
    );
    assert_eq!(*told.lock(), vec![MIC_CLOSED_NOTE.to_string()]);
}

#[tokio::test(start_paused = true)]
async fn stays_in_a_call_whose_app_takes_the_microphone_back() {
    let microphone = Arc::new(Microphone::default());
    microphone.captured.store(true, Ordering::SeqCst);
    let told = Arc::new(Mutex::new(Vec::new()));
    let watch = tokio::spawn(watched(
        microphone.clone(),
        Duration::from_secs(3600),
        told.clone(),
    ));
    tokio::time::sleep(Duration::from_secs(30)).await;
    microphone.captured.store(false, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(60)).await;
    microphone.captured.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert!(!watch.is_finished());
    assert_eq!(
        *told.lock(),
        vec![MIC_CLOSED_NOTE.to_string(), MIC_OPEN_NOTE.to_string()]
    );
    // The time limit still ends it.
    let ((status, _), after) = watch.await.unwrap();
    assert_eq!(status, CallEndStatus::Timeout);
    assert_eq!(after, Duration::from_secs(3600));
}

#[tokio::test(start_paused = true)]
async fn ends_a_call_whose_microphone_no_app_ever_opened() {
    let microphone = Arc::new(Microphone::default());
    let told = Arc::new(Mutex::new(Vec::new()));
    let ((status, reason), after) =
        watched(microphone, Duration::from_secs(3600), told.clone()).await;
    assert_eq!(status, CallEndStatus::HungUp);
    assert_eq!(reason, "no call app used the microphone");
    assert!(
        after >= NEVER_JOINED && after <= NEVER_JOINED + MIC_POLL,
        "{after:?}"
    );
    assert!(told.lock().is_empty());
}

#[tokio::test]
#[serial_test::serial]
async fn refuses_a_call_while_a_voice_chat_or_a_meeting_has_the_voice() {
    assert!(VOICE_SESSION_LOCK.try_acquire(VoiceSessionKind::VoiceChat));
    let refused = CALL_SERVICE
        .join(JoinCallInput {
            user_id: "user-1".into(),
            agent_id: "agent-1".into(),
        })
        .await;
    VOICE_SESSION_LOCK.release(VoiceSessionKind::VoiceChat);
    assert!(!refused.success);
    assert_eq!(
        refused.message,
        "A voice chat or a meeting is running. It has to end before you can speak in a call."
    );
    assert_eq!(CALL_SERVICE.leave().await, "You are not in a call.");
    assert_eq!(VOICE_SESSION_LOCK.holder(), None);
}

#[test]
fn reports_a_program_name_on_one_line_and_bounded() {
    assert_eq!(bounded_app("Chromium\ninput"), "Chromiuminput");
    assert_eq!(bounded_app(&"x".repeat(200)).chars().count(), APP_MAX_CHARS);
}

/// A start that builds one thing, records who holds the voice when that thing is released,
/// and never finishes.
fn stuck_start(released: Arc<Mutex<Option<Option<VoiceSessionKind>>>>) -> Start {
    start_fn(move |_epoch, locals, _stage| {
        Box::pin(async move {
            locals.unsubscribe.push(Box::new(move || {
                *released.lock() = Some(VOICE_SESSION_LOCK.holder());
            }));
            std::future::pending().await
        })
    })
}

async fn idle() {
    for _ in 0..200 {
        if !CALL_SERVICE.is_active() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the call is still active");
}

#[tokio::test]
#[serial_test::serial]
async fn a_join_dropped_while_starting_releases_what_it_built_then_the_voice() {
    let released = Arc::new(Mutex::new(None));
    let join = tokio::spawn(CALL_SERVICE.join_with("user-1".into(), stuck_start(released.clone())));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(VOICE_SESSION_LOCK.holder(), Some(VoiceSessionKind::Call));

    // The turn that called `join_call` is stopped.
    join.abort();
    let _ = join.await;
    idle().await;
    assert_eq!(*released.lock(), Some(Some(VoiceSessionKind::Call)));
    assert_eq!(VOICE_SESSION_LOCK.holder(), None);
}

#[tokio::test]
#[serial_test::serial]
async fn a_leave_while_starting_keeps_the_voice_until_the_start_has_unwound() {
    let released = Arc::new(Mutex::new(None));
    let join = tokio::spawn(CALL_SERVICE.join_with("user-1".into(), stuck_start(released.clone())));
    tokio::time::sleep(Duration::from_millis(20)).await;

    assert_eq!(CALL_SERVICE.leave().await, "Your voice has left the call.");
    let joined = join.await.unwrap();
    assert!(!joined.success);
    assert_eq!(joined.message, "The call was ended while it was starting.");
    // No other call could take the voice while this one still held its devices.
    assert_eq!(*released.lock(), Some(Some(VoiceSessionKind::Call)));
    assert_eq!(VOICE_SESSION_LOCK.holder(), None);
    assert!(!CALL_SERVICE.is_active());
}
