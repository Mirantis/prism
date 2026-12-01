//! The Realtime API connection and its server events.

use prism_extension::websocket::{Connection, Message};
use prism_extension::{Error, ErrorCode, require_env};
use serde_json::Value;

const DEFAULT_BASE_URL: &str = "wss://api.openai.com/v1/realtime";

/// Opens a connection with `query` on the URL.
pub(crate) fn connect(query: &str) -> Result<Connection, Error> {
    let base_url =
        std::env::var("OPENAI_COMPATIBLE_REALTIME_URL").unwrap_or_else(|_| DEFAULT_BASE_URL.into());
    let key = require_env("OPENAI_API_KEY")?;
    Connection::connect(format!("{base_url}?{query}"))
        .bearer(&key)
        .open()
}

/// The next server event, as JSON. None when no text message arrived.
pub(crate) fn receive(connection: &Connection, timeout_ms: u32) -> Result<Option<Value>, Error> {
    let Some(Message::Text(text)) = connection.receive(timeout_ms)? else {
        return Ok(None);
    };
    serde_json::from_str(&text).map(Some).map_err(|error| {
        Error::new(
            ErrorCode::Internal,
            format!("invalid server event: {error}"),
        )
    })
}

/// The error an `error` server event reports.
pub(crate) fn error(event: &Value) -> Error {
    let message = event["error"]["message"]
        .as_str()
        .unwrap_or("unknown error");
    Error::new(ErrorCode::Internal, message)
}
