use alice_voice::{StationVoice, config::Settings, tts::Server};
use jarvis_plugin_sdk::Plugin;
use serde_json::json;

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
    let phrases = [
        "Готово.",
        "Сейчас в Москве три часа пятнадцать минут.",
        "В пятницу будет облачно. Утром ожидается небольшой дождь, а к вечеру ветер стихнет.",
    ];
    let delays = [0, 1, 4, 7, 9, 1, 4, 7, 9, 1, 4, 7, 9];
    for (index, delay) in delays.into_iter().enumerate() {
        tokio::time::sleep(std::time::Duration::from_secs(delay)).await;
        let start = Instant::now();
        let reply = plugin
            .request(
                "tts.speak",
                json!({"stream":true,"text":phrases[index % phrases.len()]}),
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
        if first.is_none()
            || !response.starts_with(b"HTTP/1.1 200")
            || !response.ends_with(b"0\r\n\r\n")
        {
            return Err("Синтез не завершён".into());
        }
        println!(
            "Пауза {delay} с, фраза {}, первый PCM: {:?}, полный ответ: {:?}, байт: {}",
            index % phrases.len(),
            first,
            start.elapsed(),
            response.len()
        );
    }
    Ok(())
}
