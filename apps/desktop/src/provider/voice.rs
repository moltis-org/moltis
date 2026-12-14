//! One cancellable voice playback per desktop provider. Credentials and audio
//! bytes stay in the native client, never in links or command-line arguments.
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};

use {
    anyhow::{Context, Result, ensure},
    moltis_client::{Endpoint, SecretString, api::Rpc},
    secrecy::ExposeSecret,
    serde::Deserialize,
    serde_json::{Value, json},
    tokio::{process::Command, sync::oneshot},
};

use crate::{data_conv::json_to_data, provider::connection::RuntimeCtx, sessions::MAIN_SESSION};

#[cfg(target_os = "macos")]
const PLAYER_HELP: &str = "Voice playback requires the macOS system player /usr/bin/afplay.";
#[cfg(not(target_os = "macos"))]
const PLAYER_HELP: &str =
    "Install FFmpeg with ffplay on PATH and restart Moltis to play voice clips.";

pub(crate) fn find_player() -> std::result::Result<PathBuf, &'static str> {
    #[cfg(target_os = "macos")]
    let candidates = [PathBuf::from("/usr/bin/afplay")].into_iter();
    #[cfg(not(target_os = "macos"))]
    let path = std::env::var_os("PATH").unwrap_or_default();
    #[cfg(not(target_os = "macos"))]
    let candidates = std::env::split_paths(&path).map(|dir| {
        dir.join(if cfg!(windows) {
            "ffplay.exe"
        } else {
            "ffplay"
        })
    });
    select_player(candidates)
}

// Never launch a player from an empty or relative PATH entry. Keep the
// verified path in native state, outside the gateway and UI payloads.
fn select_player(
    mut candidates: impl Iterator<Item = PathBuf>,
) -> std::result::Result<PathBuf, &'static str> {
    candidates
        .find(|path| path.is_absolute() && crate::executable::is_executable(path))
        .ok_or(PLAYER_HELP)
}

#[derive(Default)]
pub struct Playback {
    cancel: Option<oneshot::Sender<()>>,
}

#[derive(Deserialize)]
struct Request {
    chat: String,
    expected_generation: u64,
    reply_epoch: u64,
    target: crate::rich_reply::ReplyTarget,
}

impl Playback {
    pub fn receive(&mut self, ctx: RuntimeCtx, from: &str, message: &Value) {
        let Ok(request) = serde_json::from_value::<Request>(message.clone()) else {
            return;
        };
        // Dropping the previous sender interrupts both download and playback.
        self.cancel = None;
        if message["voice"] == "stop" {
            return;
        }
        let (cancel, stopped) = oneshot::channel();
        self.cancel = Some(cancel);
        let owner = from.to_owned();
        let origin = ctx.host.origin();
        tokio::spawn(async move {
            let result = tokio::select! {
                _ = stopped => Ok(false),
                _ = request.until_stale(&ctx) => Ok(false),
                result = request.play(&ctx) => result.map(|()|true),
            };
            let reply = match result {
                Ok(audio) => json!({"reply":"voice","ok":true,"audio":audio}),
                Err(error) => json!({"reply":"voice","ok":false,"error":error.to_string()}),
            };
            ctx.host
                .send_to_origin(origin, &owner, json_to_data(&reply));
        });
    }
}

impl Request {
    fn current(&self, state: &crate::provider::state::ProviderState) -> bool {
        state.is_connected()
            && state.generation == self.expected_generation
            && state.data_epoch == self.reply_epoch
            && state.sessions.selected().unwrap_or(MAIN_SESSION) == self.chat
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    async fn until_stale(&self, ctx: &RuntimeCtx) {
        while self.current(&ctx.state.lock().unwrap_or_else(|e| e.into_inner())) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    async fn play(&self, ctx: &RuntimeCtx) -> Result<()> {
        let (player, client, endpoint, key) = {
            let state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            ensure!(self.current(&state), "Chat has changed");
            (
                state
                    .voice_player
                    .as_ref()
                    .map_err(|help| anyhow::anyhow!("{help}"))?
                    .clone(),
                ctx.live_client().context("Not connected")?,
                state.endpoint.clone().context("Missing endpoint")?,
                state.api_key.clone(),
            )
        };
        ensure!(
            tokio::fs::metadata(&player)
                .await
                .is_ok_and(|m| crate::executable::executable_file(&m)),
            PLAYER_HELP
        );
        #[derive(Deserialize)]
        struct Generated {
            audio: String,
        }
        let audio = match &self.target.audio {
            Some(audio) => audio.clone(),
            None => {
                let params = json!({"key":self.chat, "runId":self.target.run_id, "messageIndex":self.target.index});
                client
                    .call_typed::<_, Generated>("sessions.voice.generate", &params)
                    .await?
                    .audio
            },
        };
        let clip = download(&endpoint, key.as_ref(), &self.chat, &audio).await?;
        ensure!(
            self.current(&ctx.state.lock().unwrap_or_else(|e| e.into_inner())),
            "Chat has changed"
        );
        play_clip(&player, clip).await
    }
}

fn media_url(endpoint: &Endpoint, session: &str, path: &str) -> Result<reqwest::Url> {
    let filename = path.rsplit('/').next().context("Missing audio filename")?;
    ensure!(!matches!(session, "" | "." | ".."), "Invalid session");
    ensure!(
        [".ogg", ".mp3", ".opus", ".wav"]
            .iter()
            .any(|ext| filename.ends_with(ext)),
        "Unsupported voice format"
    );
    let mut url = endpoint.http_url("/api/sessions");
    url.path_segments_mut()
        .map_err(|_| anyhow::anyhow!("Invalid endpoint"))?
        .extend([session, "media", filename]);
    Ok(url)
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
async fn download(
    endpoint: &Endpoint,
    key: Option<&SecretString>,
    session: &str,
    path: &str,
) -> Result<Vec<u8>> {
    let url = media_url(endpoint, session, path)?;
    let mut request = endpoint.http_client(Duration::from_secs(30))?.get(url);
    if let Some(key) = key
        && endpoint.protects_credentials()
    {
        request = request.bearer_auth(key.expose_secret());
    }
    let mut response = request
        .send()
        .await
        .context("Could not download voice audio")?;
    ensure!(
        response.status().is_success(),
        "Voice download failed ({})",
        response.status()
    );
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 32 * 1024 * 1024,
            "Voice audio is too large"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
async fn play_clip(program: &Path, bytes: Vec<u8>) -> Result<()> {
    let file = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut file = tempfile::NamedTempFile::new()?;
        file.write_all(&bytes)?;
        Ok(file.into_temp_path())
    })
    .await??;
    let mut player = Command::new(program);
    #[cfg(not(target_os = "macos"))]
    player.args([
        "-nodisp",
        "-autoexit",
        "-loglevel",
        "error",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "ogg,mp3,wav",
    ]);
    let status = player
        .arg(&file)
        .kill_on_drop(true)
        .status()
        .await
        .with_context(|| format!("Could not start the voice player. {PLAYER_HELP}"))?;
    ensure!(status.success(), "Could not play voice audio");
    Ok(())
}

#[cfg(test)]
mod tests {
    use {
        crate::provider::voice::{PLAYER_HELP, media_url, select_player},
        moltis_client::{Endpoint, TlsTrust},
    };

    #[test]
    fn reply_audio_is_bound_to_the_session_media_route() -> anyhow::Result<()> {
        let endpoint = Endpoint::parse("https://example.org", TlsTrust::System)?;
        let url = media_url(
            &endpoint,
            "key/a ?#",
            "https://other.invalid/media/clip.ogg",
        )?;
        assert_eq!(
            url.as_str(),
            "https://example.org/api/sessions/key%2Fa%20%3F%23/media/clip.ogg"
        );
        assert!(media_url(&endpoint, "..", "voice.mp3").is_err());
        assert!(media_url(&endpoint, "main", "playlist.m3u8").is_err());
        Ok(())
    }

    #[test]
    fn reply_player_requires_an_absolute_executable_file() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let missing = dir.path().join("missing");
        let invalid = [
            std::path::PathBuf::from("ffplay"),
            missing,
            dir.path().to_owned(),
        ];
        assert_eq!(select_player(invalid.into_iter()), Err(PLAYER_HELP));
        let player = std::env::current_exe()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let file = tempfile::NamedTempFile::new_in(dir.path())?;
            file.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o600))?;
            assert_eq!(
                select_player([file.path().to_owned(), player.clone()].into_iter()),
                Ok(player.clone())
            );
        }
        assert_eq!(select_player([player.clone()].into_iter()), Ok(player));
        Ok(())
    }
}
