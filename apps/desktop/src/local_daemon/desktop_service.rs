//! Use a distinct launchd job so classic Moltis can keep running.
use {
    anyhow::{Context, Result, ensure},
    sha2::{Digest, Sha256},
    std::{fs, os::unix::fs::DirBuilderExt, path::Path, process::Command},
};

use crate::{
    local_daemon::{bundled_daemon, run_checked},
    provider::action_target::Service,
    servers::{desktop_dir, write_private},
};

fn label(dir: &Path) -> String {
    let suffix = format!("{:x}", Sha256::digest(dir.as_os_str().as_encoded_bytes()));
    format!("org.moltis.desktop.gateway.{suffix:.16}")
}

fn plist(dir: &Path, binary: &Path) -> Result<String> {
    let xml_path = |path: &Path| -> Result<String> {
        Ok(path
            .to_str()
            .context("Invalid desktop path")?
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;"))
    };
    let label = label(dir);
    let root = xml_path(dir)?;
    let executable = xml_path(binary)?;
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{label}</string>
<key>ProgramArguments</key><array>
<string>{executable}</string>
<string>--bind</string><string>127.0.0.1</string>
<string>--no-open-browser</string>
</array>
<key>EnvironmentVariables</key><dict>
<key>HOME</key><string>{root}</string>
<key>MOLTIS_CONFIG_DIR</key><string>{root}</string>
<key>MOLTIS_DATA_DIR</key><string>{root}</string>
</dict>
<key>WorkingDirectory</key><string>{root}</string>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
<key>StandardOutPath</key><string>{root}/moltis.log</string>
<key>StandardErrorPath</key><string>{root}/moltis.log</string>
</dict></plist>"#
    ))
}

pub(super) fn manage(action: Service) -> Result<()> {
    let dir = desktop_dir();
    let binary = bundled_daemon().context("Moltis Desktop is missing its bundled gateway")?;
    manage_in(action, &dir, &binary)
}

fn manage_in(action: Service, dir: &Path, binary: &Path) -> Result<()> {
    let uid = Command::new("/usr/bin/id").arg("-u").output()?;
    ensure!(uid.status.success(), "Could not identify the current user");
    let domain = format!(
        "gui/{}",
        String::from_utf8(uid.stdout)?.trim().parse::<u32>()?
    );
    let target = format!("{domain}/{}", label(dir));
    let launchctl = || Command::new("/bin/launchctl");
    let loaded = launchctl()
        .args(["print", &target])
        .output()?
        .status
        .success();
    if action == Service::Stop {
        if loaded {
            run_checked(
                launchctl().args(["bootout", &target]),
                "Stop Moltis Desktop",
            )?;
        }
        return Ok(());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let path = dir.join("gateway.plist");
    let contents = plist(dir, binary)?;
    if loaded && fs::read_to_string(&path).ok().as_ref() == Some(&contents) {
        let mut start = launchctl();
        start.arg("kickstart");
        if action == Service::Restart {
            start.arg("-k");
        }
        return run_checked(start.arg(target), "Start Moltis Desktop");
    }
    if loaded {
        run_checked(
            launchctl().args(["bootout", &target]),
            "Unload Moltis Desktop",
        )?;
    }
    write_private(&path, contents.as_bytes())?;
    run_checked(
        launchctl().args(["bootstrap", &domain]).arg(path),
        "Load Moltis Desktop",
    )
}

#[cfg(test)]
mod tests {
    use {
        crate::local_daemon::{
            desktop_service::{label, plist},
            program_from_plist,
        },
        std::path::Path,
    };

    #[test]
    fn native_onboarding_launch_agent_is_distinct_and_loopback_only() -> anyhow::Result<()> {
        let dir = Path::new("/Users/test/a&b");
        let binary =
            Path::new("/Applications/Some & Other/Moltis Desktop.app/Contents/MacOS/moltis");
        let job = plist(dir, binary)?;
        assert_ne!(label(dir), label(Path::new("/Users/test/other")));
        assert!(!job.contains("org.moltis.gateway"));
        assert_eq!(program_from_plist(&job).as_deref(), Some(binary));
        assert!(job.contains("127.0.0.1"));
        for key in ["HOME", "MOLTIS_CONFIG_DIR", "MOLTIS_DATA_DIR"] {
            assert!(job.contains(&format!(
                "<key>{key}</key><string>/Users/test/a&amp;b</string>"
            )));
        }
        Ok(())
    }
}
