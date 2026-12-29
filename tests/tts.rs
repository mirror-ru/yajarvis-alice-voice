mod common;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use common::*;
use serde_json::{Value, json};
use station_voice_rs::tts::{self, Job};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

fn audio_of(response: &Value) -> Vec<u8> {
    STANDARD
        .decode(response["audio"].as_str().unwrap())
        .unwrap()
}

async fn handle_speak(
    params: Value,
    settings: &std::sync::Arc<tokio::sync::Mutex<Value>>,
) -> Result<Value, String> {
    let text = params["text"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_owned();
    if text.is_empty() {
        return Err("Missing or empty 'text'".into());
    }
    let config = settings.lock().await;
    let job = Job {
        text,
        voice: config["voice"].as_str().unwrap_or("shitova.us").to_owned(),
        speed: 1.0,
        ws_url: config["ws_url"].as_str().unwrap_or("").to_owned(),
    };
    drop(config);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    tts::synthesize(job, tx).await?;
    let mut pcm = Vec::new();
    while let Some(chunk) = rx.recv().await {
        pcm.extend(chunk);
    }
    Ok(json!({"audio": STANDARD.encode(pcm), "rate": 24000}))
}

#[tokio::test]
async fn returns_audio_of_own_stream_only() {
    let (settings, server) = mock_server(|mut ws| async move {
        let req = recv_json(&mut ws).await;
        let id = &req["event"]["header"]["messageId"];

        // чужая директива и кадр до начала нашего потока
        send_json(
            &mut ws,
            json!({"directive": {"header": {"name": "Speak", "refMessageId": "other", "streamId": 9}}}),
        )
        .await;
        send_audio(&mut ws, 9, &[9, 9]).await;

        send_json(
            &mut ws,
            json!({"directive": {"header": {"name": "Speak", "refMessageId": id, "streamId": 2}}}),
        )
        .await;
        send_audio(&mut ws, 2, &[1, 2]).await;
        send_audio(&mut ws, 9, &[9, 9]).await;
        send_json(&mut ws, json!({"streamcontrol": {"streamId": 9, "action": 0}})).await;
        send_audio(&mut ws, 2, &[3, 4]).await;
        send_json(&mut ws, json!({"streamcontrol": {"streamId": 2, "action": 0}})).await;

        finish(ws).await;
        req
    })
    .await;

    let response = handle_speak(json!({"text": "Привет."}), &settings)
        .await
        .unwrap();
    assert_eq!(audio_of(&response), [1, 2, 3, 4]);
    assert_eq!(response["rate"], 24000);

    let req = server.await.unwrap();
    assert_eq!(req["event"]["header"]["namespace"], "TTS");
    assert_eq!(req["event"]["header"]["name"], "Generate");
    assert_eq!(req["event"]["payload"]["text"], "Привет.");
    assert_eq!(req["event"]["payload"]["voice"], "test.voice");
    assert_eq!(
        req["event"]["payload"]["format"],
        "audio/x-pcm;bit=16;rate=24000"
    );
}

#[tokio::test]
async fn long_text_is_sent_in_parts_with_unique_ids() {
    let sentence = format!("{}.", "а".repeat(400));
    let text = [sentence.as_str(); 3].join(" ");

    let (settings, server) = mock_server(|mut ws| async move {
        let mut requests = Vec::new();
        for n in 1..=3u8 {
            let req = recv_json(&mut ws).await;
            reply_tts(&mut ws, &req, u32::from(n), &[n, n]).await;
            requests.push(req);
        }
        finish(ws).await;
        requests
    })
    .await;

    let response = handle_speak(json!({"text": text}), &settings)
        .await
        .unwrap();
    assert_eq!(audio_of(&response), [1, 1, 2, 2, 3, 3]);

    let requests = server.await.unwrap();
    let mut ids = Vec::new();
    for req in &requests {
        assert_eq!(req["event"]["payload"]["text"], sentence.as_str());
        ids.push(req["event"]["header"]["messageId"].as_str().unwrap());
    }
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3, "messageId должны различаться");
}

#[tokio::test]
async fn server_exception_becomes_error() {
    let (settings, _server) = mock_server(|mut ws| async move {
        recv_json(&mut ws).await;
        send_json(
            &mut ws,
            json!({"directive": {
                "header": {"name": "EventException"},
                "payload": {"error": {"message": "лимит"}}
            }}),
        )
        .await;
        finish(ws).await;
    })
    .await;

    let err = handle_speak(json!({"text": "Привет."}), &settings)
        .await
        .unwrap_err();
    assert_eq!(err, "TTS server error: лимит");
}

#[tokio::test]
async fn empty_audio_is_reported_in_response() {
    let (settings, _server) = mock_server(|mut ws| async move {
        let req = recv_json(&mut ws).await;
        reply_tts(&mut ws, &req, 1, &[]).await;
        finish(ws).await;
    })
    .await;

    let response = handle_speak(json!({"text": "Привет."}), &settings)
        .await
        .unwrap_err();
    assert_eq!(response, "Синтез Яндекса вернул пустой звук");
}

#[tokio::test]
async fn close_frame_becomes_error() {
    let (settings, _server) = mock_server(|mut ws| async move {
        recv(&mut ws).await;
        ws.close(None).await.unwrap();
        finish(ws).await;
    })
    .await;

    let err = handle_speak(json!({"text": "Привет."}), &settings)
        .await
        .unwrap_err();
    assert_eq!(err, "Connection closed by server");
}

#[tokio::test]
async fn missing_or_empty_text_is_rejected() {
    for params in [json!({}), json!({"text": ""}), json!({"text": 5})] {
        let err = handle_speak(params, &settings("ws://127.0.0.1:1"))
            .await
            .unwrap_err();
        assert_eq!(err, "Missing or empty 'text'");
    }
}

#[tokio::test]
async fn unreachable_server_is_an_error() {
    // занимаем свободный порт и сразу освобождаем его
    let port = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();

    let url = format!("ws://127.0.0.1:{port}");
    let err = handle_speak(json!({"text": "Привет."}), &settings(&url))
        .await
        .unwrap_err();
    assert!(err.starts_with("WebSocket error"), "{err}");
}

#[tokio::test]
async fn request_is_a_text_frame() {
    let (settings, server) = mock_server(|mut ws| async move {
        let msg = recv(&mut ws).await;
        ws.close(None).await.unwrap();
        finish(ws).await;
        msg
    })
    .await;

    let _ = handle_speak(json!({"text": "Привет."}), &settings).await;
    assert!(matches!(server.await.unwrap(), Message::Text(_)));
}
