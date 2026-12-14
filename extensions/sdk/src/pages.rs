//! Pages of the web UI. [`PageSpec`](crate::PageSpec) declares each page,
//! [`Extension::render_page`](crate::Extension::render_page) draws it and
//! [`Extension::press_page`](crate::Extension::press_page) handles its buttons.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::Error;
use crate::bindings::prism::extension::page_refresh;

/// Every open copy of `page` draws again. Call it after the page's data has
/// changed, from a tool call, a tool policy check, a trigger poll, a worker step or a command.
/// Never call it from `render_page`, and `press_page` does not need it: Prism
/// draws the page again after every press.
pub fn refresh(page: &str) -> Result<(), Error> {
    page_refresh::refresh(page)
}

/// An image for a page's `Image` element: `bytes` as a `data:` URI.
/// `media_type` is `image/png`, `image/jpeg`, `image/gif` or `image/webp`.
pub fn image(media_type: &str, bytes: &[u8]) -> String {
    format!("data:{media_type};base64,{}", STANDARD.encode(bytes))
}
