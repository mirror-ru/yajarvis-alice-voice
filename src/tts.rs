use crate::{config::*, text::split_text, ws};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, IoSlice};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use tokio::time::{Duration, Instant, timeout, timeout_at};
use tokio_tungstenite::tungstenite::Message;

const FIRST_AUDIO: Duration = Duration::from_secs(25);
const FIRST_CONNECT: Duration = Duration::from_secs(8);
// После получения текста ограничиваем ожидание фонового рукопожатия.
const PRECONNECT_WAIT: Duration = Duration::from_secs(1);
// Оставляем время на повтор, если UniProxy принял текст, но не прислал звук.
const FIRST_BLOCK_WAIT: Duration = Duration::from_secs(3);
const AUDIO_GAP: Duration = Duration::from_secs(12);

pub struct Job {
    pub text: String,
    pub voice: String,
    pub speed: f64,
    pub ws_url: String,
}

async fn buffered(job: Job, idle: &Idle) -> Result<Vec<u8>, String> {
    let mut pcm = Vec::new();
    timeout(
        Duration::from_secs(55),
        synthesize(job, &mut Output::Buffer(&mut pcm), idle),
    )
    .await
    .map_err(|_| "Превышено время синтеза без потока")??;
    Ok(pcm)
}

enum Output<'a, 'b> {
    Buffer(&'a mut Vec<u8>),
    Http(&'a mut tokio::net::tcp::WriteHalf<'b>, bool),
}

async fn write_chunk(
    writer: &mut (impl tokio::io::AsyncWrite + Unpin),
    pcm: &[u8],
) -> io::Result<()> {
    let size = format!("{:x}\r\n", pcm.len());
    let mut parts = [
        IoSlice::new(size.as_bytes()),
        IoSlice::new(pcm),
        IoSlice::new(b"\r\n"),
    ];
    let mut remaining = &mut parts[..];
    while !remaining.is_empty() {
        let written = writer.write_vectored(remaining).await?;
        if written == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        IoSlice::advance_slices(&mut remaining, written);
    }
    Ok(())
}

#[tokio::test]
async fn partial_writes_preserve_http_chunk() {
    let (mut writer, mut reader) = tokio::io::duplex(4);
    let mut received = [0; 11];
    let (write, read) = tokio::join!(
        write_chunk(&mut writer, b"abcdef"),
        reader.read_exact(&mut received)
    );
    write.unwrap();
    read.unwrap();
    assert_eq!(&received, b"6\r\nabcdef\r\n");
}

impl Output<'_, '_> {
    async fn write(&mut self, pcm: &[u8]) -> Result<(), String> {
        match self {
            Self::Buffer(buffer) => {
                if buffer.len() + pcm.len() > 3_000_000 {
                    return Err("Текст слишком длинный для озвучки без потока".into());
                }
                buffer.extend_from_slice(pcm);
            }
            Self::Http(socket, started) => {
                let io = |e: std::io::Error| e.to_string();
                if !*started {
                    socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/x-pcm\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").await.map_err(io)?;
                    *started = true;
                }
                write_chunk(*socket, pcm).await.map_err(io)?;
            }
        }
        Ok(())
    }
}

const PING_INTERVAL: Duration = Duration::from_secs(20);
const PRECONNECT_TTL: Duration = Duration::from_secs(20);
const PONG_WAIT: Duration = Duration::from_secs(5);
const MAX_BACKOFF: Duration = Duration::from_secs(60);
type Host = jarvis_plugin_sdk::process::HostLink;

struct Connection {
    url: String,
    persistent: bool,
    take: tokio::sync::oneshot::Sender<()>,
    ready: tokio::sync::oneshot::Receiver<ws::Ws>,
}

#[derive(Default)]
struct Session {
    profile: Option<String>,
    generation: u64,
    host: Option<Host>,
    connection: Option<Connection>,
}

type Idle = Arc<Mutex<Session>>;

impl Session {
    fn has_connection(&mut self) -> bool {
        if self.connection.as_ref().is_some_and(|c| c.take.is_closed()) {
            self.connection = None;
        }
        self.connection.is_some()
    }

    fn end_dialog(&mut self) {
        self.profile = None;
        self.generation += 1;
        if self.connection.as_ref().is_some_and(|c| !c.persistent) {
            self.connection = None;
        }
    }

    fn event(&mut self, kind: &str, profile: &str) {
        match kind {
            "dialog.listening" | "dialog.thinking" | "dialog.speaking_start"
                if self.profile.as_deref() != Some(profile) =>
            {
                self.end_dialog();
                self.profile = Some(profile.to_owned());
            }
            "dialog.ended" if self.profile.as_deref() == Some(profile) => self.end_dialog(),
            _ => {}
        }
    }

    fn store(&mut self, url: String, socket: Option<ws::Ws>) {
        let persistent = socket.is_some();
        let (take, request) = tokio::sync::oneshot::channel();
        let (sender, ready) = tokio::sync::oneshot::channel();
        let host = self.host.clone();
        tokio::spawn(maintain_socket(url.clone(), socket, host, request, sender));
        self.connection = Some(Connection {
            url,
            persistent,
            take,
            ready,
        });
    }
}

async fn check_network(host: Option<&Host>) -> Result<(), String> {
    if let Some(host) = host {
        crate::check_route(&host.network().await?)?;
    }
    Ok(())
}

// Пока сокет свободен, только эта задача читает его. При запросе она отдаёт
// сокет целиком синтезу, а при сбое восстанавливает только соединение.
async fn maintain_socket(
    url: String,
    mut socket: Option<ws::Ws>,
    host: Option<Host>,
    mut request: tokio::sync::oneshot::Receiver<()>,
    mut sender: tokio::sync::oneshot::Sender<ws::Ws>,
) {
    let persistent = socket.is_some();
    let mut backoff = Duration::from_secs(1);
    let mut requested = false;
    loop {
        if socket.is_none() {
            let connect = async {
                check_network(host.as_ref()).await?;
                ws::connect(&url).await
            };
            tokio::select! {
                _ = sender.closed() => return,
                result = connect => socket = result.ok(),
            }
            if socket.is_none() && !persistent {
                return;
            }
        }
        if let Some(mut ws) = socket.take() {
            if requested {
                let _ = sender.send(ws);
                return;
            }
            let mut deadline = Instant::now()
                + if persistent {
                    PING_INTERVAL
                } else {
                    PRECONNECT_TTL
                };
            let mut waiting_for_pong = false;
            loop {
                tokio::select! {
                    biased;
                    result = &mut request => {
                        if result.is_ok() { let _ = sender.send(ws); }
                        return;
                    }
                    _ = tokio::time::sleep_until(deadline) => {
                        if !persistent { return; }
                        if waiting_for_pong { break; }
                        let probe = async {
                            check_network(host.as_ref()).await?;
                            ws::send(&mut ws, Message::Ping(Vec::new())).await
                        };
                        let sent = tokio::select! {
                            _ = sender.closed() => return,
                            result = timeout(PONG_WAIT, probe) => result,
                        };
                        if !matches!(sent, Ok(Ok(()))) { break; }
                        waiting_for_pong = true;
                        deadline = Instant::now() + PONG_WAIT;
                    }
                    frame = ws::recv(&mut ws) => match frame {
                        Ok(Some(Message::Pong(data))) if waiting_for_pong && data.is_empty() => {
                            waiting_for_pong = false;
                            deadline = Instant::now() + PING_INTERVAL;
                            backoff = Duration::from_secs(1);
                        }
                        Ok(Some(Message::Close(_)) | None) | Err(_) => break,
                        _ => {}
                    },
                }
            }
        }
        if !persistent || requested {
            return;
        }
        tokio::select! {
            _ = sender.closed() => return,
            result = &mut request => {
                if result.is_err() { return; }
                requested = true;
            }
            _ = tokio::time::sleep(backoff) => backoff = (backoff * 2).min(MAX_BACKOFF),
        }
    }
}
async fn initial_connection(
    url: &str,
    deadline: Instant,
    retry: &mut bool,
) -> Result<ws::Ws, String> {
    let start = Instant::now();
    let first = timeout_at(deadline.min(start + FIRST_CONNECT), ws::handshake(url)).await;
    let reason = match first {
        Ok(Ok(socket)) => return Ok(socket),
        Ok(Err(error)) if !ws::transient(&error) => {
            return Err(format!("WebSocket error: {error}"));
        }
        Ok(Err(_)) => "сетевая ошибка",
        Err(_) => "таймаут",
    };
    *retry = false;
    eprintln!(
        "[alice-voice] UniProxy: повтор подключения ({reason}, {} мс)",
        start.elapsed().as_millis()
    );
    timeout_at(deadline, ws::connect(url))
        .await
        .map_err(|_| "Таймаут повторного подключения к UniProxy")?
}

async fn synthesize(job: Job, out: &mut Output<'_, '_>, idle: &Idle) -> Result<(), String> {
    let mut deadline = Instant::now() + FIRST_AUDIO;
    let mut retry_available = true;
    let (generation, cached) = {
        let mut session = idle.lock().unwrap();
        (session.generation, session.connection.take())
    };
    let prepared = match cached {
        Some(c) if c.url == job.ws_url => {
            let _ = c.take.send(());
            timeout(PRECONNECT_WAIT, c.ready)
                .await
                .ok()
                .and_then(Result::ok)
        }
        _ => None,
    };
    let mut socket = match prepared {
        Some(socket) => socket,
        None => initial_connection(&job.ws_url, deadline, &mut retry_available).await?,
    };

    let parts = split_text(&job.text, CHUNK_CHARS);
    for (index, part) in parts.iter().enumerate() {
        let started = Instant::now();
        let mut attempt_deadline = if retry_available {
            deadline.min(started + FIRST_BLOCK_WAIT)
        } else {
            deadline
        };
        'attempt: loop {
            let mut total = 0usize;
            let msg_id = ws::message_id();
            let request = json!({
                "event": {
                    "header": {"namespace": "TTS", "name": "Generate", "messageId": msg_id},
                    "payload": {"text": part, "voice": job.voice, "lang": LANG, "format": TTS_FORMAT, "speed": job.speed}
                }
            });
            let mut send_error = timeout_at(attempt_deadline, ws::send_json(&mut socket, request))
                .await
                .map_err(|_| "Таймаут отправки текста в UniProxy".to_string())
                .and_then(|result| result)
                .err();
            let mut stream_id: Option<u32> = None;

            loop {
                let frame = match send_error.take() {
                    Some(error) => Err(error),
                    None => timeout_at(attempt_deadline, ws::recv(&mut socket))
                        .await
                        .map_err(|_| {
                            "UniProxy не передал звук или конец потока вовремя".to_string()
                        })
                        .and_then(|result| result),
                };
                if total == 0
                    && retry_available
                    && Instant::now() < deadline
                    && matches!(frame, Ok(None | Some(Message::Close(_))) | Err(_))
                {
                    retry_available = false;
                    let reason = match &frame {
                        Err(_) if Instant::now() >= attempt_deadline => "таймаут",
                        Err(_) => "ошибка передачи",
                        _ => "соединение закрыто",
                    };
                    eprintln!(
                        "[alice-voice] UniProxy: повтор части {}/{} до начала звука ({reason}, {} мс)",
                        index + 1,
                        parts.len(),
                        started.elapsed().as_millis()
                    );
                    attempt_deadline = deadline;
                    drop(socket);
                    socket = timeout_at(deadline, ws::connect(&job.ws_url))
                        .await
                        .map_err(|_| "Таймаут повторного подключения к UniProxy")??;
                    continue 'attempt;
                }
                let frame = frame.and_then(|frame| match frame {
                    None => Err("Connection closed".into()),
                    Some(Message::Close(_)) => Err("Connection closed by server".into()),
                    Some(frame) => Ok(frame),
                }).map_err(|error| {
                    if total == 0 {
                        return error;
                    }
                    format!(
                        "UniProxy: обрыв во время озвучки, часть {}/{}, передано {} байт PCM в этой части: {error}",
                        index + 1, parts.len(), total
                    )
                })?;
                match frame {
                    Message::Text(t) => {
                        let Ok(v) = serde_json::from_str::<Value>(&t) else {
                            continue;
                        };
                        if let Some(sc) = v.get("streamcontrol") {
                            let sid = sc["streamId"]
                                .as_u64()
                                .and_then(|id| u32::try_from(id).ok());
                            if sc["action"].as_u64() == Some(0) && sid.is_some() && stream_id == sid
                            {
                                break;
                            }
                        } else if let Some(d) = v.get("directive") {
                            let header = &d["header"];
                            match header["name"].as_str() {
                                Some("Speak")
                                    if header["refMessageId"].as_str() == Some(&msg_id) =>
                                {
                                    stream_id = Some(
                                        header["streamId"]
                                            .as_u64()
                                            .and_then(|id| u32::try_from(id).ok())
                                            .ok_or("Некорректный streamId в Speak")?,
                                    );
                                }
                                Some("EventException" | "Error") => {
                                    if header["refMessageId"]
                                        .as_str()
                                        .is_some_and(|id| id != msg_id)
                                    {
                                        continue;
                                    }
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
                            let write_started = Instant::now();
                            let result = timeout(AUDIO_GAP, out.write(&data[4..])).await;
                            let elapsed = write_started.elapsed();
                            if result.is_err() || elapsed >= Duration::from_secs(1) {
                                eprintln!(
                                    "[alice-voice] Запись PCM: часть {}/{}, передано {} байт до блока, ожидание {} мс",
                                    index + 1,
                                    parts.len(),
                                    total,
                                    elapsed.as_millis()
                                );
                            }
                            result.map_err(|_| "Ядро не забирает звук")??;
                            total += data.len() - 4;
                            deadline = Instant::now() + AUDIO_GAP;
                            attempt_deadline = deadline;
                        }
                    }
                    _ => {}
                }
            }
            if total == 0 {
                return Err("Синтез Яндекса вернул пустой звук".into());
            }
            if total % 2 != 0 {
                return Err("Неполный сэмпл PCM16".into());
            }
            break;
        }
    }
    // Возвращаем соединение только после полного ответа, включая конец последней части.
    {
        let mut session = idle.lock().unwrap();
        // Пока шёл синтез, разговор мог закончиться или смениться профиль.
        if generation != session.generation {
            return Ok(());
        }
        if !session.has_connection() {
            session.store(job.ws_url, Some(socket));
        }
    }
    Ok(())
}
const JOB_TTL: Duration = Duration::from_secs(60);
const MAX_PENDING: usize = 16;
const MAX_ACTIVE: usize = 4;
const SLOT_WAIT: Duration = Duration::from_millis(200);

async fn acquire_slot(
    slots: &tokio::sync::Semaphore,
) -> Result<tokio::sync::SemaphorePermit<'_>, String> {
    timeout(SLOT_WAIT, slots.acquire())
        .await
        .map_err(|_| "Слишком много запросов озвучки")?
        .map_err(|_| "Плагин остановлен".into())
}

type Jobs = Arc<Mutex<HashMap<String, (Instant, Job)>>>;

/// Локальный мост WebSocket -> HTTP chunked.
#[derive(Clone)]
pub struct Server {
    shutdown: tokio::sync::watch::Sender<bool>,
    port: u16,
    jobs: Jobs,
    slots: Arc<tokio::sync::Semaphore>,
    idle: Idle,
}

impl Server {
    pub async fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let jobs = Jobs::default();
        let shared = jobs.clone();
        let slots = Arc::new(tokio::sync::Semaphore::new(MAX_ACTIVE));
        let http_slots = slots.clone();
        let idle = Idle::default();
        let http_idle = idle.clone();
        let (shutdown, mut stopped) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            let mut clients = tokio::task::JoinSet::new();
            loop {
                let accepted = tokio::select! {
                    biased;
                    _ = stopped.changed() => break,
                    _ = clients.join_next(), if !clients.is_empty() => continue,
                    result = listener.accept(), if clients.len() < MAX_ACTIVE + MAX_PENDING => result,
                };
                match accepted {
                    Ok((socket, _)) => {
                        let slots = http_slots.clone();
                        let jobs = shared.clone();
                        let idle = http_idle.clone();
                        clients.spawn(async move {
                            if let Err(e) = serve(socket, jobs, idle, &slots).await {
                                eprintln!("[alice-voice] TTS stream: {e}");
                            }
                        });
                    }
                    Err(e) => {
                        eprintln!("[alice-voice] accept: {e}");
                        tokio::select! {
                            _ = stopped.changed() => break,
                            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                        }
                    }
                }
            }
        });
        Ok(Self {
            shutdown,
            port,
            jobs,
            slots,
            idle,
        })
    }

    pub fn dialog_event(&self, params: &Value, url: String) {
        if let (Some(kind), Some(profile)) = (params["type"].as_str(), params["profile"].as_str()) {
            let mut session = self.idle.lock().unwrap();
            session.event(kind, profile);
            if kind != "dialog.thinking"
                || params["engine"] != "classic"
                || session.has_connection()
                || *self.shutdown.borrow()
            {
                return;
            }
            session.store(url, None);
        }
    }

    pub(crate) fn set_host(&self, host: Host) {
        self.idle.lock().unwrap().host = Some(host);
    }

    pub(crate) async fn check_network(&self) -> Result<(), String> {
        let host = self.idle.lock().unwrap().host.clone();
        let result = check_network(host.as_ref()).await;
        if result.is_err() {
            self.disconnect();
        }
        result
    }

    pub(crate) fn disconnect(&self) {
        let mut session = self.idle.lock().unwrap();
        session.generation += 1;
        session.connection = None;
    }
    pub fn stop(&self) {
        self.shutdown.send_replace(true);
        self.slots.close();
        self.jobs.lock().unwrap().clear();
        self.disconnect();
    }

    pub async fn buffered(&self, job: Job) -> Result<Vec<u8>, String> {
        let mut stopped = self.shutdown.subscribe();
        if *stopped.borrow() {
            return Err("Плагин остановлен".into());
        }
        let _permit = acquire_slot(&self.slots).await?;
        tokio::select! {
            _ = stopped.changed() => Err("Плагин остановлен".into()),
            result = buffered(job, &self.idle) => result,
        }
    }

    pub fn register(&self, job: Job) -> Result<String, String> {
        let token = ws::message_id();
        let mut jobs = self.jobs.lock().unwrap();
        if *self.shutdown.borrow() {
            return Err("Плагин остановлен".into());
        }
        if jobs.len() >= MAX_PENDING {
            return Err("Слишком много ожидающих запросов озвучки".into());
        }
        jobs.insert(token.clone(), (Instant::now(), job));
        let pending = Arc::downgrade(&self.jobs);
        let expired = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(JOB_TTL).await;
            if let Some(jobs) = pending.upgrade() {
                jobs.lock().unwrap().remove(&expired);
            }
        });
        Ok(format!("http://127.0.0.1:{}/tts/{token}", self.port))
    }
}

async fn serve(
    mut socket: TcpStream,
    jobs: Jobs,
    idle: Idle,
    slots: &tokio::sync::Semaphore,
) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let mut request = Vec::new();
    let mut buf = [0u8; 1024];
    let deadline = Instant::now() + Duration::from_secs(5);
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = timeout_at(deadline, socket.read(&mut buf))
            .await
            .map_err(|_| "request timeout")?
            .map_err(io)?;
        if n == 0 || request.len() + n > 4096 {
            return Err("bad request".into());
        }
        request.extend_from_slice(&buf[..n]);
    }
    let request = String::from_utf8_lossy(&request);
    let mut fields = request.split_whitespace();
    let token = fields
        .next()
        .filter(|method| *method == "GET")
        .and_then(|_| fields.next())
        .and_then(|path| path.strip_prefix("/tts/"));
    let job = token.and_then(|t| jobs.lock().unwrap().remove(t));
    let Some((_, job)) = job.filter(|(created, _)| created.elapsed() < JOB_TTL) else {
        return socket
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .await
            .map_err(io);
    };

    let (mut reader, mut writer) = socket.split();
    let permit = tokio::select! {
        biased;
        _ = reader.read(&mut buf) => return Ok(()),
        permit = acquire_slot(slots) => permit,
    };
    let _permit = match permit {
        Ok(permit) => permit,
        Err(error) => {
            writer
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .map_err(io)?;
            return Err(error);
        }
    };
    let mut output = Output::Http(&mut writer, false);
    let result = tokio::select! {
        biased;
        read = reader.read(&mut buf) => {
            if matches!(output, Output::Http(_, true)) {
                match read {
                    Ok(0) => eprintln!("[alice-voice] YaJarvis закрыл поток до завершения озвучки"),
                    Err(error) => return Err(format!("Обрыв связи с YaJarvis во время озвучки: {error}")),
                    Ok(_) => {}
                }
            }
            return Ok(());
        }
        result = synthesize(job, &mut output, &idle) => result,
    };
    if let Err(error) = result {
        if matches!(output, Output::Http(_, false)) {
            socket
                .write_all(
                    b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .await
                .map_err(io)?;
        }
        return Err(error);
    }
    writer.write_all(b"0\r\n\r\n").await.map_err(io)?;
    writer.shutdown().await.map_err(io)
}
