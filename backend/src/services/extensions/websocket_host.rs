//! Outbound WebSocket connections for extensions, to the hosts an extension declares
//! only, with the address rule of `http_host.rs`. A connection goes through
//! `HTTPS_PROXY` when one is set, as the runtime's own Realtime sockets do, and the
//! proxy then resolves the name.

use std::time::Duration;

/// The longest a connect or a send may take.
const SOCKET_TIMEOUT: Duration = Duration::from_secs(30);

use anyhow::bail;
use futures::{SinkExt, StreamExt};
use indexmap::IndexMap;
use tokio_tungstenite::tungstenite::Message;

use super::http_host::{HostAllowlist, Reach};
use crate::lib::public_url::resolve_public;
use crate::lib::realtime_providers::openai_realtime::openai_endpoint::{
    RealtimeSocket, RealtimeSocketOptions, connect_realtime_socket, connect_realtime_socket_on,
    explicit_https_proxy,
};

/// A message as the extension sends and receives it.
pub enum WsMessage {
    Text(String),
    Binary(Vec<u8>),
}

/// An open connection. It is the `websocket.connection` resource.
pub struct WsConnection {
    socket: Option<RealtimeSocket>,
}

impl WsConnection {
    pub async fn send(&mut self, message: WsMessage) -> anyhow::Result<()> {
        let Some(socket) = self.socket.as_mut() else {
            bail!("the connection is closed");
        };
        let message = match message {
            WsMessage::Text(text) => Message::text(text),
            WsMessage::Binary(bytes) => Message::binary(bytes),
        };
        tokio::time::timeout(SOCKET_TIMEOUT, socket.send(message))
            .await
            .map_err(|_| anyhow::anyhow!("the send did not finish in time"))??;
        Ok(())
    }

    /// The next text or binary message within `timeout`; `None` when none came. A
    /// ping is answered and skipped.
    pub async fn receive(&mut self, timeout: Duration) -> anyhow::Result<Option<WsMessage>> {
        let Some(socket) = self.socket.as_mut() else {
            bail!("the connection is closed");
        };
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let next = match tokio::time::timeout_at(deadline, socket.next()).await {
                Err(_) => return Ok(None),
                Ok(next) => next,
            };
            match next {
                None | Some(Ok(Message::Close(_))) => {
                    self.socket = None;
                    bail!("the connection closed");
                }
                Some(Err(err)) => {
                    self.socket = None;
                    bail!("the connection failed: {err}");
                }
                Some(Ok(Message::Text(text))) => {
                    return Ok(Some(WsMessage::Text(text.to_string())));
                }
                Some(Ok(Message::Binary(bytes))) => {
                    return Ok(Some(WsMessage::Binary(bytes.to_vec())));
                }
                Some(Ok(_)) => continue,
            }
        }
    }

    pub async fn close(&mut self) {
        if let Some(mut socket) = self.socket.take() {
            let _ = socket.close(None).await;
        }
    }
}

pub async fn connect(
    allowlist: &HostAllowlist,
    url: &str,
    headers: Vec<(String, String)>,
) -> anyhow::Result<WsConnection> {
    let parsed = url::Url::parse(url).map_err(|_| anyhow::anyhow!("`{url}` is not a URL"))?;
    if !matches!(parsed.scheme(), "ws" | "wss") {
        bail!("`{url}` is not a ws or wss URL");
    }
    let reach = allowlist.check(&parsed)?;
    let options = RealtimeSocketOptions {
        headers: headers.into_iter().collect::<IndexMap<_, _>>(),
        proxy_url: explicit_https_proxy(),
    };
    let connecting = async {
        if reach == Reach::Public && options.proxy_url.is_none() {
            let host = parsed.host_str().unwrap_or_default();
            let port = parsed.port_or_known_default().unwrap_or(443);
            let addresses = resolve_public(host, port)
                .await
                .map_err(|err| anyhow::anyhow!("{err}"))?;
            let stream = tokio::net::TcpStream::connect(addresses.as_slice()).await?;
            connect_realtime_socket_on(url, &options.headers, stream).await
        } else {
            connect_realtime_socket(url, &options).await
        }
    };
    let socket = tokio::time::timeout(SOCKET_TIMEOUT, connecting)
        .await
        .map_err(|_| anyhow::anyhow!("the connection did not open in time"))??;
    Ok(WsConnection {
        socket: Some(socket),
    })
}
