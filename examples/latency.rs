use jarvis_plugin_sdk::Plugin;
use serde_json::json;
use station_voice_rs::{StationVoice, config::Settings, tts::Server};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::Instant,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let plugin = StationVoice::new(
        Settings::from_map(&Default::default()),
        Server::start().await?,
    );
    for _ in 0..5 {
        let start = Instant::now();
        let reply = plugin
            .request(
                "tts.speak",
                json!({"stream":true,"text":"Добрый день! Сейчас три часа пятнадцать минут."}),
            )
            .await?;
        let url = reply["stream"]["url"]
            .as_str()
            .unwrap()
            .strip_prefix("http://")
            .unwrap();
        let (address, path) = url.split_once('/').unwrap();
        let mut socket = TcpStream::connect(address).await?;
        socket
            .write_all(format!("GET /{path} HTTP/1.1\r\nHost: {address}\r\n\r\n").as_bytes())
            .await?;
        let mut response = Vec::new();
        let mut buffer = [0; 8192];
        let mut first = None;
        loop {
            let size = socket.read(&mut buffer).await?;
            if size == 0 {
                break;
            }
            response.extend_from_slice(&buffer[..size]);
            if first.is_none()
                && response
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .is_some_and(|offset| {
                        let body = &response[offset + 4..];
                        body.windows(2)
                            .position(|w| w == b"\r\n")
                            .is_some_and(|line| body.len() >= line + 4)
                    })
            {
                first = Some(start.elapsed());
            }
        }
        if !response.starts_with(b"HTTP/1.1 200") || !response.ends_with(b"0\r\n\r\n") {
            return Err("Синтез не завершён".into());
        }
        println!(
            "Первый PCM через HTTP: {:?}, полный ответ: {:?}, байт: {}",
            first,
            start.elapsed(),
            response.len()
        );
    }
    Ok(())
}
