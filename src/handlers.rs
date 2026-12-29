use crate::{audio::pcm_from_wav, config::*, text::split_text, ws};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tokio_tungstenite::tungstenite::Message;

/// После base64 это 4 000 000 байт: помещается в кадр SDK (4 МиБ)
const MAX_PCM_BYTES: usize = 3_000_000;

fn error_message(directive: &Value) -> &str {
    directive["payload"]["error"]["message"]
        .as_str()
        .unwrap_or("unknown error")
}

// --- TTS ---

pub async fn handle_speak(params: Value, settings: &Arc<Mutex<Value>>) -> Result<Value, String> {
    let text: String = params["text"]
        .as_str()
        .unwrap_or("")
        .chars()
        .take(MAX_TEXT_CHARS)
        .collect();
    if text.trim().is_empty() {
        return Err("Missing or empty 'text'".into());
    }

    let voice = setting(settings, "voice", DEFAULT_VOICE);
    let mut socket = ws::connect(&setting(settings, "ws_url", DEFAULT_WS_URL)).await?;

    let mut pcm = Vec::new();
    for part in split_text(&text, CHUNK_CHARS) {
        synthesize(&mut socket, &part, &voice, &mut pcm).await?;
    }

    if pcm.is_empty() {
        return Err("Синтез Яндекса вернул пустой звук".into());
    }
    Ok(json!({"audio": STANDARD.encode(&pcm), "rate": TTS_RATE}))
}

async fn synthesize(
    socket: &mut ws::Ws,
    text: &str,
    voice: &str,
    pcm: &mut Vec<u8>,
) -> Result<(), String> {
    let msg_id = ws::message_id();
    ws::send_json(
        socket,
        json!({
            "event": {
                "header": {"namespace": "TTS", "name": "Generate", "messageId": msg_id},
                "payload": {"text": text, "voice": voice, "lang": LANG, "format": TTS_FORMAT, "speed": 1.0}
            }
        }),
    )
    .await?;

    let mut stream_id: Option<u64> = None;
    loop {
        match ws::recv(socket).await?.ok_or("Connection closed")? {
            Message::Text(t) => {
                let Ok(v) = serde_json::from_str::<Value>(&t) else {
                    continue;
                };
                let control = &v["streamcontrol"];
                if control.is_object() {
                    let sid = control["streamId"].as_u64().unwrap_or(0);
                    if control["action"].as_u64() == Some(0) && stream_id == Some(sid) {
                        return Ok(());
                    }
                    continue;
                }
                let directive = &v["directive"];
                let header = &directive["header"];
                match header["name"].as_str() {
                    Some("Speak") if header["refMessageId"] == msg_id.as_str() => {
                        stream_id = Some(header["streamId"].as_u64().unwrap_or(0));
                    }
                    Some("EventException" | "Error") => {
                        return Err(format!("TTS server error: {}", error_message(directive)));
                    }
                    _ => {}
                }
            }
            Message::Binary(data) => {
                // первые 4 байта кадра — streamId, чужие кадры пропускаем
                if let Some((head, body)) = data.split_first_chunk::<4>() {
                    if stream_id == Some(u64::from(u32::from_be_bytes(*head))) {
                        if pcm.len() + body.len() > MAX_PCM_BYTES {
                            return Err("Текст слишком длинный для озвучки".into());
                        }
                        pcm.extend_from_slice(body);
                    }
                }
            }
            Message::Close(_) => return Err("Connection closed by server".into()),
            _ => {}
        }
    }
}

// --- STT ---

pub async fn handle_transcribe(
    params: Value,
    settings: &Arc<Mutex<Value>>,
) -> Result<Value, String> {
    let audio_b64 = params["audio_b64"]
        .as_str()
        .or_else(|| params["audio_base64"].as_str())
        .filter(|s| !s.is_empty())
        .ok_or("Missing 'audio_b64'")?;
    let wav = STANDARD
        .decode(audio_b64)
        .map_err(|e| format!("Invalid base64: {e}"))?;
    let pcm = pcm_from_wav(&wav)?;
    if pcm.is_empty() {
        return Ok(json!({"text": ""}));
    }

    let mut socket = ws::connect(&setting(settings, "ws_url", DEFAULT_WS_URL)).await?;
    let msg_id = ws::message_id();
    ws::send_json(
        &mut socket,
        json!({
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
        }),
    )
    .await?;

    for chunk in pcm.chunks(FRAME_SAMPLES) {
        let mut frame = STREAM_ID.to_be_bytes().to_vec();
        frame.extend(chunk.iter().flat_map(|s| s.to_le_bytes()));
        ws::send(&mut socket, Message::Binary(frame)).await?;
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    ws::send_json(
        &mut socket,
        json!({"streamcontrol": {"messageId": msg_id, "streamId": STREAM_ID, "action": 0, "reason": 0}}),
    )
    .await?;

    while let Some(msg) = ws::recv(&mut socket).await? {
        let Message::Text(t) = msg else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&t) else {
            continue;
        };
        let directive = &v["directive"];
        match directive["header"]["name"].as_str() {
            Some("Result") if directive["payload"]["endOfUtt"] == true => {
                let text = directive["payload"]["recognition"][0]["normalized"]
                    .as_str()
                    .unwrap_or("")
                    .trim();
                return Ok(json!({"text": text}));
            }
            Some("EventException") => {
                return Err(format!("ASR error: {}", error_message(directive)));
            }
            _ => {}
        }
    }

    Ok(json!({"text": ""}))
}
