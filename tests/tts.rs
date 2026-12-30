mod common;

#[tokio::test]
async fn reuses_only_completed_connections_and_recovers_after_close() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = Settings::from_map(&Default::default());
    let address = listener.local_addr().unwrap();
    config.ws_url = format!("ws://{address}");
    let plugin = StationVoice::new(config, alice_voice::tts::Server::start().await.unwrap());
    let server = tokio::spawn(async move {
        for count in [2, 1] {
            let (socket, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
            for index in 0..count {
                let req = recv_json(&mut ws).await;
                let payload = &req["event"]["payload"];
                if index == 1 {
                    assert_eq!(payload["voice"], "zahar");
                    assert_eq!(payload["speed"], 1.3);
                } else {
                    assert_eq!(payload["voice"], "shitova.us");
                    assert_eq!(payload["speed"], 1.0);
                }
                reply_tts(&mut ws, &req, 1, &[1, 2]).await;
            }
            ws.close(None).await.unwrap();
        }
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        for text in ["Первая", "Вторая", "Третья"] {
            let speed = if text == "Вторая" { 1.3 } else { 1.0 };
            let voice = if text == "Вторая" {
                "zahar"
            } else {
                "profile"
            };
            let url = format!("ws://{address}");
            plugin.configure(
                json!({"speed":speed,"ws_url":url,"voice":voice})
                    .as_object()
                    .unwrap()
                    .clone(),
            );
            let response = plugin
                .request("tts.speak", json!({"text":text,"voice":"shitova.us"}))
                .await
                .unwrap();
            assert_eq!(audio_of(&response), [1, 2]);
        }
        server.await.unwrap();
    })
    .await
    .unwrap();
}

use alice_voice::{StationVoice, config::Settings};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use common::*;
use jarvis_plugin_sdk::Plugin;
use serde_json::{Value, json};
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
    test_plugin(settings)
        .await
        .request("tts.speak", params)
        .await
}

async fn test_plugin(settings: &std::sync::Arc<tokio::sync::Mutex<Value>>) -> StationVoice {
    let config = settings.lock().await;
    StationVoice::new(
        Settings::from_map(config.as_object().unwrap()),
        alice_voice::tts::Server::start().await.unwrap(),
    )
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
    assert_eq!(req["event"]["payload"]["voice"], "zahar");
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
async fn retries_interrupted_handshake_once_with_shared_retry_budget() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    for success in [true, false] {
        let server = async {
            let (mut first, _) = listener.accept().await.unwrap();
            let mut handshake = [0; 128];
            tokio::io::AsyncReadExt::read(&mut first, &mut handshake)
                .await
                .unwrap();
            drop(first);
            let (second, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(second).await.unwrap();
            let request = recv_json(&mut ws).await;
            if success {
                reply_tts(&mut ws, &request, 1, &[1, 2]).await;
            } else {
                ws.close(None).await.unwrap();
            }
        };
        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            tokio::join!(handle_speak(json!({"text":"Ответ"}), &config), server)
        })
        .await
        .unwrap();
        if success {
            assert_eq!(audio_of(&result.unwrap()), [1, 2]);
        } else {
            assert_eq!(result.unwrap_err(), "Connection closed by server");
        }
    }
}

#[tokio::test]
async fn reconnects_once_before_first_audio() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    let server = tokio::spawn(async move {
        let mut first_id = Value::Null;
        for attempt in 0..2 {
            let (socket, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
            let req = recv_json(&mut ws).await;
            assert_eq!(req["event"]["payload"]["text"], "Привет.");
            let id = &req["event"]["header"]["messageId"];
            if attempt == 0 {
                first_id = id.clone();
                ws.close(None).await.unwrap();
            } else {
                assert_ne!(id, &first_id);
                reply_tts(&mut ws, &req, 1, &[1, 2]).await;
            }
        }
    });
    let response = handle_speak(json!({"text":"Привет."}), &config)
        .await
        .unwrap();
    assert_eq!(audio_of(&response), [1, 2]);
    server.await.unwrap();
}

#[tokio::test]
async fn retries_only_unstarted_part_when_reused_socket_stalls() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    let server = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        let first = recv_json(&mut ws).await;
        reply_tts(&mut ws, &first, 1, &[1, 2]).await;
        let second = recv_json(&mut ws).await;
        assert_eq!(second["event"]["payload"]["text"], "Конец");
        finish(ws).await;

        let (socket, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        let retry = recv_json(&mut ws).await;
        assert_eq!(retry["event"]["payload"], second["event"]["payload"]);
        assert_ne!(
            retry["event"]["header"]["messageId"],
            second["event"]["header"]["messageId"]
        );
        reply_tts(&mut ws, &retry, 1, &[3, 4]).await;
    });
    let text = format!("{} Конец", "а".repeat(700));
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        handle_speak(json!({"text": text}), &config),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(audio_of(&response), [1, 2, 3, 4]);
    server.await.unwrap();
}

#[tokio::test]
async fn close_after_audio_is_not_retried() {
    let (settings, _server) = mock_server(|mut ws| async move {
        let req = recv_json(&mut ws).await;
        send_json(&mut ws, json!({"directive":{"header":{"name":"Speak","refMessageId":req["event"]["header"]["messageId"],"streamId":1}}})).await;
        send_audio(&mut ws, 1, &[1,2]).await;
        ws.close(None).await.unwrap();
        finish(ws).await;
    })
    .await;

    let err = handle_speak(json!({"text": "Привет."}), &settings)
        .await
        .unwrap_err();
    assert!(err.contains("часть 1/1, передано 2 байт PCM"), "{err}");
    assert!(err.ends_with("Connection closed by server"), "{err}");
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

#[tokio::test]
async fn oversized_audio_fails_before_end_of_stream() {
    let (settings, server) = mock_server(|mut ws| async move {
        let req = recv_json(&mut ws).await;
        send_json(&mut ws, json!({"directive":{"header":{"name":"Speak","refMessageId":req["event"]["header"]["messageId"],"streamId":1}}})).await;
        send_audio(&mut ws, 1, &vec![0; 3_000_002]).await;
        finish(ws).await;
    }).await;
    let err = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        handle_speak(json!({"text":"Привет"}), &settings),
    )
    .await
    .unwrap()
    .unwrap_err();
    assert!(err.contains("слишком длинный"));
    server.await.unwrap();
}

async fn open_stream(
    settings: &std::sync::Arc<tokio::sync::Mutex<Value>>,
) -> (StationVoice, tokio::net::TcpStream) {
    let plugin = test_plugin(settings).await;
    let socket = request_stream(&plugin).await;
    (plugin, socket)
}

async fn request_stream(plugin: &StationVoice) -> tokio::net::TcpStream {
    use tokio::io::AsyncWriteExt;
    let response = plugin
        .request("tts.speak", json!({"text":"Привет", "stream":true}))
        .await
        .unwrap();
    let url = response["stream"]["url"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap();
    let (address, path) = url.split_once('/').unwrap();
    let mut socket = tokio::net::TcpStream::connect(address).await.unwrap();
    socket
        .write_all(format!("GET /{path} HTTP/1.1\r\nHost: {address}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    socket
}

#[tokio::test]
async fn overload_preserves_active_streams_and_reuses_released_slot() {
    use std::time::Duration;
    use tokio::io::AsyncReadExt;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    let plugin = test_plugin(&config).await;
    tokio::time::timeout(Duration::from_secs(4), async {
        let mut active = Vec::new();
        for _ in 0..4 {
            let client = request_stream(&plugin).await;
            let (socket, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
            let req = recv_json(&mut ws).await;
            active.push((client, ws, req));
        }
        let mut rejected = request_stream(&plugin).await;
        let mut response = Vec::new();
        rejected.read_to_end(&mut response).await.unwrap();
        assert!(response.starts_with(b"HTTP/1.1 503 "));

        let mut waiting = request_stream(&plugin).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        drop(active.pop());
        let (socket, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        let req = recv_json(&mut ws).await;
        reply_tts(&mut ws, &req, 1, &[1, 2]).await;
        response.clear();
        waiting.read_to_end(&mut response).await.unwrap();
        assert!(response.ends_with(b"2\r\n\x01\x02\r\n0\r\n\r\n"));
        for (mut client, mut ws, req) in active {
            reply_tts(&mut ws, &req, 1, &[3, 4]).await;
            response.clear();
            client.read_to_end(&mut response).await.unwrap();
            assert!(response.ends_with(b"2\r\n\x03\x04\r\n0\r\n\r\n"));
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stop_cancels_active_stream_and_rejects_new_jobs() {
    use tokio::io::AsyncReadExt;
    let (settings, server) = mock_server(|mut ws| async move {
        let req = recv_json(&mut ws).await;
        send_json(&mut ws, json!({"directive":{"header":{"name":"Speak","refMessageId":req["event"]["header"]["messageId"],"streamId":1}}})).await;
        send_audio(&mut ws, 1, &[1, 2]).await;
        finish(ws).await;
    }).await;
    let (plugin, mut socket) = open_stream(&settings).await;
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        let mut received = Vec::new();
        while !received.ends_with(b"2\r\n\x01\x02\r\n") {
            assert_ne!(socket.read_buf(&mut received).await.unwrap(), 0);
        }
        plugin.stop();
        server.await.unwrap();
        assert_eq!(socket.read(&mut [0; 1]).await.unwrap(), 0);
        assert!(
            plugin
                .request("tts.speak", json!({"text":"Привет","stream":true}))
                .await
                .is_err()
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn disconnect_cancels_wait_for_first_audio() {
    let (ready, waiting) = tokio::sync::oneshot::channel();
    let (settings, server) = mock_server(|mut ws| async move {
        recv_json(&mut ws).await;
        ready.send(()).unwrap();
        finish(ws).await;
    })
    .await;
    let (_plugin, socket) = open_stream(&settings).await;
    waiting.await.unwrap();
    drop(socket);
    tokio::time::timeout(std::time::Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn new_utterance_after_interruption_or_upstream_disconnect() {
    use tokio::io::AsyncReadExt;
    for interrupted in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = settings(&format!("ws://{}", listener.local_addr().unwrap()));
        let plugin = test_plugin(&config).await;
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            let mut first = request_stream(&plugin).await;
            let (socket, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
            let req = recv_json(&mut ws).await;
            send_json(&mut ws, json!({"directive":{"header":{"name":"Speak","refMessageId":req["event"]["header"]["messageId"],"streamId":1}}})).await;
            send_audio(&mut ws, 1, &[1, 2]).await;
            let mut response = Vec::new();
            while !response.ends_with(b"2\r\n\x01\x02\r\n") {
                assert_ne!(first.read_buf(&mut response).await.unwrap(), 0);
            }
            if interrupted {
                drop(first);
                finish(ws).await;
            } else {
                drop(ws);
                first.read_to_end(&mut response).await.unwrap();
                assert!(response.ends_with(b"2\r\n\x01\x02\r\n"));
            }

            let mut next = request_stream(&plugin).await;
            let (socket, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
            let request = recv_json(&mut ws).await;
            assert_ne!(request["event"]["header"]["messageId"], req["event"]["header"]["messageId"]);
            reply_tts(&mut ws, &request, 1, &[3, 4]).await;
            response.clear();
            next.read_to_end(&mut response).await.unwrap();
            assert!(response.ends_with(b"2\r\n\x03\x04\r\n0\r\n\r\n"));
            assert!(!response.windows(2).any(|bytes| bytes == [1, 2]));
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn http_delivers_first_chunk_before_synthesis_finishes() {
    use tokio::io::AsyncReadExt;
    let (resume, paused) = tokio::sync::oneshot::channel();
    let (settings, server) = mock_server(|mut ws| async move {
        let req = recv_json(&mut ws).await;
        send_json(&mut ws, json!({"directive":{"header":{"name":"Speak","refMessageId":req["event"]["header"]["messageId"],"streamId":1}}})).await;
        send_audio(&mut ws, 1, &[1,2]).await;
        paused.await.unwrap();
        send_json(&mut ws,json!({"streamcontrol":{"streamId":1,"action":0}})).await;
        finish(ws).await;
    }).await;
    let (plugin, mut socket) = open_stream(&settings).await;
    let mut received = Vec::new();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while !received.ends_with(b"2\r\n\x01\x02\r\n") {
            assert_ne!(socket.read_buf(&mut received).await.unwrap(), 0);
        }
    })
    .await
    .unwrap();
    assert!(received.starts_with(b"HTTP/1.1 200"));
    resume.send(()).unwrap();
    socket.read_to_end(&mut received).await.unwrap();
    assert!(received.ends_with(b"0\r\n\r\n"));
    plugin.stop();
    server.await.unwrap();
}

#[tokio::test]
async fn thinking_opens_one_connection_without_sending_text_and_end_closes_it() {
    let (ready, waiting) = tokio::sync::oneshot::channel();
    let (settings, server) = mock_server(|mut ws| async move {
        ready.send(()).unwrap();
        while let Some(Ok(frame)) = futures_util::StreamExt::next(&mut ws).await {
            assert!(!frame.is_text() && !frame.is_binary());
        }
    })
    .await;
    let plugin = test_plugin(&settings).await;
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        let thinking =
            json!({"type":"dialog.thinking","engine":"classic","profile":"p1","text":"Вопрос"});
        plugin.request("event", thinking.clone()).await.unwrap();
        waiting.await.unwrap();
        plugin.request("event", thinking).await.unwrap();
        plugin
            .request("event", json!({"type":"dialog.ended","profile":"p1"}))
            .await
            .unwrap();
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn expired_preconnect_does_not_block_next_thinking_event() {
    use tokio::time::{Duration, advance, pause, resume, timeout};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    let plugin = test_plugin(&config).await;
    let event = json!({"type":"dialog.thinking","engine":"classic","profile":"p1"});
    plugin.request("event", event.clone()).await.unwrap();
    let (first, _) = listener.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(first).await.unwrap();
    futures_util::SinkExt::send(&mut ws, Message::Ping(vec![7]))
        .await
        .unwrap();
    let pong = timeout(Duration::from_secs(2), recv(&mut ws))
        .await
        .unwrap();
    assert_eq!(pong, Message::Pong(vec![7]));
    pause();
    tokio::task::yield_now().await;
    advance(Duration::from_secs(21)).await;
    resume();
    timeout(Duration::from_secs(2), finish(ws)).await.unwrap();
    plugin.request("event", event).await.unwrap();
    let (second, _) = timeout(Duration::from_secs(2), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let ws = tokio_tungstenite::accept_async(second).await.unwrap();
    plugin.stop();
    timeout(Duration::from_secs(2), finish(ws)).await.unwrap();
}

#[tokio::test]
async fn failed_preconnect_allows_normal_synthesis() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let settings = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    let plugin = test_plugin(&settings).await;
    let server = tokio::spawn(async move {
        let (first, _) = listener.accept().await.unwrap();
        drop(first);
        let (second, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(second).await.unwrap();
        let req = recv_json(&mut ws).await;
        reply_tts(&mut ws, &req, 1, &[1, 2]).await;
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        plugin
            .request(
                "event",
                json!({"type":"dialog.thinking","engine":"classic","profile":"p1"}),
            )
            .await
            .unwrap();
        let result = plugin
            .request("tts.speak", json!({"text":"Ответ"}))
            .await
            .unwrap();
        assert_eq!(audio_of(&result), [1, 2]);
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn silent_preconnected_socket_is_replaced_before_first_audio() {
    check_silent_socket(true).await;
}

#[tokio::test]
async fn silent_fresh_socket_is_replaced_before_first_audio() {
    check_silent_socket(false).await;
}

async fn check_silent_socket(preconnect: bool) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    let plugin = test_plugin(&config).await;
    if preconnect {
        plugin
            .request(
                "event",
                json!({"type":"dialog.thinking","engine":"classic","profile":"p1"}),
            )
            .await
            .unwrap();
    }
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let server = tokio::spawn(async move {
            let (first, _) = listener.accept().await.unwrap();
            let mut silent = tokio_tungstenite::accept_async(first).await.unwrap();
            let original = recv_json(&mut silent).await;
            finish(silent).await;
            let (second, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(second).await.unwrap();
            let retry = recv_json(&mut ws).await;
            assert_eq!(original["event"]["payload"], retry["event"]["payload"]);
            reply_tts(&mut ws, &retry, 1, &[1, 2]).await;
        });
        let result = plugin
            .request("tts.speak", json!({"text":"Ответ"}))
            .await
            .unwrap();
        assert_eq!(audio_of(&result), [1, 2]);
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stalled_preconnect_is_abandoned_when_speech_is_ready() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let settings = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    let plugin = test_plugin(&settings).await;
    plugin
        .request(
            "event",
            json!({"type":"dialog.thinking","engine":"classic","profile":"p1"}),
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        let (mut stalled, _) = listener.accept().await.unwrap();
        let server = tokio::spawn(async move {
            let (second, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(second).await.unwrap();
            let req = recv_json(&mut ws).await;
            reply_tts(&mut ws, &req, 1, &[1, 2]).await;
            // Первое соединение не завершило WebSocket-рукопожатие.
            let mut request = Vec::new();
            tokio::io::AsyncReadExt::read_to_end(&mut stalled, &mut request)
                .await
                .unwrap();
        });
        let result = plugin
            .request("tts.speak", json!({"text":"Ответ"}))
            .await
            .unwrap();
        assert_eq!(audio_of(&result), [1, 2]);
        server.await.unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn dialog_keeps_connection_through_playback_and_after_end() {
    let (settings, server) = mock_server(|mut ws| async move {
        for id in 1..=3 {
            let req = recv_json(&mut ws).await;
            reply_tts(&mut ws, &req, id, &[1, 2]).await;
        }
        finish(ws).await;
    })
    .await;
    let plugin = test_plugin(&settings).await;
    let event = |kind, profile| {
        plugin.request(
            "event",
            json!({"type":kind,"profile":profile,"engine":"classic"}),
        )
    };
    let request = json!({"text":"Привет"});
    event("dialog.thinking", "p1").await.unwrap();
    plugin.request("tts.speak", request.clone()).await.unwrap();
    event("dialog.speaking_end", "p1").await.unwrap();
    event("dialog.ended", "p2").await.unwrap();
    plugin.request("tts.speak", request.clone()).await.unwrap();
    event("dialog.ended", "p1").await.unwrap();
    event("dialog.thinking", "p2").await.unwrap();
    plugin.request("tts.speak", request).await.unwrap();
    plugin.stop();
    tokio::time::timeout(std::time::Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn completed_synthesis_cannot_restore_connection_after_dialog_ends() {
    let (ready, waiting) = tokio::sync::oneshot::channel();
    let (resume, paused) = tokio::sync::oneshot::channel();
    let (settings, server) = mock_server(|mut ws| async move {
        let req = recv_json(&mut ws).await;
        ready.send(()).unwrap();
        paused.await.unwrap();
        reply_tts(&mut ws, &req, 1, &[1, 2]).await;
        finish(ws).await;
    })
    .await;
    let plugin = test_plugin(&settings).await;
    plugin
        .request("event", json!({"type":"dialog.listening","profile":"p1"}))
        .await
        .unwrap();
    let speak = plugin.request("tts.speak", json!({"text":"Привет"}));
    let end = async {
        waiting.await.unwrap();
        plugin
            .request(
                "event",
                json!({"type":"dialog.ended","profile":"p1","reason":"stop"}),
            )
            .await
            .unwrap();
        resume.send(()).unwrap();
    };
    let (response, ()) = tokio::join!(speak, end);
    assert_eq!(audio_of(&response.unwrap()), [1, 2]);
    tokio::time::timeout(std::time::Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn connection_sends_ping_and_survives_idle_until_plugin_stops() {
    let (ping, received) = tokio::sync::oneshot::channel();
    let (settings, server) = mock_server(|mut ws| async move {
        let req = recv_json(&mut ws).await;
        reply_tts(&mut ws, &req, 1, &[1, 2]).await;
        let Message::Ping(payload) = recv(&mut ws).await else {
            panic!("expected ping")
        };
        futures_util::SinkExt::send(&mut ws, Message::Pong(payload))
            .await
            .unwrap();
        ping.send(()).unwrap();
        let req = recv_json(&mut ws).await;
        reply_tts(&mut ws, &req, 2, &[1, 2]).await;
        finish(ws).await;
    })
    .await;
    let plugin = test_plugin(&settings).await;
    let request = json!({"text":"Привет"});
    plugin.request("tts.speak", request.clone()).await.unwrap();
    tokio::time::pause();
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(21)).await;
    tokio::time::resume();
    tokio::time::timeout(std::time::Duration::from_secs(2), received)
        .await
        .unwrap()
        .unwrap();
    plugin.request("tts.speak", request).await.unwrap();
    plugin.stop();
    tokio::time::timeout(std::time::Duration::from_secs(2), server)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn speech_interrupts_reconnect_backoff_after_failed_handshake() {
    use tokio::time::{Duration, Instant, pause, timeout};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    let plugin = test_plugin(&config).await;
    let (closed, closing) = tokio::sync::oneshot::channel();
    let (failed, rejected) = tokio::sync::oneshot::channel();
    let server = async {
        let (first, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(first).await.unwrap();
        let req = recv_json(&mut ws).await;
        reply_tts(&mut ws, &req, 1, &[1, 2]).await;
        closing.await.unwrap();
        ws.close(None).await.unwrap();
        let (broken, _) = listener.accept().await.unwrap();
        drop(broken);
        failed.send(()).unwrap();
        let (next, _) = listener.accept().await.unwrap();
        let mut next = tokio_tungstenite::accept_async(next).await.unwrap();
        let req = recv_json(&mut next).await;
        reply_tts(&mut next, &req, 2, &[3, 4]).await;
    };
    let client = async {
        let request = json!({"text":"Привет"});
        plugin.request("tts.speak", request.clone()).await.unwrap();
        pause();
        closed.send(()).unwrap();
        rejected.await.unwrap();
        // Пока нет запроса, клиент должен выдержать паузу перед следующим подключением.
        assert!(timeout(Duration::from_millis(500), listener.accept()).await.is_err());
        let start = Instant::now();
        let result = plugin.request("tts.speak", request).await.unwrap();
        assert_eq!(audio_of(&result), [3, 4]);
        assert!(start.elapsed() < Duration::from_secs(1));
        plugin.stop();
    };
    timeout(Duration::from_secs(15), async { tokio::join!(server, client) })
        .await
        .unwrap();
}

#[tokio::test]
async fn missing_pong_reconnects_before_next_utterance() {
    use tokio::time::{Duration, advance, pause, resume};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = settings(&format!("ws://{}", listener.local_addr().unwrap()));
    let plugin = test_plugin(&config).await;
    let (ping, received) = tokio::sync::oneshot::channel();
    let (connected, ready) = tokio::sync::oneshot::channel();
    let server = async {
        let (first, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(first).await.unwrap();
        let req = recv_json(&mut ws).await;
        reply_tts(&mut ws, &req, 1, &[1, 2]).await;
        assert!(matches!(recv(&mut ws).await, Message::Ping(_)));
        ping.send(()).unwrap();
        // Не читаем дальше и не отправляем Pong.
        let (next, _) = listener.accept().await.unwrap();
        let mut next = tokio_tungstenite::accept_async(next).await.unwrap();
        connected.send(()).unwrap();
        let req = recv_json(&mut next).await;
        reply_tts(&mut next, &req, 2, &[3, 4]).await;
    };
    let client = async {
        let request = json!({"text":"Привет"});
        plugin.request("tts.speak", request.clone()).await.unwrap();
        pause();
        tokio::task::yield_now().await;
        advance(Duration::from_secs(21)).await;
        received.await.unwrap();
        for seconds in [6, 2] {
            advance(Duration::from_secs(seconds)).await;
            tokio::task::yield_now().await;
        }
        resume();
        tokio::time::timeout(Duration::from_secs(2), ready)
            .await
            .unwrap()
            .unwrap();
        let result = plugin.request("tts.speak", request).await.unwrap();
        assert_eq!(audio_of(&result), [3, 4]);
        plugin.stop();
    };
    tokio::time::timeout(Duration::from_secs(35), async {
        tokio::join!(server, client)
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn empty_second_part_is_an_error() {
    let (settings, server) = mock_server(|mut ws| async move {
        let first = recv_json(&mut ws).await;
        reply_tts(&mut ws, &first, 1, &[1, 2]).await;
        let second = recv_json(&mut ws).await;
        reply_tts(&mut ws, &second, 2, &[]).await;
        finish(ws).await;
    })
    .await;
    let err = handle_speak(json!({"text":"а".repeat(701)}), &settings)
        .await
        .unwrap_err();
    assert!(err.contains("пустой звук"));
    server.await.unwrap();
}

#[tokio::test]
async fn missing_stream_id_cannot_claim_stream_zero() {
    let (settings, server) = mock_server(|mut ws| async move {
        let req = recv_json(&mut ws).await;
        send_json(&mut ws, json!({"directive":{"header":{"name":"Speak","refMessageId":req["event"]["header"]["messageId"]}}})).await;
        finish(ws).await;
    }).await;
    let err = handle_speak(json!({"text":"Привет"}), &settings)
        .await
        .unwrap_err();
    assert!(err.contains("streamId"));
    server.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn pending_urls_expire_without_new_requests() {
    let server = alice_voice::tts::Server::start().await.unwrap();
    let plugin = StationVoice::new(Settings::from_map(&Default::default()), server);
    let request = json!({"text":"Привет", "stream":true});
    for _ in 0..16 {
        plugin.request("tts.speak", request.clone()).await.unwrap();
    }
    assert!(plugin.request("tts.speak", request.clone()).await.is_err());
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_secs(61)).await;
    tokio::task::yield_now().await;
    plugin.request("tts.speak", request).await.unwrap();
}

#[tokio::test]
async fn oversized_text_is_rejected_before_stream_registration() {
    let err = handle_speak(
        json!({"text":"я".repeat(8001),"stream":true}),
        &settings("ws://127.0.0.1:1"),
    )
    .await
    .unwrap_err();
    assert!(err.contains("8000"));
}

#[test]
fn invalid_saved_settings_use_defaults() {
    let data = json!({"speed":"NaN","voice":"unknown"});
    let settings = Settings::from_map(data.as_object().unwrap());
    assert_eq!(settings.speed, 1.0);
    assert_eq!(settings.voice, "profile");
}

#[tokio::test]
async fn http_distinguishes_failure_before_and_after_audio() {
    use tokio::io::AsyncReadExt;
    for started in [false, true] {
        let (settings, server) = mock_server(move |mut ws| async move {
            let req = recv_json(&mut ws).await;
            if started {
                send_json(&mut ws, json!({"directive":{"header":{"name":"Speak","refMessageId":req["event"]["header"]["messageId"],"streamId":1}}})).await;
                send_audio(&mut ws, 1, &[1,2]).await;
            }
            send_json(&mut ws, json!({"directive":{"header":{"name":"Error"},"payload":{"error":{"message":"отказ"}}}})).await;
            finish(ws).await;
        }).await;
        let (_plugin, mut socket) = open_stream(&settings).await;
        let mut response = Vec::new();
        socket.read_to_end(&mut response).await.unwrap();
        if started {
            assert!(response.starts_with(b"HTTP/1.1 200"));
            assert!(response.ends_with(b"2\r\n\x01\x02\r\n"));
        } else {
            assert!(response.starts_with(b"HTTP/1.1 502"));
        }
        server.await.unwrap();
    }
}

#[tokio::test]
async fn stream_failure_does_not_request_a_second_synthesis() {
    let response = handle_speak(
        json!({"text":"Привет", "stream":true}),
        &settings("ws://127.0.0.1:1"),
    )
    .await
    .unwrap();
    assert_eq!(response["fallback_on_error"], false);
}
