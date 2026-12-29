use base64::{Engine as _, engine::general_purpose::STANDARD};
use jarvis_plugin_sdk::Plugin;
use serde_json::json;
use station_voice_rs::{StationVoice, config::*, text::split_text, tts::Server};

async fn samples(plugin: &StationVoice, text: &str) -> Vec<i16> {
    let response = plugin
        .request("tts.speak", json!({"text":text}))
        .await
        .unwrap();
    let audio = STANDARD
        .decode(response["audio"].as_str().unwrap())
        .unwrap();
    audio
        .chunks_exact(2)
        .map(|p| i16::from_le_bytes([p[0], p[1]]))
        .collect()
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let plugin = StationVoice::new(
        Settings::from_map(&Default::default()),
        Server::start().await.unwrap(),
    );
    for (sentence, count) in [
        ("Сегодня в Москве плюс три градуса. ", 21),
        ("А что будет завтра? ", 36),
        ("Какой прекрасный день! ", 31),
        (
            "на прогулке мы увидели необычные деревья и услышали щебет птиц ",
            12,
        ),
    ] {
        let text = sentence.repeat(count);
        let parts = split_text(&text, CHUNK_CHARS);
        let a = samples(&plugin, &parts[0]).await;
        let b = samples(&plugin, &parts[1]).await;
        let full = samples(&plugin, &text).await;
        println!(
            "{sentence} {} + {} = {}, equal: {}",
            a.len(),
            b.len(),
            full.len(),
            full == [a.as_slice(), b.as_slice()].concat()
        );
        for level in [0, 32, 128, 256] {
            let tail = a
                .iter()
                .rev()
                .take_while(|v| v.unsigned_abs() <= level)
                .count();
            let head = b.iter().take_while(|v| v.unsigned_abs() <= level).count();
            println!(
                "level {level}: {tail} + {head} samples, {} ms",
                (tail + head) * 1000 / TTS_RATE as usize
            );
        }
        println!("edges: {:?} {:?}", &a[a.len() - 6..], &b[..6]);
    }
}
