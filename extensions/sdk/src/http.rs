//! Outbound HTTP. A request may go only to a host that the extension's
//! details list. Every failure is an [`Error`] that an extension can return
//! as it is.

use serde::de::DeserializeOwned;

use crate::bindings::prism::extension::http;
use crate::error::unavailable;
use crate::{Error, ErrorCode};

pub use http::Header;

/// The longest part of a response body that [`Response::error_for_status`]
/// puts in its message.
const ERROR_BODY_CHARS: usize = 500;

pub struct Request(http::Request);

impl Request {
    pub fn new(method: &str, url: impl Into<String>) -> Self {
        Self(http::Request {
            method: method.into(),
            url: url.into(),
            headers: Vec::new(),
            body: None,
            timeout_ms: None,
        })
    }

    pub fn get(url: impl Into<String>) -> Self {
        Self::new("GET", url)
    }

    pub fn post(url: impl Into<String>) -> Self {
        Self::new("POST", url)
    }

    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.0.headers.push(Header {
            name: name.into(),
            value: value.into(),
        });
        self
    }

    /// Sets `Authorization: Bearer <token>`.
    pub fn bearer(self, token: &str) -> Self {
        self.header("authorization", format!("Bearer {token}"))
    }

    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.0.body = Some(body.into());
        self
    }

    /// Sets a JSON body and its content type.
    pub fn json(self, value: &serde_json::Value) -> Self {
        self.header("content-type", "application/json")
            .body(value.to_string())
    }

    /// The time limit for the whole request. Prism applies its own limit
    /// otherwise.
    pub fn timeout_ms(mut self, timeout_ms: u32) -> Self {
        self.0.timeout_ms = Some(timeout_ms);
        self
    }

    /// Sends the request and returns when the response headers arrive.
    pub fn send(self) -> Result<Response, Error> {
        http::send(&self.0).map(Response).map_err(unavailable)
    }
}

pub struct Response(http::Response);

impl Response {
    pub fn status(&self) -> u16 {
        self.0.status()
    }

    pub fn headers(&self) -> Vec<Header> {
        self.0.headers()
    }

    /// The value of the first header named `name`, in any case.
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers()
            .into_iter()
            .find(|header| header.name.eq_ignore_ascii_case(name))
            .map(|header| header.value)
    }

    /// The response when its status is 2xx, else an error whose code
    /// matches the status and whose message has the start of the body.
    pub fn error_for_status(self) -> Result<Self, Error> {
        let status = self.status();
        if (200..300).contains(&status) {
            return Ok(self);
        }
        let code = match status {
            401 | 403 => ErrorCode::Unauthorized,
            429 => ErrorCode::RateLimited,
            500.. => ErrorCode::Unavailable,
            _ => ErrorCode::Internal,
        };
        let body = self.text().unwrap_or_default();
        let body: String = body.trim().chars().take(ERROR_BODY_CHARS).collect();
        Err(Error::new(code, format!("HTTP {status}: {body}")))
    }

    /// The body's chunks as they arrive.
    pub fn chunks(self) -> Chunks {
        Chunks(self)
    }

    pub fn bytes(self) -> Result<Vec<u8>, Error> {
        let mut body = Vec::new();
        for chunk in self.chunks() {
            body.extend_from_slice(&chunk?);
        }
        Ok(body)
    }

    /// The body as text. Bytes that are not UTF-8 become U+FFFD.
    pub fn text(self) -> Result<String, Error> {
        Ok(String::from_utf8_lossy(&self.bytes()?).into_owned())
    }

    pub fn json<T: DeserializeOwned>(self) -> Result<T, Error> {
        serde_json::from_slice(&self.bytes()?).map_err(|error| {
            Error::new(
                ErrorCode::Internal,
                format!("invalid JSON response: {error}"),
            )
        })
    }

    /// The body's lines, without their line endings, as they arrive.
    pub fn lines(self) -> Lines {
        Lines::new(self.chunks())
    }

    /// The `data` of each server-sent event in the body, as it arrives.
    pub fn events(self) -> Events {
        Events(self.lines())
    }
}

pub struct Chunks(Response);

impl Iterator for Chunks {
    type Item = Result<Vec<u8>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.0.read().map_err(unavailable).transpose()
    }
}

pub struct Lines<C = Chunks> {
    chunks: C,
    buffer: Vec<u8>,
    done: bool,
}

impl<C> Lines<C> {
    fn new(chunks: C) -> Self {
        Self {
            chunks,
            buffer: Vec::new(),
            done: false,
        }
    }
}

impl<C: Iterator<Item = Result<Vec<u8>, Error>>> Iterator for Lines<C> {
    type Item = Result<String, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(end) = self.buffer.iter().position(|&byte| byte == b'\n') {
                let line: Vec<u8> = self.buffer.drain(..=end).collect();
                let line = line.strip_suffix(b"\n").unwrap_or(&line);
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                return Some(Ok(String::from_utf8_lossy(line).into_owned()));
            }
            if self.done {
                if self.buffer.is_empty() {
                    return None;
                }
                let line = std::mem::take(&mut self.buffer);
                return Some(Ok(String::from_utf8_lossy(&line).into_owned()));
            }
            match self.chunks.next() {
                Some(Ok(chunk)) => self.buffer.extend_from_slice(&chunk),
                None => self.done = true,
                Some(Err(error)) => {
                    self.done = true;
                    self.buffer.clear();
                    return Some(Err(error));
                }
            }
        }
    }
}

/// Server-sent events: each item is the `data` of one event, its lines
/// joined with `\n`.
pub struct Events<L = Lines>(L);

impl<L: Iterator<Item = Result<String, Error>>> Iterator for Events<L> {
    type Item = Result<String, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut data: Option<String> = None;
        loop {
            let line = match self.0.next() {
                Some(Ok(line)) => line,
                Some(Err(error)) => return Some(Err(error)),
                None => return data.map(Ok),
            };
            if line.is_empty() && data.is_some() {
                return data.map(Ok);
            }
            let Some(value) = line.strip_prefix("data:") else {
                continue;
            };
            let value = value.strip_prefix(' ').unwrap_or(value);
            match &mut data {
                Some(data) => {
                    data.push('\n');
                    data.push_str(value);
                }
                None => data = Some(value.to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(chunks: &[&str]) -> Vec<String> {
        let chunks = chunks.iter().map(|chunk| Ok(chunk.as_bytes().to_vec()));
        Events(Lines::new(chunks))
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn reads_events_split_across_chunks() {
        assert_eq!(
            events(&[
                "data: {\"a\":",
                "1}\r\n\r\n: comment\n",
                "event: x\ndata: [DONE]\n\n"
            ]),
            ["{\"a\":1}", "[DONE]"]
        );
    }

    #[test]
    fn joins_data_lines_and_reads_an_unterminated_last_event() {
        assert_eq!(
            events(&["data: one\ndata:two\n\ndata: last"]),
            ["one\ntwo", "last"]
        );
    }
}
