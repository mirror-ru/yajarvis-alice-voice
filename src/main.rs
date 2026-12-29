use jarvis_plugin_sdk::process;
use alice_voice::{StationVoice, config::Settings};

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let server = alice_voice::tts::Server::start().await?;
    process::serve_rpc(move |init, host| {
        Ok(Box::new(
            StationVoice::new(Settings::from_map(&init.settings), server).with_host(host),
        ))
    })
    .await
}
