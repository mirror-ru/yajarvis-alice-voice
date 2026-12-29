use crate::{config::*, text::split_text, ws};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::tungstenite::Message;

pub struct Job {
    pub text: String,
    pub voice: String,
    pub speed: f64,
    pub ws_url: String,
}

/// Отправляет PCM в канал по мере прихода кадров.
pub async fn synthesize(job: Job, out: mpsc::UnboundedSender<Vec<u8>>) -> Result<(), String> {
    let mut socket = ws::connect(&job.ws_url).await?;
    let mut total = 0usize;

    for part in split_text(&job.text, CHUNK_CHARS) {
        let msg_id = ws::message_id();
        let request = json!({
            "event": {
                "header": {"namespace": "TTS", "name": "Generate", "messageId": msg_id},
                "payload": {"text": part, "voice": job.voice, "lang": LANG, "format": TTS_FORMAT, "speed": job.speed}
            }
        });
        ws::send_json(&mut socket, request).await?;
        let mut stream_id: Option<u32> = None;

        loop {
            match ws::recv(&mut socket).await?.ok_or("Connection closed")? {
                Message::Text(t) => {
                    let Ok(v) = serde_json::from_str::<Value>(&t) else {
                        continue;
                    };
                    if let Some(sc) = v.get("streamcontrol") {
                        let sid = sc["streamId"].as_u64().unwrap_or(0) as u32;
                        if sc["action"].as_u64() == Some(0) && stream_id == Some(sid) {
                            break;
                        }
                    } else if let Some(d) = v.get("directive") {
                        let header = &d["header"];
                        match header["name"].as_str() {
                            Some("Speak") if header["refMessageId"].as_str() == Some(&msg_id) => {
                                stream_id = Some(header["streamId"].as_u64().unwrap_or(0) as u32);
                            }
                            Some("EventException" | "Error") => {
                                let error = d["payload"]["error"]["message"]
                                    .as_str()
                                    .unwrap_or("unknown error");
                                return Err(format!("TTS server error: {error}"));
                            }
                            _ => {}
                        }
                    }
                }
                Message::Binary(data) if data.len() > 4 => {
                    let sid = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                    if stream_id == Some(sid) {
                        total += data.len() - 4;
                        // Получатель закрыт: пользователь перебил или сказал «стоп»
                        out.send(data[4..].to_vec()).map_err(|_| "cancelled")?;
                    }
                }
                Message::Close(_) => return Err("Connection closed by server".into()),
                _ => {}
            }
        }
    }

    if total == 0 {
        return Err("Синтез Яндекса вернул пустой звук".into());
    }
    Ok(())
}

type Jobs = Arc<Mutex<HashMap<String, (Instant, Job)>>>;

/// Локальный мост WebSocket -> HTTP chunked.
#[derive(Clone)]
pub struct Server {
    port: u16,
    jobs: Jobs,
}

impl Server {
    pub async fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let jobs = Jobs::default();
        let shared = jobs.clone();
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((socket, _)) => {
                        let jobs = shared.clone();
                        tokio::spawn(async move {
                            if let Err(e) = serve(socket, jobs).await {
                                eprintln!("[station-voice-rs] TTS stream: {e}");
                            }
                        });
                    }
                    Err(e) => {
                        eprintln!("[station-voice-rs] accept: {e}");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        });
        Ok(Self { port, jobs })
    }

    pub fn register(&self, job: Job) -> String {
        let token = ws::message_id();
        let mut jobs = self.jobs.lock().unwrap();
        jobs.retain(|_, (created, _)| created.elapsed().as_secs() < 60);
        jobs.insert(token.clone(), (Instant::now(), job));
        format!("http://127.0.0.1:{}/tts/{token}", self.port)
    }
}

async fn serve(mut socket: TcpStream, jobs: Jobs) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let mut request = Vec::new();
    let mut buf = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = timeout(WS_TIMEOUT, socket.read(&mut buf))
            .await
            .map_err(|_| "request timeout")?
            .map_err(io)?;
        if n == 0 || request.len() + n > 4096 {
            return Err("bad request".into());
        }
        request.extend_from_slice(&buf[..n]);
    }
    let request = String::from_utf8_lossy(&request);
    let token = request
        .split_whitespace()
        .nth(1)
        .and_then(|path| path.strip_prefix("/tts/"));
    let job = token.and_then(|t| jobs.lock().unwrap().remove(t));
    let Some((_, job)) = job else {
        return socket
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .map_err(io);
    };

    let (tx, mut rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(synthesize(job, tx));

    // Ошибка до первого звука: отдаём 502, ядро повторит запрос без потока
    let Some(first) = rx.recv().await else {
        socket
            .write_all(
                b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            )
            .await
            .map_err(io)?;
        return task.await.map_err(|e| e.to_string())?;
    };

    let sent = async {
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/x-pcm\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n")
            .await?;
        let mut next = Some(first);
        while let Some(chunk) = next {
            socket.write_all(format!("{:x}\r\n", chunk.len()).as_bytes()).await?;
            socket.write_all(&chunk).await?;
            socket.write_all(b"\r\n").await?;
            next = rx.recv().await;
        }
        Ok::<(), std::io::Error>(())
    }
    .await;

    if let Err(e) = sent {
        task.abort();
        return Err(e.to_string());
    }
    // При ошибке синтеза не шлём завершающий блок: ядро увидит обрыв
    task.await.map_err(|e| e.to_string())??;
    socket.write_all(b"0\r\n\r\n").await.map_err(io)?;
    socket.shutdown().await.map_err(io)
}
