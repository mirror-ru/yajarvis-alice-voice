use jarvis_plugin_sdk::process;
use station_voice_rs::{StationVoice, config::Settings};

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let server = station_voice_rs::tts::Server::start().await?;
    process::serve_rpc(move |init, host| {
        Ok(Box::new(
            StationVoice::new(Settings::from_map(&init.settings), server).with_host(host),
        ))
    })
    .await
}
