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
        moltis_client::{
            ClientIdentity, ConnectOptions, Connection, SecretString, api::Rpc, ssh::SshTunnel,
        },
        secrecy::ExposeSecret,
        servers::{ServerKind, ServerStore, SshRequest},
        std::{env, fs, path::PathBuf},
    };

    let mut args = env::args().skip(1);
    let path = PathBuf::from(args.next().context("missing disposable store")?);
    let port: u16 = args.next().context("missing gateway port")?.parse()?;
    let phase = args.next().context("missing phase")?;
    let mut value = String::new();
    std::io::stdin().read_line(&mut value)?;
    let key = SecretString::new(value);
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
    let ServerKind::Ssh { target, tls } = &stored.servers()[0].kind else {
        anyhow::bail!("wrong transport");
    };
    let tunnel = SshTunnel::open(target).await?;
    let options = ConnectOptions::new(
        tunnel.endpoint(tls.clone())?,
        ClientIdentity::new("moltis-desktop", "test"),
    )
    .with_api_key(Some(delivered));
    let connection = Connection::connect(&options).await?;
    connection.sessions_list().await?;
    connection.close();
    tunnel.close().await;
    println!("{}", profile.id);
    Ok(())
}
