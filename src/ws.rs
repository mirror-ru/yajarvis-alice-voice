use crate::config::WS_TIMEOUT;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Error, Message, error::ProtocolError},
};

pub type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub(crate) async fn handshake(url: &str) -> Result<Ws, Box<Error>> {
    connect_async(url)
        .await
        .map(|(socket, _)| socket)
        .map_err(Box::new)
}

pub(crate) fn transient(error: &Error) -> bool {
    match error {
        Error::Io(_)
        | Error::ConnectionClosed
        | Error::Protocol(ProtocolError::ResetWithoutClosingHandshake) => true,
        Error::Http(response) => matches!(response.status().as_u16(), 502..=504),
        _ => false,
    }
}

pub async fn connect(url: &str) -> Result<Ws, String> {
    timeout(WS_TIMEOUT, handshake(url))
        .await
        .map_err(|_| "Connection timeout")?
        .map_err(|e| format!("WebSocket error: {e}"))
}

pub async fn send_json(ws: &mut Ws, value: Value) -> Result<(), String> {
    send(ws, Message::Text(value.to_string())).await
}

pub async fn send(ws: &mut Ws, msg: Message) -> Result<(), String> {
    ws.send(msg).await.map_err(|e| format!("Send error: {e}"))
}

/// Срок ожидания полезного кадра задаёт вызывающий код.
pub async fn recv(ws: &mut Ws) -> Result<Option<Message>, String> {
    ws.next()
        .await
        .transpose()
        .map_err(|e| format!("WebSocket error: {e}"))
}

pub fn message_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("msg-{ms}-{}", COUNTER.fetch_add(1, Ordering::Relaxed))
}
