//! The image renderer only accepts files under a Moonframe image root.
//! Own one private file for the lifetime of the displayed frame.
use std::path::{Path, PathBuf};

use {
    anyhow::{Result, ensure},
    serde_json::Value,
};

pub struct Frame(PathBuf);

impl Frame {
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub async fn frame(data: Value) -> Result<Frame> {
    #[derive(serde::Deserialize)]
    struct Capture {
        ok: bool,
        png: String,
    }
    let capture: Capture = serde_json::from_value(data)?;
    ensure!(
        capture.ok && capture.png.len() <= 12 * 1024 * 1024,
        "Invalid guest screenshot"
    );
    // Match Moonframe's per-app XDG image root. A remote profile has its own cache.
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .ok_or_else(|| anyhow::anyhow!("No image cache"))?;
    let root = cache
        .join(crate::mode::AppMode::detect().app_name())
        .join("images");
    tokio::task::spawn_blocking(move || decode(&root, &capture.png)).await?
}

#[cfg(unix)]
fn decode(root: &Path, png: &str) -> Result<Frame> {
    use {
        base64::{Engine, engine::general_purpose::STANDARD},
        std::{
            fs::{self, OpenOptions},
            io::Write,
            os::unix::fs::OpenOptionsExt,
        },
    };
    let bytes = STANDARD
        .decode(png)
        .map_err(|_| anyhow::anyhow!("Invalid screenshot encoding"))?;
    let header = bytes
        .get(..24)
        .ok_or_else(|| anyhow::anyhow!("Truncated PNG"))?;
    ensure!(
        &header[..16] == b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR",
        "Expected a PNG"
    );
    let width = u32::from_be_bytes(header[16..20].try_into()?);
    let height = u32::from_be_bytes(header[20..24].try_into()?);
    ensure!(
        width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 16_777_216,
        "Invalid guest dimensions"
    );
    fs::create_dir_all(root)?;
    let path = root.join(format!("guest-{}.png", uuid::Uuid::new_v4()));
    let mut output = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)?;
    let frame = Frame(path);
    output.write_all(&bytes)?;
    Ok(frame)
}

#[cfg(not(unix))]
fn decode(_: &Path, _: &str) -> Result<Frame> {
    anyhow::bail!("Guest display unavailable on this platform")
}

#[cfg(all(target_os = "macos", feature = "local-daemon"))]
fn session_dir(data: &Path, session: &str) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};

    // The helper changes its working directory before opening the session socket.
    Ok(std::path::absolute(data)?
        .join("virtual-mac")
        .join(format!("{:x}", Sha256::digest(session.as_bytes()))))
}

#[cfg(all(target_os = "macos", feature = "local-daemon"))]
pub async fn setup(
    session: &str,
    generation: &str,
    current: impl FnOnce() -> bool + Send + 'static,
) -> Result<()> {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let helper = std::env::current_exe()?.with_file_name("moltis-virtual-mac");
    let dir = session_dir(&moltis_config::data_dir(), session)?;
    let request = serde_json::to_vec(
        &serde_json::json!({"session":session,"action":"setup","generation":generation}),
    )?;
    tokio::task::spawn_blocking(move || {
        let verified = Command::new("/usr/bin/codesign")
            .args([
                "--verify",
                "--strict",
                r#"-R=entitlement["com.apple.security.virtualization"] exists"#,
            ])
            .arg(&helper)
            .output()?;
        ensure!(verified.status.success(), "Guest helper signature rejected");
        ensure!(current(), "Guest selection changed during verification");
        let mut child = Command::new(helper)
            .arg("rpc")
            .arg(dir)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let sent = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("No setup pipe"))?
            .write_all(&request);
        let exit = child.wait()?;
        sent?;
        ensure!(exit.success(), "Guest setup refused");
        Ok(())
    })
    .await?
}

#[cfg(not(all(target_os = "macos", feature = "local-daemon")))]
pub async fn setup(_: &str, _: &str, _: impl FnOnce() -> bool + Send + 'static) -> Result<()> {
    anyhow::bail!("Setup requires the local Mac")
}

#[cfg(all(test, unix))]
mod tests {
    use {crate::provider::guest_media::decode, std::os::unix::fs::PermissionsExt};
    #[cfg(all(target_os = "macos", feature = "local-daemon"))]
    #[test]
    fn setup_matches_gateway_for_relative_and_absolute_data() -> anyhow::Result<()> {
        use {crate::provider::guest_media::session_dir, std::path::Path};
        let root = Path::new("relative");
        let absolute = std::path::absolute(root)?;
        let path = session_dir(root, "abc")?;
        assert_eq!(path, session_dir(&absolute, "abc")?);
        assert_eq!(
            path,
            absolute.join(
                "virtual-mac/ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            )
        );
        Ok(())
    }

    #[test]
    fn only_private_png_frames_survive_until_drop() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let frame = decode(
            dir.path(),
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
        )?;
        assert_eq!(frame.path().metadata()?.permissions().mode() & 0o777, 0o600);
        let bytes = std::fs::read(frame.path())?;
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        drop(frame);
        assert!(decode(dir.path(), "aGVsbG8=").is_err());
        assert!(decode(dir.path(), "not a frame").is_err());
        assert!(dir.path().read_dir()?.next().is_none());
        Ok(())
    }

    #[test]
    fn malformed_capture_never_leaves_a_frame() -> anyhow::Result<()> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let root = tempfile::tempdir()?;
        let mut header = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        assert!(decode(root.path(), &STANDARD.encode(&header)).is_err());
        for (width, height) in [(0_u32, 1_u32), (1, 0), (4097, 4096), (u32::MAX, u32::MAX)] {
            header.truncate(16);
            header.extend(width.to_be_bytes());
            header.extend(height.to_be_bytes());
            assert!(decode(root.path(), &STANDARD.encode(&header)).is_err());
        }
        assert!(root.path().read_dir()?.next().is_none());
        Ok(())
    }
}
