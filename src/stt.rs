use crate::{config::*, ws};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Duration, Instant, sleep, sleep_until, timeout};
use tokio_tungstenite::tungstenite::Message;

pub enum Input {
    Audio(Vec<i16>),
    End,
}

pub struct Recognition {
    pub input: mpsc::UnboundedSender<Input>,
    pub result: oneshot::Receiver<Result<String, String>>,
    pub task: JoinHandle<()>,
}

/// Не блокирует: подключение идёт в фоне, звук тем временем ждёт в очереди.
pub fn start(url: String, lifetime: Duration, end_wait: Duration) -> Recognition {
    let (input, rx) = mpsc::unbounded_channel();
    let (tx, result) = oneshot::channel();
    let task = tokio::spawn(async move {
        let outcome = timeout(lifetime, run(url, rx, end_wait))
            .await
            .unwrap_or_else(|_| Err("ASR timeout".into()));
        if let Err(e) = &outcome {
            eprintln!("[station-voice-rs] ASR: {e}");
        }
        let _ = tx.send(outcome);
    });
    Recognition {
        input,
        result,
        task,
    }
}

async fn run(
    url: String,
    mut rx: mpsc::UnboundedReceiver<Input>,
    end_wait: Duration,
) -> Result<String, String> {
    let (mut write, mut read) = ws::connect(&url).await?.split();
    let msg_id = ws::message_id();
    let request = json!({
        "event": {
            "header": {"namespace": "ASR", "name": "Recognize", "messageId": msg_id, "streamId": STREAM_ID},
            "payload": {
                "lang": LANG,
                "topic": "quasar-general",
                "format": STT_FORMAT,
                "punctuation": true,
                "advancedASROptions": {"partial_results": true}
            }
        }
    });
    write
        .send(Message::Text(request.to_string()))
        .await
        .map_err(|e| format!("Send error: {e}"))?;

    let mut last = String::new();
    let mut deadline: Option<Instant> = None;

    loop {
        tokio::select! {
            input = rx.recv(), if deadline.is_none() => match input {
                Some(Input::Audio(pcm)) => {
                    let mut frame = STREAM_ID.to_be_bytes().to_vec();
                    frame.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
                    write.send(Message::Binary(frame)).await.map_err(|e| format!("Send error: {e}"))?;
                    // Не быстрее 2x реального времени
                    let micros = pcm.len() as u64 * 500_000 / u64::from(STT_RATE);
                    sleep(Duration::from_micros(micros)).await;
                }
                Some(Input::End) => {
                    let end = json!({"streamcontrol": {"messageId": msg_id, "streamId": STREAM_ID, "action": 0, "reason": 0}});
                    write.send(Message::Text(end.to_string())).await.map_err(|e| format!("Send error: {e}"))?;
                    deadline = Some(Instant::now() + end_wait);
                }
                None => return Err("cancelled".into()),
            },
            message = read.next() => {
                let Some(message) = message else { break };
                match message.map_err(|e| format!("WebSocket error: {e}"))? {
                    Message::Text(t) => {
                        let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                        let d = &v["directive"];
                        match d["header"]["name"].as_str() {
                            Some("Result") => {
                                let text = d["payload"]["recognition"][0]["normalized"]
                                    .as_str()
                                    .unwrap_or("")
                                    .trim()
                                    .to_owned();
                                if d["payload"]["endOfUtt"].as_bool() == Some(true) {
                                    return Ok(text);
                                }
                                if !text.is_empty() {
                                    last = text;
                                }
                            }
                            Some("EventException") => {
                                let error = d["payload"]["error"]["message"].as_str().unwrap_or("unknown");
                                return Err(format!("ASR error: {error}"));
                            }
                            _ => {}
                        }
                    }
                    Message::Close(_) => break,
                    _ => {}
                }
            },
            _ = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => break,
        }
    }

    if last.is_empty() {
        Err("ASR: нет финального результата".into())
    } else {
        Ok(last)
    }
}
