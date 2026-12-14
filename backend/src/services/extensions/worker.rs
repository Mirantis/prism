//! One worker per enabled extension. Each step runs on the same instance so
//! the extension can keep a connection open between messages.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::time::{Instant, sleep};
use tokio_util::task::AbortOnDropHandle;

use super::engine;
use super::extension_service::{LoadedExtension, extension_props};
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::log_warn;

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

async fn supervise(extension: Arc<LoadedExtension>) {
    let mut delay = Duration::from_secs(1);
    loop {
        event(&extension, "extension worker started");
        let started = Instant::now();
        let Err(err) = run(&extension).await else {
            return;
        };
        event(&extension, "extension worker failed");
        log_warn!("[Extensions] worker {} failed: {err:#}", extension.key());
        if started.elapsed() >= Duration::from_secs(60) {
            delay = Duration::from_secs(1);
        }
        sleep(delay).await;
        delay = (delay * 2).min(Duration::from_secs(60));
    }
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
