use base64::{Engine as _, engine::general_purpose::STANDARD};
use jarvis_plugin_sdk::{Map, Plugin, Response, process};
use serde_json::{Value, json};
use station_voice_rs::config::*;
use station_voice_rs::tts;
use std::sync::RwLock;
use tokio::sync::mpsc;

struct StationVoice {
    settings: RwLock<Settings>,
    server: tts::Server,
}

impl StationVoice {
    fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    async fn speak(&self, params: Value) -> Result<Value, String> {
        let text: String = params["text"]
            .as_str()
            .unwrap_or("")
            .trim()
            .chars()
            .take(MAX_TEXT_CHARS)
            .collect();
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
            text,
            voice,
            speed: settings.speed,
            ws_url: settings.ws_url,
        };

        if params["stream"] == true {
            return Ok(json!({
                "stream": {
                    "url": self.server.register(job),
                    "method": "GET",
                    "rate": TTS_RATE,
                    "format": "pcm",
                    "timeout_ms": 30000
                },
                "fallback_on_error": true
            }));
        }

        let (tx, mut rx) = mpsc::unbounded_channel();
        tts::synthesize(job, tx).await?;
        let mut pcm = Vec::new();
        while let Some(chunk) = rx.recv().await {
            pcm.extend(chunk);
        }
        // Кадр RPC ограничен 4 МиБ, а base64 увеличивает объём на треть
        if pcm.len() > 3_000_000 {
            return Err("Текст слишком длинный для озвучки без потока".into());
        }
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

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let server = tts::Server::start().await?;
    process::serve_rpc(move |init, _host| {
        Ok(Box::new(StationVoice {
            // Здесь ядро отдаёт сохранённые настройки после перезагрузки
            settings: RwLock::new(Settings::from_map(&init.settings)),
            server,
        }))
    })
    .await
}
