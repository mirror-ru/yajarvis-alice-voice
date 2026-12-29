use base64::{Engine as _, engine::general_purpose::STANDARD};
use jarvis_plugin_sdk::Plugin;
use serde_json::json;
use station_voice_rs::{StationVoice, config::Settings, tts::Server};
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let plugin = StationVoice::new(
        Settings::from_map(&Default::default()),
        Server::start().await.unwrap(),
    );
    for (voice, speed) in [
        ("shitova.us", 1.0),
        ("zahar", 1.0),
        ("ermil", 1.0),
        ("jane", 1.0),
        ("oksana", 1.0),
        ("shitova.us", 0.8),
        ("shitova.us", 1.3),
        ("shitova.us", 1.0),
    ] {
        plugin.configure(json!({"speed":speed}).as_object().unwrap().clone());
        let response = plugin
            .request(
                "tts.speak",
                json!({"voice":voice,"text":"Сегодня в Москве плюс три градуса."}),
            )
            .await;
        match response {
            Ok(value) => {
                let pcm = STANDARD.decode(value["audio"].as_str().unwrap()).unwrap();
                let peak = pcm
                    .chunks_exact(2)
                    .map(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs())
                    .max()
                    .unwrap();
                println!("{voice} {speed}: {} samples, peak {peak}", pcm.len() / 2);
            }
            Err(error) => panic!("{voice}: {error}"),
        }
    }
    let text = "Сегодня в Москве плюс три градуса. ".repeat(21);
    let value = plugin
        .request("tts.speak", json!({"text":text}))
        .await
        .unwrap();
    let pcm = STANDARD.decode(value["audio"].as_str().unwrap()).unwrap();
    println!(
        "{} characters: {} samples",
        text.chars().count(),
        pcm.len() / 2
    );
}
