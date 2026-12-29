mod common;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use common::*;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

fn params(key: &str, wav: &[u8]) -> Value {
    json!({key: STANDARD.encode(wav)})
}

/// Читает запрос ASR и все кадры до streamcontrol.
async fn receive_utterance(ws: &mut Server) -> (Value, Vec<Vec<u8>>, Value) {
    let request = recv_json(ws).await;
    let mut frames = Vec::new();
    loop {
        match recv(ws).await {
            Message::Binary(data) => frames.push(data),
            Message::Text(t) => return (request, frames, serde_json::from_str(&t).unwrap()),
            other => panic!("неожиданный кадр: {other:?}"),
        }
    }
}

fn result(text: &str, end: bool) -> Value {
    json!({"directive": {
        "header": {"namespace": "ASR", "name": "Result"},
        "payload": {"endOfUtt": end, "recognition": [{"normalized": text}]}
    }})
}

#[tokio::test]
async fn sends_framed_pcm_and_returns_final_text() {
    let samples: Vec<i16> = (0..4000).map(|i| i as i16).collect();

    let (settings, server) = mock_server(|mut ws| async move {
        let received = receive_utterance(&mut ws).await;
        send_json(&mut ws, result("черно", false)).await;
        send_json(&mut ws, result("  Включи свет.  ", true)).await;
        finish(ws).await;
        received
    })
    .await;

    let response = handle_transcribe(
        params("audio_b64", &wav(1, 16_000, 16, &samples)),
        &settings,
    )
    .await
    .unwrap();
    assert_eq!(response, json!({"text": "Включи свет."}));

    let (request, frames, end) = server.await.unwrap();
    assert_eq!(request["event"]["header"]["namespace"], "ASR");
    assert_eq!(request["event"]["header"]["name"], "Recognize");
    assert_eq!(request["event"]["header"]["streamId"], 1);
    assert_eq!(end["streamcontrol"]["action"], 0);
    assert_eq!(
        end["streamcontrol"]["messageId"],
        request["event"]["header"]["messageId"]
    );

    // 4000 сэмплов по 1600: кадры 1600 + 1600 + 800, по 2 байта на сэмпл
    let sizes: Vec<usize> = frames.iter().map(|f| f.len() - 4).collect();
    assert_eq!(sizes, [3200, 3200, 1600]);
    assert!(frames.iter().all(|f| f[..4] == 1u32.to_be_bytes()));

    let sent: Vec<u8> = frames.iter().flat_map(|f| f[4..].to_vec()).collect();
    let expected: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    assert_eq!(sent, expected);
}

#[tokio::test]
async fn alias_key_works_and_exception_becomes_error() {
    let (settings, _server) = mock_server(|mut ws| async move {
        receive_utterance(&mut ws).await;
        send_json(
            &mut ws,
            json!({"directive": {
                "header": {"name": "EventException"},
                "payload": {"error": {"message": "нет доступа"}}
            }}),
        )
        .await;
        finish(ws).await;
    })
    .await;

    let err = handle_transcribe(
        params("audio_base64", &wav(1, 16_000, 16, &[0; 160])),
        &settings,
    )
    .await
    .unwrap_err();
    assert_eq!(err, "ASR error: нет доступа");
}

#[tokio::test]
async fn close_without_result_gives_empty_text() {
    let (settings, _server) = mock_server(|mut ws| async move {
        receive_utterance(&mut ws).await;
        ws.close(None).await.unwrap();
        finish(ws).await;
    })
    .await;

    let response = handle_transcribe(
        params("audio_b64", &wav(1, 16_000, 16, &[0; 160])),
        &settings,
    )
    .await
    .unwrap();
    assert_eq!(response, json!({"text": ""}));
}

#[tokio::test]
async fn empty_audio_does_not_connect() {
    // по этому адресу никто не слушает: подключение вернуло бы ошибку
    let response = handle_transcribe(
        params("audio_b64", &wav(1, 16_000, 16, &[])),
        &settings("ws://127.0.0.1:1"),
    )
    .await
    .unwrap();
    assert_eq!(response, json!({"text": ""}));
}

#[tokio::test]
async fn bad_input_is_rejected() {
    let cases = [
        (json!({}), "Missing 'audio_b64'"),
        (json!({"audio_b64": ""}), "Missing 'audio_b64'"),
        (json!({"audio_b64": "%%%"}), "Invalid base64"),
        (params("audio_b64", b"not a wav"), "Нужен WAV 16 бит"),
    ];
    for (input, expected) in cases {
        let err = handle_transcribe(input, &settings("ws://127.0.0.1:1"))
            .await
            .unwrap_err();
        assert!(err.starts_with(expected), "{err}");
    }
}
