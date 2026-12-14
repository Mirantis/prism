use std::time::{SystemTime, UNIX_EPOCH};

use prism_extension::{Error, Extension, PageSpec};
use serde_json::json;

struct Clock;

impl Extension for Clock {
    fn render_page(_page: String) -> Result<String, Error> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let time = format!(
            "{:02}:{:02}:{:02} UTC",
            now / 3600 % 24,
            now / 60 % 60,
            now % 60
        );
        Ok(json!({
            "root": "clock",
            "elements": { "clock": { "type": "Text", "props": { "text": time } } }
        })
        .to_string())
    }
}

prism_extension::export!(
    Clock,
    name = "Live clock",
    pages = &[PageSpec {
        name: "clock",
        title: "Live clock",
        refresh_seconds: Some(1),
    }],
);
