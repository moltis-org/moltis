//! Moltis Desktop: native desktop app built on Moonframe + Luau.
//!
//! Supports two modes from the same codebase:
//! - **All-in-One** (default, `local-daemon` feature): bundles/manages a local
//!   Moltis daemon and local agents, while also connecting to remote servers.
//! - **Remote Assistant** (`--no-default-features --features remote` or
//!   `MOLTIS_DESKTOP_MODE=remote`): lightweight native remote control for a
//!   remote Moltis server over HTTPS, LAN mDNS, or SSH tunnel.

mod chat_view;
mod executable;
mod history;
mod keychain;
mod knowledge;
#[cfg(feature = "local-daemon")]
mod local_daemon;
mod logging;
mod mode;
mod models;
mod provider;
mod servers;
mod sessions;
mod setup_window;
mod transcript;

use {
    moltis_desktop_chat::{data_conv, rich_reply},
    moonframe::Moonframe,
    std::{path::Path, process::ExitCode},
};

use crate::{mode::AppMode, provider::MoltisProvider};

/// `app/`, compiled into the binary for standalone installed bundles.
#[derive(moonframe::rust_embed::RustEmbed)]
#[crate_path = "moonframe::rust_embed"]
#[folder = "app"]
#[exclude = ".DS_Store"]
#[exclude = "*/.DS_Store"]
struct AppFiles;

/// `app/` in this checkout (live-reloaded while developing).
const SOURCE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/app");

/// Whether this executable runs from the checkout's `target/` directory.
fn from_checkout() -> bool {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
    match (
        std::env::current_exe().and_then(|exe| exe.canonicalize()),
        target.canonicalize(),
    ) {
        (Ok(exe), Ok(target)) => exe.starts_with(target) && Path::new(SOURCE).is_dir(),
        _ => false,
    }
}

fn main() -> ExitCode {
    // Honour MOLTIS_CONFIG_DIR the same way the daemon CLI does.
    if let Some(dir) = std::env::var_os("MOLTIS_CONFIG_DIR").filter(|d| !d.is_empty()) {
        moltis_config::set_config_dir(dir.into());
    }

    let mode = AppMode::detect();
    let version = moltis_config::VERSION;
    let app = Moonframe::new(mode.app_name())
        .title(mode.title())
        .app_id(mode.app_id())
        .version(version)
        .icon(include_bytes!("../app/icon.png"));

    // Development bundles have no release to compare against.
    let app = if version == "0.1.0" {
        app
    } else {
        app.updates("moltis-org/moltis")
    };

    let app = if from_checkout() {
        app.app_dir(SOURCE)
    } else {
        app.embedded_app::<AppFiles>()
            .project_dir(env!("CARGO_MANIFEST_DIR"))
    };

    let app = if cfg!(feature = "local-daemon") && mode.allows_local_daemon() {
        app.keep(["feedback"])
    } else {
        app
    };

    knowledge::install(app)
        .view("setup-window", setup_window::SetupWindow::new)
        .native("reply-cards", rich_reply::Cards::default)
        .native_async("moltis", move || MoltisProvider::new(mode))
        .run()
}
