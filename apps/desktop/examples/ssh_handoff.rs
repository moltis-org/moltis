//! Local integration probe run by scripts/check-ssh-handoff.sh. No OS keychain.
#[cfg(feature = "ssh")]
#[allow(unused_imports)]
#[path = "../src/logging.rs"]
mod logging;
#[cfg(feature = "ssh")]
#[allow(dead_code)]
#[path = "../src/servers.rs"]
mod servers;

#[cfg(not(feature = "ssh"))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("This probe requires the ssh feature")
}

#[cfg(feature = "ssh")]
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    use {
        anyhow::{Context, ensure},
        moltis_client::SecretString,
        secrecy::ExposeSecret,
        servers::{ServerStore, SshRequest},
        std::{env, fs, path::PathBuf},
    };

    let mut args = env::args().skip(1);
    let path = PathBuf::from(args.next().context("missing disposable store")?);
    let phase = args.next().context("missing phase")?;
    let mut value = String::new();
    std::io::stdin().read_line(&mut value)?;
    let key = SecretString::new(value);
    if matches!(phase.as_str(), "saved" | "changed-host" | "wrong-key") {
        // A cold reconnect has no bootstrap request, destination or port.
        let saved = fs::read(&path)?;
        let store = ServerStore::load(Some(path.clone()));
        let id = store.last_used().context("no active server")?;
        let profile = store.get(id).context("saved server missing")?;
        let expected = args.next().context("missing credential service")?;
        ensure!(profile.keychain_url() == expected && store.servers().len() == 1);
        let previous = args.next().context("missing previous connection ID")?;
        let result = check_session(profile, key, Some(&previous)).await;
        ensure!(fs::read(&path)? == saved, "reconnect rewrote the registry");
        if phase == "saved" {
            result?;
        } else {
            let error = result.err().context("unexpected saved-profile access")?;
            let client = error
                .downcast_ref::<moltis_client::Error>()
                .context("unexpected reconnect error")?;
            if phase == "changed-host" {
                ensure!(
                    matches!(client, moltis_client::Error::Connect(message)
                    if message.contains("Host key verification failed")),
                    "{client}"
                );
            } else {
                ensure!(client.is_auth(), "{client}");
            }
        }
        return Ok(());
    }
    ensure!(
        matches!(
            phase.as_str(),
            "interrupt" | "resume" | "untrusted" | "invalid" | "unconfigured"
        ),
        "unknown probe phase"
    );
    let port: u16 = args.next().context("missing gateway port")?.parse()?;
    let request: SshRequest = serde_json::from_value(serde_json::json!({
        "kind": "private_ssh", "name": "Disposable", "destination": "moltis-disposable",
        "remote_port": port, "api_key": key.expose_secret(),
    }))?;
    let before = fs::read(&path).ok();
    let interrupt = phase == "interrupt";
    // Exercise the credential handoff without touching the user's keychain.
    let (send, receive) = tokio::sync::oneshot::channel();
    let result = request
        .connect(path.clone(), move |profile, credential| {
            if interrupt {
                // Die after publishing the address, before writing any credential.
                println!("{}", profile.id);
                std::process::exit(42);
            }
            send.send((profile.keychain_url(), credential.clone()))
                .map_err(|_| anyhow::anyhow!("credential receiver closed"))
        })
        .await;
    if matches!(phase.as_str(), "untrusted" | "invalid" | "unconfigured") {
        let error = result
            .err()
            .context("rejected bootstrap unexpectedly succeeded")?;
        let client = error
            .downcast_ref::<moltis_client::Error>()
            .context("unexpected error")?;
        match phase.as_str() {
            "untrusted" => ensure!(
                matches!(client, moltis_client::Error::Connect(message) if message.contains("Host key verification failed")),
                "{client}"
            ),
            _ => ensure!(client.is_auth(), "{client}"),
        }
        ensure!(fs::read(&path).ok() == before);
        return Ok(());
    }
    let (_, profile) = result?;
    let (service, delivered) = receive.await?;
    ensure!(service == profile.keychain_url());
    ensure!(delivered.expose_secret() == key.expose_secret());
    let stored = ServerStore::load(Some(path.clone()));
    ensure!(stored.servers() == std::slice::from_ref(&profile));
    ensure!(stored.last_used() == Some(profile.id.as_str()));
    ensure!(!fs::read_to_string(path)?.contains(key.expose_secret()));
    let conn_id = check_session(&profile, delivered, None).await?;
    println!("{service} {conn_id}");
    Ok(())
}

#[cfg(feature = "ssh")]
async fn check_session(
    profile: &servers::ServerProfile,
    key: moltis_client::SecretString,
    previous: Option<&str>,
) -> anyhow::Result<String> {
    use {
        anyhow::ensure,
        moltis_client::{ClientIdentity, ConnectOptions, Connection, api::Rpc, ssh::SshTunnel},
        serde_json::json,
        servers::ServerKind,
    };
    let ServerKind::Ssh { target, tls } = &profile.kind else {
        anyhow::bail!("wrong transport");
    };
    let tunnel = SshTunnel::open(target).await?;
    let options = ConnectOptions::new(
        tunnel.endpoint(tls.clone())?,
        ClientIdentity::new("moltis-desktop", "test"),
    )
    .with_api_key(Some(key));
    let connection = Connection::connect(&options).await?;
    let conn_id = connection.hello().server.conn_id.clone();
    ensure!(!conn_id.is_empty());
    let session = format!("ssh-proof-{}", profile.id);
    let label = match previous {
        Some(old) => {
            ensure!(conn_id != old, "expected a fresh gateway connection");
            old
        },
        None => {
            connection
                .call("sessions.resolve", json!({"key":session}))
                .await?;
            connection
                .call("sessions.patch", json!({"key":session,"label":conn_id}))
                .await?;
            &conn_id
        },
    };
    let sessions = connection.sessions_list().await?;
    ensure!(
        sessions
            .iter()
            .any(|s| s.key == session && s.label.as_deref() == Some(label)),
        "the original labeled session was not found"
    );
    connection.close();
    tunnel.close().await;
    Ok(conn_id)
}
