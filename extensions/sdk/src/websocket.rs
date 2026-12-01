//! Outbound WebSocket connections. A connection may go only to a host that
//! the extension's details list.

use crate::Error;
use crate::bindings::prism::extension::websocket;
use crate::error::unavailable;
use crate::http::Header;

pub use websocket::Message;

/// A connection to open: the URL and the handshake's headers.
pub struct Connect {
    url: String,
    headers: Vec<Header>,
}

impl Connect {
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push(Header {
            name: name.into(),
            value: value.into(),
        });
        self
    }

    /// Sets `Authorization: Bearer <token>`.
    pub fn bearer(self, token: &str) -> Self {
        self.header("authorization", format!("Bearer {token}"))
    }

    /// Opens the connection.
    pub fn open(self) -> Result<Connection, Error> {
        websocket::connect(&self.url, &self.headers)
            .map(Connection)
            .map_err(unavailable)
    }
}

/// An open `ws` or `wss` connection. Dropping it closes it.
pub struct Connection(websocket::Connection);

impl Connection {
    /// A connection to `url`, opened by [`Connect::open`].
    pub fn connect(url: impl Into<String>) -> Connect {
        Connect {
            url: url.into(),
            headers: Vec::new(),
        }
    }

    pub fn send_text(&self, text: impl Into<String>) -> Result<(), Error> {
        self.send(&Message::Text(text.into()))
    }

    pub fn send_binary(&self, bytes: impl Into<Vec<u8>>) -> Result<(), Error> {
        self.send(&Message::Binary(bytes.into()))
    }

    /// Sends `value` as a text message.
    pub fn send_json(&self, value: &serde_json::Value) -> Result<(), Error> {
        self.send_text(value.to_string())
    }

    /// The next message, waiting at most `timeout_ms`. None when no message
    /// arrived in that time. An error when the connection closed.
    pub fn receive(&self, timeout_ms: u32) -> Result<Option<Message>, Error> {
        self.0.receive(timeout_ms).map_err(unavailable)
    }

    pub fn close(&self) {
        self.0.close();
    }

    fn send(&self, message: &Message) -> Result<(), Error> {
        self.0.send(message).map_err(unavailable)
    }
}
