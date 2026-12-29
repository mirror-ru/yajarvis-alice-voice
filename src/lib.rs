pub mod config;
pub mod text;
pub mod tts;
pub mod ws;

use crate::config::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use jarvis_plugin_sdk::{Map, Plugin, Response};
use serde_json::{Value, json};

use std::sync::RwLock;

pub struct StationVoice {
    settings: RwLock<Settings>,
    server: tts::Server,
}

impl StationVoice {
    pub fn new(settings: Settings, server: tts::Server) -> Self {
        Self {
            settings: RwLock::new(settings),
            server,
        }
    }

    fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    async fn speak(&self, params: Value) -> Result<Value, String> {
        let text = params["text"].as_str().unwrap_or("").trim();
        if text.chars().nth(MAX_TEXT_CHARS).is_some() {
            return Err(format!("Текст превышает лимит в {MAX_TEXT_CHARS} символов"));
        }
        if text.is_empty() {
            return Err("Missing or empty 'text'".into());
        }
        let settings = self.settings();
        // Голос из профиля важнее, если он наш; иначе берём из настроек плагина
        let voice = params["voice"]
            .as_str()
            .filter(|v| VOICES.iter().any(|(id, _)| id == v))
            .map_or(settings.voice, str::to_owned);
        let job = tts::Job {
            text: text.to_owned(),
            voice,
            speed: settings.speed,
            ws_url: settings.ws_url,
        };

        if params["stream"] == true {
            return Ok(json!({
                "stream": {
                    "url": self.server.register(job)?,
                    "method": "GET",
                    "rate": TTS_RATE,
                    "format": "pcm",
                    "timeout_ms": 30000
                },
                "fallback_on_error": false
            }));
        }

        let pcm = self.server.buffered(job).await?;
        Ok(json!({"audio": STANDARD.encode(&pcm), "rate": TTS_RATE}))
    }
}

impl Plugin for StationVoice {
    fn configure(&self, settings: Map<String, Value>) {
        *self.settings.write().unwrap() = Settings::from_map(&settings);
    }

    fn request(&self, method: &str, params: Value) -> Response<'_> {
        let method = method.to_owned();
        Box::pin(async move {
            let result = match method.as_str() {
                "tts.speak" => self.speak(params).await,
                "tts.voices" => Ok(VOICES
                    .iter()
                    .map(|(id, name)| json!({"id": id, "name": name}))
                    .collect()),
                _ => Err(format!("unsupported_method: {method}")),
            };
            if let Err(e) = &result {
                eprintln!("[station-voice-rs] {method}: {e}");
            }
            result
        })
    }
}
