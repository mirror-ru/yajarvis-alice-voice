use serde_json::{Map, Value};
use std::time::Duration;

pub const DEFAULT_WS_URL: &str = "wss://uniproxy.alice.yandex.net/uni.ws";
pub const DEFAULT_VOICE: &str = "shitova.us";
pub const PROFILE_VOICE: &str = "profile";
pub const WS_TIMEOUT: Duration = Duration::from_secs(25);
pub const LANG: &str = "ru-RU";
pub const TTS_FORMAT: &str = "audio/x-pcm;bit=16;rate=24000";
pub const TTS_RATE: u32 = 24_000;
pub const CHUNK_CHARS: usize = 700;
pub const MAX_TEXT_CHARS: usize = 8000;

pub const VOICES: &[(&str, &str)] = &[
    ("shitova.us", "Алиса"),
    ("alyss", "Алисс"),
    ("valtz", "Вальц"),
    ("jane", "Джейн"),
    ("ermil", "Ермил"),
    ("zahar", "Захар"),
    ("kolya", "Коля"),
    ("kostya", "Костя"),
    ("nastya", "Настя"),
    ("oksana", "Оксана"),
    ("good_oksana", "Оксана (мягкая)"),
    ("omazh", "Омаж"),
    ("sasha", "Саша"),
];

#[derive(Clone)]
pub struct Settings {
    pub voice: String,
    pub speed: f64,
    pub ws_url: String,
}

impl Settings {
    pub fn from_map(map: &Map<String, Value>) -> Self {
        let text = |key: &str, default: &str| {
            map.get(key)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .unwrap_or(default)
                .to_owned()
        };
        let speed = map
            .get("speed")
            .and_then(|v| v.as_f64().or_else(|| v.as_str()?.parse().ok()))
            .filter(|value| value.is_finite())
            .unwrap_or(1.0)
            .clamp(0.8, 1.3);
        Self {
            voice: map
                .get("voice")
                .and_then(Value::as_str)
                .filter(|voice| VOICES.iter().any(|(id, _)| id == voice))
                .unwrap_or(PROFILE_VOICE)
                .to_owned(),
            speed,
            ws_url: text("ws_url", DEFAULT_WS_URL),
        }
    }
}
