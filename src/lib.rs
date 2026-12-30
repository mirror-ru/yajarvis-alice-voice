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
    host: Option<jarvis_plugin_sdk::process::HostLink>,
    settings: RwLock<Settings>,
    server: tts::Server,
}

impl StationVoice {
    pub fn new(settings: Settings, server: tts::Server) -> Self {
        Self {
            host: None,
            settings: RwLock::new(settings),
            server,
        }
    }

    pub fn with_host(mut self, host: jarvis_plugin_sdk::process::HostLink) -> Self {
        self.host = Some(host);
        self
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
        if let Some(host) = &self.host {
            check_route(&host.network().await?)?;
        }
        let settings = self.settings();
        let voice = if settings.voice == PROFILE_VOICE {
            params["voice"]
                .as_str()
                .filter(|v| VOICES.iter().any(|(id, _)| id == v))
                .unwrap_or(DEFAULT_VOICE)
                .to_owned()
        } else {
            settings.voice
        };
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

fn check_route(route: &Value) -> Result<(), String> {
    if let Some(error) = route["error"].as_str() {
        return Err(format!("Сеть YaJarvis: {error}"));
    }
    if route["socks"].is_string() {
        return Err("Для озвучки отключите VPN в настройках плагина «Озвучка Яндекс»".into());
    }
    if route.as_object().is_some_and(|map| map.is_empty()) {
        return Ok(());
    }
    Err("Неизвестный сетевой маршрут YaJarvis".into())
}

#[test]
fn only_direct_network_route_is_supported() {
    assert!(check_route(&json!({})).is_ok());
    assert!(
        check_route(&json!({"socks":"127.0.0.1:1234"}))
            .unwrap_err()
            .contains("VPN")
    );
    assert!(
        check_route(&json!({"error":"нет сети"}))
            .unwrap_err()
            .contains("нет сети")
    );
    assert!(check_route(&Value::Null).is_err());
}

impl Plugin for StationVoice {
    fn stop(&self) {
        self.server.stop();
    }

    fn configure(&self, settings: Map<String, Value>) {
        *self.settings.write().unwrap() = Settings::from_map(&settings);
    }

    fn request(&self, method: &str, params: Value) -> Response<'_> {
        let method = method.to_owned();
        Box::pin(async move {
            let result = match method.as_str() {
                // Ядро опрашивает плагины о голосовых командах. Для TTS null означает «не обработано».
                "command" => Ok(Value::Null),
                "event" => {
                    self.server
                        .dialog_event(&params, self.settings().ws_url, self.host.clone());
                    Ok(Value::Null)
                }
                "tts.speak" => self.speak(params).await,
                "tts.voices" => Ok(VOICES
                    .iter()
                    .map(|(id, name)| json!({"id": id, "name": format!("{name} ({id})")}))
                    .collect()),
                _ => Err(format!("unsupported_method: {method}")),
            };
            if let Err(e) = &result {
                eprintln!("[alice-voice] {method}: {e}");
            }
            result
        })
    }
}
