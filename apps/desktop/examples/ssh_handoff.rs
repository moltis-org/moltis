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
    if matches!(
        phase.as_str(),
        "suspend" | "recover" | "changed-host" | "wrong-key"
    ) {
        // A cold reconnect has no bootstrap request, destination or port.
        let saved = fs::read(&path)?;
        let store = ServerStore::load(Some(path.clone()));
        let id = store.last_used().context("no active server")?;
        let profile = store.get(id).context("saved server missing")?;
        let expected = args.next().context("missing credential service")?;
        ensure!(profile.keychain_url() == expected && store.servers().len() == 1);
        let previous = args.next().context("missing previous connection ID")?;
        let result = open_session(profile, key, Some(&previous)).await;
        ensure!(fs::read(&path)? == saved, "reconnect rewrote the registry");
        if matches!(phase.as_str(), "changed-host" | "wrong-key") {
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
            return Ok(());
        }
        let (connection, tunnel, session) = result?;
        if phase == "suspend" {
            suspend(
                connection,
                tunnel,
                &session,
                path.parent().context("missing fixture")?,
            )
            .await?;
        } else {
            use serde_json::json;
            let job = args.next().context("missing scheduled job")?;
            let (history, scheduled, jobs, runs) = tokio::try_join!(
                completed_history(&connection, &session),
                completed_history(&connection, "main"),
                async { Ok(connection.call("cron.list", json!({})).await?) },
                async { Ok(connection.call("cron.runs", json!({"id":job})).await?) },
            )?;
            let report = json!({
                "connection": connection.hello().server.conn_id,
                "history": history, "scheduled": scheduled, "jobs": jobs, "runs": runs,
            });
            println!("{report}");
            connection.close();
            tunnel.close().await;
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
    let mut store = ServerStore::load(None);
    let profile = result?.apply(&mut store)?;
    ensure!(store.last_used() == Some(profile.id.as_str()));
    let (service, delivered) = receive.await?;
    ensure!(service == profile.keychain_url());
    ensure!(delivered.expose_secret() == key.expose_secret());
    let stored = ServerStore::load(Some(path.clone()));
    ensure!(stored.servers() == std::slice::from_ref(&profile));
    ensure!(stored.last_used() == Some(profile.id.as_str()));
    ensure!(!fs::read_to_string(path)?.contains(key.expose_secret()));
    let (connection, tunnel, _) = open_session(&profile, delivered, None).await?;
    println!("{service} {}", connection.hello().server.conn_id);
    connection.close();
    tunnel.close().await;
    Ok(())
}

// The shell's marker precedes the gateway's asynchronous history write.
#[cfg(feature = "ssh")]
async fn completed_history(
    connection: &moltis_client::Connection,
    session: &str,
) -> anyhow::Result<Vec<moltis_client::protocol::message::PersistedMessage>> {
    use {
        moltis_client::{api::Rpc, protocol::message::PersistedMessage},
        std::time::Duration,
        tokio::time::{sleep, timeout},
    };
    timeout(Duration::from_secs(5), async {
        loop {
            let history = connection.chat_history(session).await?;
            if history
                .iter()
                .any(|entry| matches!(entry, PersistedMessage::ToolResult { .. }))
            {
                return Ok(history);
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await?
}

#[cfg(feature = "ssh")]
async fn open_session(
    profile: &servers::ServerProfile,
    key: moltis_client::SecretString,
    previous: Option<&str>,
) -> anyhow::Result<(
    moltis_client::Connection,
    moltis_client::ssh::SshTunnel,
    String,
)> {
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
    let mut matching = sessions.iter().filter(|s| s.key == session);
    ensure!(
        matching.next().and_then(|s| s.label.as_deref()) == Some(label)
            && matching.next().is_none(),
        "expected one original labeled session"
    );
    Ok((connection, tunnel, session))
}

#[cfg(feature = "ssh")]
async fn suspend(
    connection: moltis_client::Connection,
    tunnel: moltis_client::ssh::SshTunnel,
    session: &str,
    dir: &std::path::Path,
) -> anyhow::Result<()> {
    use {
        anyhow::{Context, ensure},
        moltis_client::{api::Rpc, protocol::client_api::ChatSendParams},
        serde_json::json,
        std::time::Duration,
        time::OffsetDateTime,
        tokio::time::{sleep, timeout},
    };
    let root = dir.to_str().context("invalid fixture directory")?;
    ensure!(root.strip_prefix("/tmp/moltis-ssh.").is_some_and(
        |suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
    ));
    let turn = connection
        .chat_send(&ChatSendParams {
            rich_replies: false,
            text: format!("/sh {root}/inflight"),
            session_key: Some(session.to_owned()),
            model: None,
            seq: None,
        })
        .await?;
    let run = turn["runId"]
        .as_str()
        .context("chat task was not started")?;
    timeout(Duration::from_secs(10), async {
        while !dir.join("started").is_file() {
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .context("gateway task did not reach the disconnect barrier")?;
    let due = OffsetDateTime::now_utc() + time::Duration::seconds(3);
    let job = connection
        .call(
            "cron.add",
            json!({
                "name":session, "sessionTarget":"main",
                "schedule":{"kind":"at","at_ms":due.unix_timestamp_nanos() / 1_000_000},
                "payload":{"kind":"systemEvent","text":format!("/sh {root}/scheduled")},
            }),
        )
        .await?;
    let id = job["id"].as_str().context("missing cron ID")?;
    // Kill OpenSSH while the WebSocket and the chat turn are both active.
    ensure!(!connection.is_closed());
    tunnel.close().await;
    timeout(Duration::from_secs(5), connection.closed()).await?;
    ensure!(OffsetDateTime::now_utc() < due, "SSH closed too late");
    println!("{} {run} {id}", connection.hello().server.conn_id);
    Ok(())
}
