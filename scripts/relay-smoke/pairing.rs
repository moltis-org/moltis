//! Local end-to-end pairing proof. The launcher owns the gateway's admin credential.
use {
    crate::{key, open_chat, relay_config, sessions},
    anyhow::{Context, Result, ensure},
    futures_util::{SinkExt, StreamExt},
    p256::ecdsa::SigningKey,
    secrecy::{ExposeSecret, Secret},
    serde_json::{Value, json},
    sheprd_relay::{
        Endpoint, Limits, RouteId,
        client_ws::{self, Applied, Listener, ListenerConfig, ListenerStatus},
        route::pairing_dial_key,
        testing::{Config, TestRelay},
        wire::{KEY_LEN, Key, Status},
    },
    sheprd_tunnel::{
        Identity, Initiator, Keys, Responder,
        handshake::pairing_code,
        keys::IDENTITY_LEN,
        stream::{self, Tunnel},
    },
    std::{net::Ipv4Addr, time::Duration},
    tokio::{
        io::{
            AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader,
            DuplexStream,
        },
        net::{TcpListener, TcpStream},
        task::JoinSet,
        time::{sleep, timeout},
    },
    tokio_tungstenite::{
        WebSocketStream,
        tungstenite::{Error, Message, error::ProtocolError},
    },
};

async fn control(request: Value) -> Result<Value> {
    let mut output = tokio::io::stdout();
    output.write_all(format!("{request}\n").as_bytes()).await?;
    output.flush().await?;
    let mut response = String::new();
    BufReader::new(tokio::io::stdin())
        .read_line(&mut response)
        .await?;
    Ok(serde_json::from_str(&response)?)
}

struct Host {
    listener: Listener,
    endpoint: Endpoint,
    keys: Keys,
    port: u16,
    approved: Option<Peer>,
    authority: bool,
}

struct Peer {
    dial: Key,
    x25519: [u8; 32],
}

enum Access<'a> {
    Pairing(&'a [u8; 32]),
    Session,
}

struct Device {
    keys: Keys,
    dial: SigningKey,
    host: Identity,
    route: RouteId,
    id: String,
    token: Secret<String>,
    bearer: Secret<String>,
    session: String,
    grant_id: Option<String>,
}

fn take_secret(value: &mut Value, field: &str) -> Result<Secret<String>> {
    match value.get_mut(field).map(Value::take) {
        Some(Value::String(secret)) if !secret.is_empty() => Ok(Secret::new(secret)),
        _ => anyhow::bail!("missing grant credential"),
    }
}

impl Host {
    async fn invite(&self, operation: &str, seconds: u16) -> Result<([u8; 32], Value)> {
        let mut secret = [0; 32];
        getrandom::fill(&mut secret)?;
        let host = self.keys.identity();
        let scan = control(json!({
            "op": operation, "relay": self.endpoint.to_string(), "route": self.listener.route().to_string(),
            "x": host.x25519(), "fingerprint": host.fingerprint(), "secret": secret, "seconds": seconds
        })).await?;
        let public = client_ws::public(&pairing_dial_key(&secret));
        ensure!(
            self.listener.add_pairing_key(public, seconds).await? == Applied::Answered(Status::Ok)
        );
        Ok((secret, scan))
    }

    async fn offline(&self, dial: &SigningKey) -> Result<()> {
        let result = client_ws::dial(&self.endpoint, &self.listener.route(), dial).await;
        ensure!(
            matches!(result, Err(client_ws::Error::Refused(Status::Offline))),
            "expected an offline refusal"
        );
        Ok(())
    }

    async fn tunnels(
        &mut self,
        route: RouteId,
        key: &SigningKey,
        start: (Initiator, Vec<u8>),
        host: [u8; 32],
        access: Access<'_>,
    ) -> Result<(Tunnel, Tunnel)> {
        let (client, incoming) = tokio::try_join!(
            async { Ok::<_, anyhow::Error>(client_ws::dial(&self.endpoint, &route, key).await?) },
            async { Ok(self.listener.accept().await.context("listener stopped")??) }
        )?;
        let host_route = self.listener.route();
        let (responder, allowed) = match access {
            Access::Pairing(secret) => {
                ensure!(incoming.key == client_ws::public(&pairing_dial_key(secret)));
                (
                    Responder::pairing(&self.keys, host_route.as_bytes(), secret)?,
                    None,
                )
            },
            Access::Session => {
                let peer = self.approved.as_ref().context("no approved device")?;
                ensure!(incoming.key == peer.dial);
                (
                    Responder::session(&self.keys, host_route.as_bytes())?,
                    Some(peer.x25519),
                )
            },
        };
        Ok(tokio::try_join!(
            stream::connect(client, start.0, &start.1, host),
            stream::accept(incoming.session, &self.keys, responder, |peer| allowed
                .is_none_or(|id| id == *peer))
        )?)
    }

    async fn check_expiry(&self) -> Result<()> {
        let (_, stale) = self.invite("short", 1).await?;
        sleep(Duration::from_millis(1100)).await;
        let stale_secret = serde_json::from_value(stale["secret"].clone())?;
        self.offline(&pairing_dial_key(&stale_secret)).await?;
        Ok(())
    }

    async fn enroll(&mut self, local: bool, keys: Keys) -> Result<Device> {
        let (secret, scan) = self.invite("fresh", 120).await?;
        let route = RouteId::from_bytes(serde_json::from_value(scan["route"].clone())?);
        let x = serde_json::from_value(scan["hostX25519"].clone())?;
        let fingerprint = serde_json::from_value(scan["hostFingerprint"].clone())?;
        let scanned = serde_json::from_value(scan["secret"].clone())?;
        let pairing = pairing_dial_key(&scanned);
        let dial = key()?;
        let (mut client, mut server) = self
            .tunnels(
                route,
                &pairing,
                Initiator::pairing(&keys, &x, &fingerprint, route.as_bytes(), &scanned)?,
                x,
                Access::Pairing(&secret),
            )
            .await?;
        self.offline(&pairing).await.context("invitation replay")?;
        let peer = server.remote;
        control(json!({
            "op": "request", "peer": peer,
            "clientCode": format!("{:06}", pairing_code(&client.hash)),
            "hostCode": format!("{:06}", pairing_code(&server.hash)),
        }))
        .await?;
        if local {
            self.offline(&dial).await.context("before approval")?;
        }
        ensure!(
            pairing_code(&client.hash) == pairing_code(&server.hash),
            "confirmation mismatch"
        );

        // Exchange durable public keys only on the confirmed pairing stream.
        client.io.write_all(&client_ws::public(&dial)).await?;
        let mut public = [0; KEY_LEN];
        server.io.read_exact(&mut public).await?;
        server
            .io
            .write_all(&self.keys.identity().to_bytes())
            .await?;
        let mut bytes = [0; IDENTITY_LEN];
        client.io.read_exact(&mut bytes).await?;
        let host = Identity::from_bytes(&bytes)?;
        ensure!(host.fingerprint() == fingerprint && host.x25519() == x);
        let confirmed = if self.authority {
            json!({
                "op": "confirmed", "dial": public.as_slice(),
                "otherHost": Keys::generate()?.identity().fingerprint(),
            })
        } else {
            json!({"op":"confirmed"})
        };
        let grant = Secret::new(serde_json::to_vec(&control(confirmed).await?)?);
        server
            .io
            .write_u16(u16::try_from(grant.expose_secret().len())?)
            .await?;
        server.io.write_all(grant.expose_secret()).await?;
        let mut bytes = vec![0; usize::from(client.io.read_u16().await?)];
        client.io.read_exact(&mut bytes).await?;
        let mut received: Value = serde_json::from_slice(Secret::new(bytes).expose_secret())?;
        if self.authority {
            // The receipt must come back through this exact pairing stream.
            ensure!(
                received["token"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("mdt_"))
            );
            ensure!(
                received["bearer"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("mk_"))
            );
            let scopes = &received["scopes"];
            ensure!(
                scopes == &json!(["operator.read", "operator.write"])
                    || scopes == &json!(["operator.read", "operator.write", "operator.approvals"])
            );
            let id = received["grantId"].as_str().context("missing grant ID")?;
            ensure!(id.len() == 43);
            client.io.write_all(id.as_bytes()).await?;
            let mut receipt = [0; 43];
            server.io.read_exact(&mut receipt).await?;
            self.offline(&dial).await.context("before commit")?;
            let committed = control(json!({"op":"ack", "peer":server.remote,
                "grantId":std::str::from_utf8(&receipt)?}))
            .await?;
            let confirmed_id = committed["grantId"].as_str().context("uncommitted grant")?;
            ensure!(confirmed_id.len() == receipt.len());
            server.io.write_all(confirmed_id.as_bytes()).await?;
            client.io.read_exact(&mut receipt).await?;
            ensure!(id.as_bytes() == receipt, "wrong commit receipt");
        }
        self.approved = Some(Peer {
            dial: public,
            x25519: peer,
        });
        ensure!(self.listener.set_dial_keys(vec![public]).await? == Applied::Answered(Status::Ok));
        eprintln!("Single-use pairing, pending request, matched codes and Moltis approval passed");
        Ok(Device {
            keys,
            dial,
            host,
            route,
            id: received["device"].as_str().context("device id")?.into(),
            token: take_secret(&mut received, "token")?,
            bearer: take_secret(&mut received, "bearer")?,
            grant_id: received["grantId"].as_str().map(str::to_owned),
            session: received["session"].as_str().context("session")?.into(),
        })
    }

    async fn open(&mut self, device: &Device) -> Result<DuplexStream> {
        let (client, mut server) = self
            .tunnels(
                device.route,
                &device.dial,
                Initiator::session(&device.keys, &device.host, device.route.as_bytes())?,
                device.host.x25519(),
                Access::Session,
            )
            .await?;
        let mut gateway = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).await?;
        tokio::spawn(
            async move { tokio::io::copy_bidirectional(&mut server.io, &mut gateway).await },
        );
        Ok(client.io)
    }

    async fn reconnect(
        &mut self,
        device: &Device,
    ) -> Result<(WebSocketStream<DuplexStream>, String)> {
        sessions(
            self.open(device).await?,
            Some(device.bearer.expose_secret()),
            Some(&device.session),
        )
        .await?;
        let (socket, response) = node(self.open(device).await?, device).await?;
        ensure!(
            response["ok"] == true && response["payload"]["auth"]["role"] == "node",
            "node auth failed"
        );
        let id = response["payload"]["server"]["connId"]
            .as_str()
            .context("connection id")?;
        Ok((socket, id.to_owned()))
    }
}

async fn node<S: AsyncRead + AsyncWrite + Unpin>(
    io: S,
    device: &Device,
) -> Result<(WebSocketStream<S>, Value)> {
    let (mut ws, _) = tokio_tungstenite::client_async("ws://localhost/ws", io).await?;
    let hello = json!({
        "type": "req", "id": "node", "method": "connect",
        "params": {"minProtocol": 4, "maxProtocol": 4, "role": "node",
            "client": {"id": device.id, "version": "1", "platform": "ios", "mode": "node"},
            "auth": {"deviceToken": device.token.expose_secret()}}
    });
    ws.send(Message::text(hello.to_string())).await?;
    let frame = response(&mut ws, "node").await?;
    Ok((ws, frame))
}

async fn response<S: AsyncRead + AsyncWrite + Unpin>(
    ws: &mut WebSocketStream<S>,
    id: &str,
) -> Result<Value> {
    while let Some(message) = ws.next().await {
        let message = message?;
        if message.is_text() {
            let frame: Value = serde_json::from_str(message.to_text()?)?;
            if frame["type"] == "res" && frame["id"] == id {
                return Ok(frame);
            }
        }
    }
    anyhow::bail!("disconnected before handshake response")
}

async fn disconnected(mut socket: WebSocketStream<DuplexStream>) -> Result<()> {
    timeout(Duration::from_secs(5), async {
        while let Some(result) = socket.next().await {
            match result {
                Ok(Message::Close(_))
                | Err(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake)) => break,
                Err(error) => return Err(error),
                _ => {},
            }
        }
        Ok(())
    })
    .await
    .context("live socket remained connected")??;
    Ok(())
}

// Keep the native TCP bridges alive across both transitions. Only the actual
// gateway restart or relay key removal should terminate a connected client.
struct NativeClient {
    proxy: TcpListener,
    waiting: JoinSet<std::io::Result<Option<TcpStream>>>,
    bridges: JoinSet<std::io::Result<(u64, u64)>>,
}

impl NativeClient {
    async fn bind() -> Result<Self> {
        Ok(Self {
            proxy: TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?,
            waiting: JoinSet::new(),
            bridges: JoinSet::new(),
        })
    }

    async fn wait(&mut self, host: &mut Host, device: &Device, operation: &str) -> Result<()> {
        let mut request = json!({"op": operation});
        if operation == "restart" {
            // Forward only the grant received by the device over the pairing tunnel.
            request["client"] = json!({
                "port": self.proxy.local_addr()?.port(),
                "bearer": device.bearer.expose_secret(),
                "session": device.session,
                "fingerprint": device.host.fingerprint(),
            });
        }
        let signal = control(request);
        tokio::pin!(signal);
        // One slot belongs to the live node. Queue HTTP traffic locally while
        // the remaining slots carry the native WebSocket and other requests.
        let capacity = Limits::default().max_sessions_per_key.saturating_sub(1);
        ensure!(capacity > 0, "no native relay capacity");
        loop {
            tokio::select! {
                result = &mut signal => {
                    result?;
                    return Ok(());
                }
                Some(done) = self.bridges.join_next() => {
                    // A peer may close its TCP stream without a graceful shutdown.
                    let _ = done?;
                }
                accepted = self.proxy.accept(), if self.waiting.len() < 16 => {
                    let (local, _) = accepted?;
                    if host.approved.is_none() {
                        // Revocation already required an explicit Offline response.
                        // Keep client retries local until the test exits.
                        continue;
                    }
                    // Speculative TCP connections must not reserve a relay slot.
                    self.waiting.spawn(async move {
                        let n = local.peek(&mut [0; 1]).await?;
                        Ok((n > 0).then_some(local))
                    });
                }
                Some(ready) = self.waiting.join_next(), if self.bridges.len() < capacity => {
                    let Ok(Some(mut local)) = ready? else { continue };
                    if host.approved.is_none() {
                        continue;
                    }
                    let mut tunnel = match host.open(device).await {
                        Ok(tunnel) => tunnel,
                        Err(error) => {
                            // A single refused dial cannot invalidate other authenticated streams.
                            eprintln!("Native relay connection failed ({}/{} active): {error}", self.bridges.len(), capacity);
                            continue;
                        },
                    };
                    self.bridges.spawn(async move {
                        tokio::io::copy_bidirectional(&mut local, &mut tunnel).await
                    });
                }
            }
        }
    }
}

pub(crate) async fn run(port: u16, endpoint: Endpoint, relay: Option<TestRelay>) -> Result<()> {
    let listener = Listener::spawn(ListenerConfig::new(endpoint.clone(), key()?));
    listener
        .status()
        .wait_for(|s| *s == ListenerStatus::Listening)
        .await?;
    let mut host = Host {
        listener,
        endpoint,
        keys: Keys::generate()?,
        port,
        approved: None,
        authority: std::env::var_os("PROOF_GRANT_AUTHORITY").is_some(),
    };
    if host.authority {
        ensure!(relay.is_some(), "the grant test requires the local relay");
        if std::env::var_os("PROOF_EXTERNAL_CLIENT").is_none() {
            return exercise_authority(host).await;
        }
    }
    if relay.is_some() {
        host.check_expiry().await?;
    }
    let device = host.enroll(relay.is_some(), Keys::generate()?).await?;
    let (mut socket, mut connection_id) = host.reconnect(&device).await?;
    let _restarted = if let Some(local) = relay {
        let address = local.address();
        let mut status = host.listener.status();
        local.stop();
        status
            .wait_for(|s| matches!(s, ListenerStatus::Unreachable(_)))
            .await?;
        disconnected(socket).await?;
        let restarted = TestRelay::start_with(Config {
            address,
            ..relay_config()
        })?;
        status.wait_for(|s| *s == ListenerStatus::Listening).await?;
        let previous = connection_id;
        (socket, connection_id) = host.reconnect(&device).await?;
        ensure!(
            previous != connection_id,
            "connection id reused after relay restart"
        );
        eprintln!("Relay restarted, node reconnected to the pinned host");
        Some(restarted)
    } else {
        eprintln!(
            "Authenticated session through hosted relay {}",
            host.endpoint
        );
        None
    };
    let mut client = if std::env::var_os("PROOF_EXTERNAL_CLIENT").is_some() {
        let mut client = NativeClient::bind().await?;
        client.wait(&mut host, &device, "restart").await?;
        // Leave automatic reconnects queued until the replacement gateway is ready.
        control(json!({"op": "restarting"})).await?;
        Some(client)
    } else {
        control(json!({"op": "restart"})).await?;
        None
    };
    disconnected(socket).await?;
    let (node_socket, last_id) = host.reconnect(&device).await?;
    ensure!(
        last_id != connection_id,
        "connection id reused after gateway restart"
    );
    eprintln!("Gateway restarted, node reconnected and seeded session recovered");
    let chat = if let Some(client) = &mut client {
        // The native client owns the live operator socket in this mode.
        client.wait(&mut host, &device, "revoke").await?;
        None
    } else {
        let mut chat = open_chat(host.open(&device).await?, device.bearer.expose_secret()).await?;
        let connected = response(&mut chat, "connect").await?;
        ensure!(connected["ok"] == true && connected["payload"]["auth"]["role"] == "operator");
        control(json!({"op": "revoke"})).await?;
        Some(chat)
    };
    host.approved = None;
    if host.authority {
        // Removing the dial key can reset open streams. Require the gateway's
        // authenticated close before testing the independent relay refusal.
        timeout(Duration::from_secs(5), revoked(node_socket)).await??;
        ensure!(host.listener.set_dial_keys(vec![]).await? == Applied::Answered(Status::Ok));
    } else {
        ensure!(host.listener.set_dial_keys(vec![]).await? == Applied::Answered(Status::Ok));
        disconnected(node_socket).await?;
    }
    if let Some(chat) = chat {
        disconnected(chat).await?;
    }
    host.offline(&device.dial).await.context("revoked dial")?;

    // Verify both credentials independently of the relay's refusal.
    let direct = || TcpStream::connect((Ipv4Addr::LOCALHOST, port));
    let (_, denied) = node(direct().await?, &device).await?;
    ensure!(
        denied["ok"] == false && denied["error"]["code"] == "UNAUTHORIZED",
        "expected revoked node rejection"
    );
    sessions(direct().await?, Some(device.bearer.expose_secret()), None).await?;
    if let Some(client) = &mut client {
        client.wait(&mut host, &device, "revoked").await?;
    }
    eprintln!("Live node closed, relay redial refused, node token and operator key rejected");
    Ok(())
}

// The parent owns a real PairingStore and gateway. Only this test executable
// handles the Sheprd identity, confirmed channel and private control pipes.
async fn exercise_authority(mut host: Host) -> Result<()> {
    let mut keys = Keys::generate()?;
    for _ in 0..2 {
        let device = host.enroll(true, keys).await?;
        let (mut initial, hello) = node(host.open(&device).await?, &device).await?;
        ensure!(hello["ok"] == true, "initial node refused");
        initial.close(None).await?;
        host.approved = None;
        ensure!(host.listener.set_dial_keys(vec![]).await? == Applied::Answered(Status::Ok));
        host.offline(&device.dial).await?;

        let restored = control(json!({"op":"recover","grantId":device.grant_id})).await?;
        host.port = serde_json::from_value(restored["port"].clone())?;
        let dial: Key = serde_json::from_value::<Vec<u8>>(restored["dial"].clone())?
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid restored dial key"))?;
        let x25519 = serde_json::from_value(restored["peer"].clone())?;
        host.approved = Some(Peer { dial, x25519 });
        ensure!(host.listener.set_dial_keys(vec![dial]).await? == Applied::Answered(Status::Ok));

        let (node_ws, hello) = node(host.open(&device).await?, &device).await?;
        ensure!(hello["ok"] == true, "recovered node refused");
        // Use the same grant handoff and TCP proxy as both mobile suites.
        // The parent verifies both operator closes before releasing this wait.
        let mut client = NativeClient::bind().await?;
        client.wait(&mut host, &device, "restart").await?;
        revoked(node_ws).await?;
        host.approved = None;
        ensure!(host.listener.set_dial_keys(vec![]).await? == Applied::Answered(Status::Ok));
        host.offline(&device.dial).await?;
        keys = device.keys;
    }
    Ok(())
}

async fn revoked(mut ws: WebSocketStream<DuplexStream>) -> Result<()> {
    while let Some(frame) = ws.next().await {
        if let Message::Close(Some(close)) = frame? {
            ensure!(u16::from(close.code) == 4003 && close.reason == "device revoked");
            return Ok(());
        }
    }
    anyhow::bail!("missing authenticated close")
}

#[cfg(test)]
mod tests {
    use {crate::pairing::take_secret, secrecy::ExposeSecret, serde_json::json};

    #[test]
    fn credentials_move_out_of_the_frame_and_debug_is_redacted() {
        let mut frame = json!({"token":"test-node-value", "bearer":"test-operator-value"});
        for field in ["token", "bearer"] {
            let credential = take_secret(&mut frame, field).unwrap();
            assert!(frame[field].is_null());
            assert!(!format!("{credential:?}").contains(credential.expose_secret()));
            assert!(take_secret(&mut frame, field).is_err());
        }
        for mut invalid in [json!({}), json!({"token":""}), json!({"token":42})] {
            assert!(take_secret(&mut invalid, "token").is_err());
        }
    }
}
