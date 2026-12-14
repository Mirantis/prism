use super::*;

fn page(extension_id: &str, page: &str) -> PageEventPayload {
    PageEventPayload {
        extension_id: extension_id.into(),
        page: page.into(),
    }
}

#[tokio::test(start_paused = true)]
async fn a_burst_of_refreshes_reaches_the_clients_once_per_page() {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = heard.clone();
    PAGE_SERVICE.events.on_refresh(move |event| {
        if event.extension_id == "burst" {
            sink.lock().push(event.clone());
        }
    });

    for _ in 0..5 {
        PAGE_SERVICE.refresh("burst", "activity");
    }
    PAGE_SERVICE.refresh("burst", "other");
    tokio::time::sleep(REFRESH_DELAY * 2).await;
    let mut events = heard.lock().clone();
    events.sort_by(|a, b| a.page.cmp(&b.page));
    assert_eq!(
        events,
        vec![page("burst", "activity"), page("burst", "other")]
    );

    PAGE_SERVICE.refresh("burst", "activity");
    tokio::time::sleep(REFRESH_DELAY * 2).await;
    assert_eq!(heard.lock().len(), 3, "a later refresh is heard again");
}

#[test]
fn only_the_first_failed_read_after_a_drawn_page_is_reported() {
    let service = PageService::default();
    assert!(service.first_failure("streak", "activity", true));
    assert!(!service.first_failure("streak", "activity", true));
    assert!(service.first_failure("streak", "other", true));
    assert!(!service.first_failure("streak", "activity", false));
    assert!(service.first_failure("streak", "activity", true));
}
