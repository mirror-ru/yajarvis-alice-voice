//! Мок uniproxy и общие помощники для интеграционных тестов.
#![allow(dead_code)] // каждый тестовый файл использует только часть функций

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tokio_tungstenite::{accept_async, tungstenite::Message, WebSocketStream};

pub type Server = WebSocketStream<TcpStream>;

pub fn settings(ws_url: &str) -> Arc<Mutex<Value>> {
    Arc::new(Mutex::new(json!({"voice": "test.voice", "ws_url": ws_url})))
}

/// Поднимает локальный сервер на одно подключение.
/// Возвращает настройки с его адресом и задачу с результатом сценария.
pub async fn mock_server<F, Fut, T>(script: F) -> (Arc<Mutex<Value>>, JoinHandle<T>)
where
    F: FnOnce(Server) -> Fut + Send + 'static,
    Fut: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}", listener.local_addr().unwrap());
    let handle = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        script(accept_async(tcp).await.unwrap()).await
    });
    (settings(&url), handle)
}

/// Держит соединение, пока клиент сам не отключится.
pub async fn finish(mut ws: Server) {
    while let Some(Ok(_)) = ws.next().await {}
}

pub async fn recv(ws: &mut Server) -> Message {
    ws.next().await.expect("клиент отключился").unwrap()
}

pub async fn recv_json(ws: &mut Server) -> Value {
    match recv(ws).await {
        Message::Text(t) => serde_json::from_str(&t).unwrap(),
        other => panic!("ожидался текстовый кадр, получен {other:?}"),
    }
}

pub async fn send_json(ws: &mut Server, value: Value) {
    ws.send(Message::Text(value.to_string())).await.unwrap();
}

pub async fn send_audio(ws: &mut Server, stream_id: u32, payload: &[u8]) {
    let mut frame = stream_id.to_be_bytes().to_vec();
    frame.extend_from_slice(payload);
    ws.send(Message::Binary(frame)).await.unwrap();
}

/// Полный успешный ответ TTS на один запрос.
pub async fn reply_tts(ws: &mut Server, request: &Value, stream_id: u32, audio: &[u8]) {
    let message_id = &request["event"]["header"]["messageId"];
    send_json(
        ws,
        json!({"directive": {"header": {
            "namespace": "TTS", "name": "Speak",
            "refMessageId": message_id, "streamId": stream_id
        }}}),
    )
    .await;
    send_audio(ws, stream_id, audio).await;
    send_json(ws, json!({"streamcontrol": {"streamId": stream_id, "action": 0}})).await;
}

/// Собирает PCM WAV в памяти.
pub fn wav(channels: u16, rate: u32, bits: u16, samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let block = channels * bits / 8;

    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
    out.extend_from_slice(&block.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}
