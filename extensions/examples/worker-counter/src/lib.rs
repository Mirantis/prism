use std::cell::Cell;

use prism_extension::{Error, ErrorCode, Extension, PageSpec, pages, store};
use serde_json::json;

struct Counter;

impl Extension for Counter {
    fn worker_step() -> Result<u32, Error> {
        thread_local! {
            static TICKS: Cell<u64> = const { Cell::new(0) };
        }
        let ticks = TICKS.get() + 1;
        TICKS.set(ticks);
        store::set("ticks", ticks.to_string().as_bytes())
            .map_err(|message| Error::new(ErrorCode::Internal, message))?;
        pages::refresh("counter")?;
        Ok(1000)
    }

    fn render_page(_page: String) -> Result<String, Error> {
        let ticks = store::get("ticks").unwrap_or_default();
        let text = format!("Worker ticks: {}", String::from_utf8_lossy(&ticks));
        Ok(json!({
            "root": "counter",
            "elements": { "counter": { "type": "Text", "props": { "text": text } } }
        })
        .to_string())
    }
}

prism_extension::export!(
    Counter,
    name = "Worker counter",
    pages = &[PageSpec {
        name: "counter",
        title: "Worker counter",
        refresh_seconds: None,
    }],
    worker = true,
);
