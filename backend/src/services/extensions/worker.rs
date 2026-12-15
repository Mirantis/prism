//! One worker per enabled extension. Each step runs on the same instance so
//! the extension can keep a connection open between messages.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::time::{Instant, sleep};
use tokio_util::task::AbortOnDropHandle;

use super::engine;
use super::extension_service::{LoadedExtension, extension_props};
use crate::config::CONFIG;
use crate::lib::log_redaction::err_json;
use crate::lib::telemetry::track_event;
use crate::{log_debug, log_warn};

/// A run this long counts as a worker that ran: its failure is reported again and the
/// restart delay starts over.
const RAN: Duration = Duration::from_secs(60);

struct Running {
    extension: Arc<LoadedExtension>,
    task: AbortOnDropHandle<()>,
}

#[derive(Default)]
pub struct Workers {
    running: HashMap<String, Running>,
    stopped: bool,
}

impl Workers {
    pub async fn sync(&mut self, loaded: Vec<Arc<LoadedExtension>>) {
        if self.stopped {
            return;
        }
        let mut wanted: HashMap<_, _> = loaded
            .into_iter()
            .filter(|ext| ext.details.worker)
            .map(|ext| (ext.key().to_owned(), ext))
            .collect();
        let stale: Vec<_> = self
            .running
            .iter()
            .filter_map(|(id, running)| {
                if wanted
                    .get(id)
                    .is_some_and(|ext| Arc::ptr_eq(ext, &running.extension))
                {
                    wanted.remove(id);
                    return None;
                }
                Some(id.clone())
            })
            .collect();
        for id in stale {
            self.stop(&id).await;
        }
        for (id, extension) in wanted {
            event(&extension, "extension worker started");
            let task = AbortOnDropHandle::new(tokio::spawn(supervise(extension.clone())));
            self.running.insert(id, Running { extension, task });
        }
    }

    async fn stop(&mut self, id: &str) {
        if let Some(worker) = self.running.remove(id) {
            worker.task.abort();
            let _ = worker.task.await;
            event(&worker.extension, "extension worker stopped");
        }
    }

    pub async fn shutdown(&mut self) {
        self.sync(Vec::new()).await;
        self.stopped = true;
    }
}

fn event(extension: &LoadedExtension, name: &str) {
    track_event(
        name,
        Some(&CONFIG.owner_user_id()),
        Some(extension_props(&extension.details)),
    );
}

/// Runs the worker again after each failure. A worker that keeps failing restarts once a
/// minute, so only a failure after a start or after a run of `RAN` is an event.
async fn supervise(extension: Arc<LoadedExtension>) {
    let mut delay = Duration::from_secs(1);
    let mut failing = false;
    loop {
        let started = Instant::now();
        let Err(err) = run(&extension).await else {
            return;
        };
        let ran = started.elapsed() >= RAN;
        if reports_failure(&mut failing, ran) {
            event(&extension, "extension worker failed");
            log_warn!(
                json!({ "err": err_json(&err) }),
                "[Extensions] worker {} failed",
                extension.key()
            );
        } else {
            log_debug!(
                json!({ "err": err_json(&err) }),
                "[Extensions] worker {} failed again",
                extension.key()
            );
        }
        if ran {
            delay = Duration::from_secs(1);
        }
        sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(60));
    }
}

/// Records a failed run. True when the worker was not failing yet, or `ran` before it failed.
fn reports_failure(failing: &mut bool, ran: bool) -> bool {
    let report = ran || !*failing;
    *failing = true;
    report
}

async fn run(extension: &LoadedExtension) -> anyhow::Result<()> {
    let mut instance = extension.instantiate().await?;

    loop {
        instance.refuel().map_err(|err| instance.describe(err))?;
        let delay = engine::within(
            engine::STEP_DEADLINE,
            instance
                .bindings
                .prism_extension_worker()?
                .call_step(&mut instance.store),
        )
        .await
        .map_err(|err| instance.describe(err))?
        .map_err(|err| anyhow::anyhow!("{}", err.message))?;
        // Bound the rate even when a step returns immediately.
        sleep(Duration::from_millis(u64::from(delay.max(100)))).await;
    }
}

#[cfg(test)]
mod tests {
    use super::reports_failure;

    #[test]
    fn only_a_failure_after_a_start_or_a_long_run_is_reported() {
        let mut failing = false;
        assert!(reports_failure(&mut failing, false), "the first failure");
        assert!(
            !reports_failure(&mut failing, false),
            "a quick restart failing again"
        );
        assert!(!reports_failure(&mut failing, false));
        assert!(
            reports_failure(&mut failing, true),
            "a failure after a long run"
        );
        assert!(!reports_failure(&mut failing, false));
    }
}
