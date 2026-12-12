mod pairing;

use {
    anyhow::{Context, Result, ensure},
    futures_util::{SinkExt, StreamExt},
    p256::ecdsa::SigningKey,
    secrecy::{ExposeSecret, Secret},
    serde_json::{Value, json},
    sheprd_relay::{
        Endpoint, Limits,
        client_ws::{self, Applied, Listener, ListenerConfig, ListenerStatus},
        testing::{Config, TestRelay},
        wire::Status,
    },
    sheprd_tunnel::{Initiator, Keys, Responder, stream},
    std::{env, net::Ipv4Addr, sync::Arc, time::Duration},
    tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        task::JoinSet,
    },
    tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest},
};

fn key() -> Result<SigningKey> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    Ok(SigningKey::from_slice(&bytes)?)
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(240), run()).await?
}

async fn sessions(
    mut io: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    api_key: Option<&str>,
    expected_session: Option<&str>,
) -> Result<()> {
    let query = json!({"query":"{ sessions { list { key } } }"}).to_string();
    let auth = if let Some(api_key) = api_key {
        format!("Authorization: Bearer {api_key}\r\n")
    } else {
        String::new()
    };
    let request = format!(
        "POST /graphql HTTP/1.0\r\nHost: localhost\r\n{auth}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{query}",
        query.len()
    );
    io.write_all(request.as_bytes()).await?;
    let mut response = String::new();
    io.take(1024 * 1024).read_to_string(&mut response).await?;
    let (headers, body) = response
        .split_once("\r\n\r\n")
        .context("bad HTTP response")?;
    let Some(session_key) = expected_session else {
        let status = headers.lines().next().unwrap_or_default();
        let login = status.contains(" 303 ")
            && headers
                .lines()
                .any(|h| h.eq_ignore_ascii_case("location: /login"));
        ensure!(
            status.contains(" 401 ") || login,
            "unauthorized query must be refused: {status}"
        );
        return Ok(());
    };
    ensure!(
        headers
            .lines()
            .next()
            .is_some_and(|line| line.contains(" 200 ")),
        "authenticated query failed"
    );
    let value: Value = serde_json::from_str(body)?;
    ensure!(value.get("errors").is_none(), "GraphQL reported an error");
    ensure!(
        value["data"]["sessions"]["list"]
            .as_array()
            .context("session list")?
            .iter()
            .any(|s| s["key"] == session_key),
        "missing test session"
    );
    Ok(())
}

async fn open_chat<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    io: S,
    api_key: &str,
) -> Result<tokio_tungstenite::WebSocketStream<S>> {
    let mut request = "ws://localhost/ws/chat".into_client_request()?;
    request
        .headers_mut()
        .insert("Authorization", format!("Bearer {api_key}").parse()?);
    let (mut ws, _) = tokio_tungstenite::client_async(request, io).await?;
    let hello = json!({
        "type": "req", "id": "connect", "method": "connect",
        "params": {
            "minProtocol": 4, "maxProtocol": 4, "role": "operator",
            "client": {"id": "relay-proof", "version": "1", "platform": "cli", "mode": "operator"},
            "auth": {"api_key": api_key}
        }
    });
    ws.send(Message::text(hello.to_string())).await?;
    Ok(ws)
}

fn relay_config() -> Config {
    // The test server normally grants four times as many sessions per key.
    let mut config = Config::default();
    config.limits.max_sessions_per_key = Limits::default().max_sessions_per_key;
    config
}

async fn run() -> Result<()> {
    let port: u16 = env::var("PROOF_GATEWAY_PORT")?.parse()?;
    let relay = if env::var_os("PROOF_HOSTED").is_none() {
        Some(TestRelay::start_with(relay_config())?)
    } else {
        None
    };
    let endpoint = match relay.as_ref() {
        Some(local) => local.endpoint().clone(),
        None => Endpoint::parse("https://sfo3.relay.sheprd.org")?,
    };
    if env::var_os("PROOF_PAIRING").is_some() {
        return pairing::run(port, endpoint, relay).await;
    }
    let api_key = Secret::new(env::var("PROOF_API_KEY")?);
    let session_key = env::var("PROOF_SESSION")?;
    let host = Arc::new(Keys::generate()?);
    let phone = Arc::new(Keys::generate()?);
    let dial = Arc::new(key()?);
    let mut listener = Listener::spawn(ListenerConfig::new(endpoint.clone(), key()?));
    listener
        .status()
        .wait_for(|s| *s == ListenerStatus::Listening)
        .await?;
    ensure!(
        listener
            .set_dial_keys(vec![client_ws::public(&dial)])
            .await?
            == Applied::Answered(Status::Ok)
    );
    let route = listener.route();
    let peer = phone.identity().x25519();
    let server = host.clone();
    tokio::spawn(async move {
        while let Some(Ok(incoming)) = listener.accept().await {
            let server = server.clone();
            tokio::spawn(async move {
                let handshake = Responder::session(&server, route.as_bytes())?;
                let mut tunnel =
                    stream::accept(incoming.session, &server, handshake, |key| key == &peer)
                        .await?;
                let mut gateway = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
                tokio::io::copy_bidirectional(&mut tunnel.io, &mut gateway).await?;
                Ok::<_, anyhow::Error>(())
            });
        }
    });
    let proxy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let address = proxy.local_addr()?;
    let identity = host.identity();
    tokio::spawn(async move {
        let mut sessions = JoinSet::new();
        loop {
            tokio::select! {
                Some(_) = sessions.join_next(), if !sessions.is_empty() => {}
                accepted = proxy.accept(), if sessions.len() < 4 => {
                    let Ok((mut local, _)) = accepted else { break };
                    let dial = Arc::clone(&dial);
                    let phone = Arc::clone(&phone);
                    let endpoint = endpoint.clone();
                    let identity = identity.clone();
                    sessions.spawn(async move {
                        let session = client_ws::dial(&endpoint, &route, &dial).await?;
                        let (init, first) = Initiator::session(&phone, &identity, route.as_bytes())?;
                        let mut tunnel = stream::connect(session, init, &first, identity.x25519()).await?;
                        tokio::io::copy_bidirectional(&mut local, &mut tunnel.io).await?;
                        Ok::<_, anyhow::Error>(())
                    });
                }
            }
        }
    });
    let open = || TcpStream::connect(address);
    sessions(open().await?, None, None).await?;
    sessions(
        open().await?,
        Some(api_key.expose_secret()),
        Some(&session_key),
    )
    .await?;
    println!("Authenticated session query passed");
    let mut ws = open_chat(open().await?, api_key.expose_secret()).await?;
    let mut delta = false;
    let mut sent = false;
    let mut accepted_run = None;
    let mut observed_run = None;
    let mut final_received = false;
    while let Some(msg) = ws.next().await {
        let msg = msg?;
        if !msg.is_text() {
            continue;
        }
        let frame: Value = serde_json::from_str(msg.to_text()?)?;
        if frame["type"] == "res" {
            ensure!(frame["ok"] == true, "RPC rejected");
            if frame["id"] == "connect" && !sent {
                let turn = json!({
                    "type": "req", "id": "turn", "method": "chat.send",
                    "params": {"sessionKey": session_key, "message": "Reply with one short greeting. Use no tools."}
                });
                ws.send(Message::text(turn.to_string())).await?;
                sent = true;
            }
            if frame["id"] == "turn" {
                accepted_run = Some(
                    frame["payload"]["runId"]
                        .as_str()
                        .context("chat.send runId")?
                        .to_owned(),
                );
            }
        } else if frame["event"] == "chat" && frame["payload"]["sessionKey"] == session_key {
            let p = &frame["payload"];
            if matches!(p["state"].as_str(), Some("delta" | "final")) {
                let id = p["runId"].as_str().context("event runId")?;
                ensure!(
                    observed_run.get_or_insert_with(|| id.to_owned()) == id,
                    "mixed chat runs"
                );
            }
            match p["state"].as_str() {
                Some("delta") => delta |= p["text"].as_str().is_some_and(|t| !t.is_empty()),
                Some("final") => final_received = true,
                Some("error" | "aborted") => anyhow::bail!("chat turn failed"),
                _ => {},
            }
        }
        if sent && accepted_run.is_some() && delta && final_received {
            ensure!(
                accepted_run == observed_run,
                "stream belongs to another turn"
            );
            println!("Received streamed reply and final event for the queried session");
            if env::var_os("PROOF_EXTERNAL_CLIENT").is_some() {
                println!("{}", json!({"port": address.port()}));
                // The launcher owns stdin. Closing it releases the relay listener and sockets.
                let _ = tokio::io::stdin().read_u8().await;
            }
            return Ok(());
        }
    }
    anyhow::bail!("socket closed before chat completion")
}
