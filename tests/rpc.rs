use jarvis_plugin_sdk::process::rpc::Peer;
use serde_json::json;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

#[tokio::test]
async fn plugin_process_checks_route_for_each_utterance() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_alice-voice"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let routes = [json!({"socks":"127.0.0.1:1234"}), json!({})].into_iter();
    let routes = std::sync::Mutex::new(routes);
    let peer = Peer::open(
        child.stdout.take().unwrap(),
        child.stdin.take().unwrap(),
        Box::new(move |_, method, _| {
            assert_eq!(method, "network");
            let route = routes.lock().unwrap().next().unwrap();
            Box::pin(async move { Ok(route) })
        }),
    );
    let limit = Duration::from_secs(5);
    let init = peer
        .call("init", json!({"api":2,"settings":{}}), limit)
        .await
        .unwrap();
    assert_eq!(init["api"], 2);
    let command = peer.call("command", json!("включи свет"), limit).await.unwrap();
    assert!(command.is_null());
    let voices = peer.call("tts.voices", json!(null), limit).await.unwrap();
    let manifest: serde_json::Value = serde_json::from_str(include_str!("../plugin.json")).unwrap();
    let labels = manifest["settings"][0]["option_labels"]
        .as_object()
        .unwrap();
    let voices = voices.as_array().unwrap();
    assert_eq!(voices.len() + 1, labels.len());
    assert!(labels.contains_key("profile"));
    for voice in voices {
        let id = voice["id"].as_str().unwrap();
        assert_eq!(voice["name"], labels[id]);
    }
    let request = json!({"text":"Привет", "stream":true});
    let error = peer
        .call("tts.speak", request.clone(), limit)
        .await
        .unwrap_err();
    assert!(error.contains("VPN"));
    let result = peer.call("tts.speak", request, limit).await.unwrap();
    assert!(
        result["stream"]["url"]
            .as_str()
            .unwrap()
            .starts_with("http://127.0.0.1:")
    );
    peer.call("shutdown", json!(null), limit).await.unwrap();
    peer.close();
    assert!(
        tokio::time::timeout(limit, child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}
