//! Extension pages: the web UI pages an extension draws with the generated-UI
//! catalog. Prism renders a page when a client reads it, passes a button press to
//! the extension, and tells every client when a page has new data. A page keeps
//! nothing in the runtime: each read calls the extension again.

use std::collections::HashSet;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use parking_lot::{Mutex, RwLock};
use serde_json::Value;

use super::extension_service::{EXTENSION_SERVICE, LoadedExtension, extension_props};
use super::extension_tools::missing;
use crate::config::CONFIG;
use crate::lib::telemetry::track_event;
use crate::protocol::chat_protocol::{GeneratedUiBlock, PageEventPayload};
use crate::services::generated_ui::generated_ui_schema::parse_page_spec;

/// How long a refresh waits before the clients hear of it, so the refreshes of
/// one burst, such as one per stored item, reach them as one event.
const REFRESH_DELAY: Duration = Duration::from_millis(100);

/// Why a page could not be shown or pressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageError {
    /// No enabled extension declares the page.
    NotFound,
    /// The extension returned an error, or its call failed. The text is for the user.
    Failed(String),
    /// The spec the extension drew breaks the catalog's rules.
    Invalid(Vec<String>),
}

/// Receives each page refresh.
pub type PageRefreshListener = Arc<dyn Fn(&PageEventPayload) + Send + Sync>;

/// The `refresh` events: a page has new data.
#[derive(Default)]
pub struct PageEvents {
    refresh: RwLock<Vec<PageRefreshListener>>,
}

impl PageEvents {
    /// Call `listener` with every page refresh from now on.
    pub fn on_refresh(&self, listener: impl Fn(&PageEventPayload) + Send + Sync + 'static) {
        self.refresh.write().push(Arc::new(listener));
    }

    fn emit(&self, page: &PageEventPayload) {
        let listeners = self.refresh.read().clone();
        for listener in listeners {
            listener(page);
        }
    }
}

#[derive(Default)]
pub struct PageService {
    pub events: PageEvents,
    /// The refreshes that wait for `REFRESH_DELAY`.
    pending: Mutex<HashSet<PageEventPayload>>,
}

/// The pages of one loaded extension whose last read failed.
#[derive(Default)]
pub struct FailingPages(Mutex<HashSet<String>>);

impl FailingPages {
    /// Records whether a read of `page` failed. True for a failed read after a drawn
    /// page, or after no read at all.
    fn first_failure(&self, page: &str, failed: bool) -> bool {
        let mut failing = self.0.lock();
        if failed {
            return failing.insert(page.to_string());
        }
        failing.remove(page);
        false
    }
}

impl PageService {
    /// Draws `page` of the extension keyed `extension_key`.
    pub async fn render(
        &self,
        extension_key: &str,
        page: &str,
    ) -> Result<GeneratedUiBlock, PageError> {
        let extension = page_owner(extension_key, page).ok_or(PageError::NotFound)?;
        let started = Instant::now();
        let rendered = extension
            .run_unreported(None, |instance, _| {
                Box::pin(async move {
                    let guest = instance.bindings.prism_extension_pages().map_err(missing)?;
                    guest.call_render(&mut instance.store, page).await
                })
            })
            .await;
        let (outcome, trap) = match rendered {
            Err(failure) => (Err(PageError::Failed(failure.text)), failure.kind),
            Ok(Err(err)) => (Err(PageError::Failed(err.message)), None),
            Ok(Ok(spec)) => (checked(&spec, &format!("{extension_key}:{page}")), None),
        };
        // Each open copy draws again on every refresh and at its refresh interval, so
        // only the first failed read after a drawn page is an event, a trap included.
        let failure = match &outcome {
            Ok(_) => None,
            Err(PageError::Invalid(_)) => Some("invalid"),
            Err(_) => Some("error"),
        };
        let first = extension
            .failing_pages
            .first_failure(page, failure.is_some());
        let Some(status) = failure.filter(|_| first) else {
            return outcome;
        };
        let mut props = page_props(&extension, page, status, started.elapsed());
        if let Some(kind) = trap {
            props.insert("extension.failure".into(), kind.into());
        }
        track_event(
            "extension page failed",
            Some(&CONFIG.owner_user_id()),
            Some(props),
        );
        outcome
    }

    /// Passes the press of `element_id` on `page` to the extension. Every open copy
    /// of the page draws again afterwards, whatever the call returned.
    pub async fn press(
        &self,
        extension_key: &str,
        page: &str,
        element_id: &str,
    ) -> Result<(), PageError> {
        let extension = page_owner(extension_key, page).ok_or(PageError::NotFound)?;
        let started = Instant::now();
        let pressed = extension
            .run(None, |instance, _| {
                Box::pin(async move {
                    let guest = instance.bindings.prism_extension_pages().map_err(missing)?;
                    guest
                        .call_press(&mut instance.store, page, element_id)
                        .await
                })
            })
            .await;
        self.refresh(extension_key, page);
        let outcome = match pressed {
            Err(failure) => Err(PageError::Failed(failure)),
            Ok(Err(err)) => Err(PageError::Failed(err.message)),
            Ok(Ok(())) => Ok(()),
        };
        let status = if outcome.is_ok() { "success" } else { "error" };
        track_event(
            "extension page pressed",
            Some(&CONFIG.owner_user_id()),
            Some(page_props(&extension, page, status, started.elapsed())),
        );
        outcome
    }

    /// Tells every client that `page` has new data, once `REFRESH_DELAY` has passed.
    pub fn refresh(&self, extension_key: &str, page: &str) {
        let event = PageEventPayload {
            extension_id: extension_key.to_string(),
            page: page.to_string(),
        };
        if !self.pending.lock().insert(event.clone()) {
            return;
        }
        tokio::spawn(async move {
            tokio::time::sleep(REFRESH_DELAY).await;
            PAGE_SERVICE.pending.lock().remove(&event);
            PAGE_SERVICE.events.emit(&event);
        });
    }
}

/// The enabled extension keyed `extension_key`, when its details declare `page`.
fn page_owner(extension_key: &str, page: &str) -> Option<Arc<LoadedExtension>> {
    EXTENSION_SERVICE
        .enabled_extensions()
        .into_iter()
        .find(|extension| extension.key() == extension_key)
        .filter(|extension| {
            extension
                .details
                .pages
                .iter()
                .any(|declared| declared.name == page)
        })
}

/// The spec as a UI with the id `id`, or what breaks the catalog's rules.
fn checked(spec: &str, id: &str) -> Result<GeneratedUiBlock, PageError> {
    let input: Value = serde_json::from_str(spec)
        .map_err(|err| PageError::Invalid(vec![format!("the spec is not JSON: {err}")]))?;
    let parsed = parse_page_spec(&input).map_err(PageError::Invalid)?;
    Ok(parsed.into_block(id.to_string()))
}

fn page_props(
    extension: &LoadedExtension,
    page: &str,
    status: &str,
    elapsed: Duration,
) -> IndexMap<String, String> {
    let mut props = extension_props(&extension.details);
    props.insert("page.name".into(), page.into());
    props.insert("page.status".into(), status.into());
    props.insert("page.elapsed_ms".into(), elapsed.as_millis().to_string());
    props
}

pub static PAGE_SERVICE: LazyLock<PageService> = LazyLock::new(PageService::default);

#[cfg(test)]
#[path = "page_service_tests.rs"]
mod tests;
