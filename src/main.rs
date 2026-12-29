use base64::{Engine as _, engine::general_purpose::STANDARD};
use jarvis_plugin_sdk::{Map, Plugin, Response, process, streaming_stt as sdk};
use serde_json::{Value, json};
use station_voice_rs::config::*;
use station_voice_rs::{audio, stt, tts};
use std::collections::HashMap;
use std::sync::{Mutex, RwLock};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Duration, Instant, timeout};

struct Session {
    offer: sdk::Open,
    received: u32,
    created: Instant,
    input: mpsc::UnboundedSender<stt::Input>,
    result: Option<oneshot::Receiver<Result<String, String>>>,
    task: tokio::task::JoinHandle<()>,
}

struct StationVoice {
    settings: RwLock<Settings>,
    sessions: Mutex<HashMap<u64, Session>>,
    server: tts::Server,
}

fn parse<T>(params: Value) -> Result<T, String>
where
    T: for<'de> serde::Deserialize<'de>, // maybe will replace for DeserializeOwned (same type)
{
    if !params.is_object() {
        return Err("invalid_request".into());
    }
    serde_json::from_value(params).map_err(|_| "invalid_request".into())
}

impl StationVoice {
    fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    fn open(&self, params: Value) -> Result<Value, String> {
        let offer: sdk::Open = parse(params)?;
        if !offer.supported() {
            return Ok(json!(sdk::OpenReply::Unsupported));
        }
        let session = offer.session;
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, s| {
            let alive = s.created.elapsed().as_secs() < 90;
            if !alive {
                s.task.abort();
            }
            alive
        });
        if sessions.contains_key(&session) || sessions.len() >= 4 {
            return Err("busy".into());
        }
        let r = stt::start(
            self.settings().ws_url,
            Duration::from_secs(60),
            Duration::from_secs(3),
        );
        sessions.insert(
            session,
            Session {
                offer,
                received: 0,
                created: Instant::now(),
                input: r.input,
                result: Some(r.result),
                task: r.task,
            },
        );
        Ok(json!(sdk::OpenReply::Ready {
            session,
            version: sdk::VERSION
        }))
    }

    fn feed(&self, params: Value) -> Result<Value, String> {
        let frame: sdk::Audio = parse(params)?;
        let mut sessions = self.sessions.lock().unwrap();
        let s = sessions.get_mut(&frame.session).ok_or("unknown_session")?;
        let pcm = frame.decode(&s.offer, s.received)?;
        s.received += pcm.len() as u32;
        // Задача могла уже получить финал от сервера: лишний звук отбрасываем
        let _ = s.input.send(stt::Input::Audio(pcm));
        Ok(json!(sdk::Ack {
            session: frame.session,
            received: s.received
        }))
    }

    async fn end(&self, params: Value) -> Result<Value, String> {
        let end: sdk::End = parse(params)?;
        let result = {
            let mut sessions = self.sessions.lock().unwrap();
            let s = sessions.get_mut(&end.session).ok_or("unknown_session")?;
            if s.received != end.samples {
                return Err("invalid_end".into());
            }
            let _ = s.input.send(stt::Input::End);
            s.result.take().ok_or("invalid_end")?
        };
        let outcome = timeout(Duration::from_millis(3800), result).await;
        self.cancel_session(end.session);
        let mut text = outcome
            .map_err(|_| "ASR timeout")?
            .map_err(|_| "cancelled")??;
        let mut limit = text.len().min(sdk::MAX_TEXT_BYTES);
        while !text.is_char_boundary(limit) {
            limit -= 1;
        }
        text.truncate(limit);
        Ok(json!(sdk::Final {
            session: end.session,
            samples: end.samples,
            text
        }))
    }

    fn cancel_session(&self, id: u64) {
        if let Some(s) = self.sessions.lock().unwrap().remove(&id) {
            s.task.abort();
        }
    }

    /// Старый путь: целый WAV (вызовы вне Classic).
    async fn transcribe(&self, params: Value) -> Result<Value, String> {
        let b64 = params["audio_b64"].as_str().ok_or("Missing 'audio_b64'")?;
        let wav = STANDARD
            .decode(b64)
            .map_err(|e| format!("Invalid base64: {e}"))?;
        let pcm = audio::pcm_from_wav(&wav)?;
        if pcm.is_empty() {
            return Ok(json!({"text": ""}));
        }
        let r = stt::start(
            self.settings().ws_url,
            Duration::from_secs(43),
            Duration::from_secs(15),
        );
        for chunk in pcm.chunks(1600) {
            let _ = r.input.send(stt::Input::Audio(chunk.to_vec()));
        }
        let _ = r.input.send(stt::Input::End);
        let text = r.result.await.map_err(|_| "cancelled")??;
        Ok(json!({"text": text}))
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
                sdk::OPEN => self.open(params),
                sdk::FEED => self.feed(params),
                sdk::END => self.end(params).await,
                sdk::CANCEL => {
                    let cancel: sdk::Cancel = parse(params)?;
                    self.cancel_session(cancel.session);
                    Ok(Value::Null)
                }
                "stt.transcribe" => self.transcribe(params).await,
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

    fn stop(&self) {
        for (_, s) in self.sessions.lock().unwrap().drain() {
            s.task.abort();
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let server = tts::Server::start().await?;
    process::serve_rpc(move |init, _host| {
        Ok(Box::new(StationVoice {
            // Здесь ядро отдаёт сохранённые настройки после перезагрузки
            settings: RwLock::new(Settings::from_map(&init.settings)),
            sessions: Mutex::default(),
            server,
        }))
    })
    .await
}
