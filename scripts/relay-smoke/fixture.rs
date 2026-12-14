//! Run a real test peer against a disposable loopback relay or the hosted relay.
//! The test executable doubles as the client controller and the daemon child.
mod host;
use {
    anyhow::{Context, Result, ensure},
    futures_util::{SinkExt, StreamExt},
    p256::ecdsa::SigningKey,
    secrecy::{ExposeSecret, Secret},
    serde_json::{Value, json},
    sheprd_relay::{Endpoint, RouteId, client_ws, route::pairing_dial_key, testing::TestRelay},
    sheprd_tunnel::{
        Identity, Initiator, Keys, handshake::pairing_code, keys::IDENTITY_LEN, stream,
    },
    std::{path::PathBuf, time::Duration},
    tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest},
};

#[tokio::main]
async fn main() -> Result<()> {
    let arg = PathBuf::from(std::env::args_os().nth(1).context("test path")?);
    if arg.is_dir() {
        tokio::time::timeout(Duration::from_secs(90), client(arg)).await?
    } else {
        let url = tokio::fs::read_to_string(arg.with_extension("url")).await?;
        ensure!(url.starts_with("http://127.0.0.1:"));
        host::run(Endpoint::parse(&url)?).await
    }
}

async fn client(dir: PathBuf) -> Result<()> {
    let local;
    let hosted;
    let endpoint = if std::env::args_os().nth(2).as_deref() == Some("--hosted".as_ref()) {
        hosted = Endpoint::parse("https://sfo3.relay.sheprd.org")?;
        &hosted
    } else {
        local = TestRelay::start()?;
        tokio::fs::write(dir.join("sheprd-relay.url"), local.url()).await?;
        local.endpoint()
    };
    println!("ready");
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let fields: Value = serde_json::from_str(&lines.next_line().await?.context("invitation")?)?;
    let field = |name: &str| serde_json::from_value::<[u8; 32]>(fields[name].clone());
    let route = RouteId::from_bytes(field("route")?);
    let secret = Secret::new(field("secret")?);
    let x = field("hostX25519")?;
    let fingerprint = field("hostFingerprint")?;
    let keys = Keys::generate()?;
    let (start, msg) = Initiator::pairing(
        &keys,
        &x,
        &fingerprint,
        route.as_bytes(),
        secret.expose_secret(),
    )?;
    let session =
        client_ws::dial(endpoint, &route, &pairing_dial_key(secret.expose_secret())).await?;
    let mut tunnel = stream::connect(session, start, &msg, x).await?;
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)?;
    let dial = SigningKey::from_slice(&bytes)?;
    tunnel.io.write_all(&client_ws::public(&dial)).await?;
    println!("{:06}", pairing_code(&tunnel.hash));
    let mut identity = [0; IDENTITY_LEN];
    tunnel.io.read_exact(&mut identity).await?;
    let host = Identity::from_bytes(&identity)?;
    ensure!(host.fingerprint() == fingerprint && host.x25519() == x);
    let mut buffer = vec![0; usize::from(tunnel.io.read_u16().await?)];
    tunnel.io.read_exact(&mut buffer).await?;
    let grant: Value = serde_json::from_slice(Secret::new(buffer).expose_secret())?;
    let id = grant["grantId"].as_str().context("grant")?;
    ensure!(grant["scopes"] == json!(["operator.read", "operator.write"]));
    tunnel.io.write_all(id.as_bytes()).await?;
    let mut receipt = [0; 43];
    tunnel.io.read_exact(&mut receipt).await?;
    ensure!(receipt == id.as_bytes());
    println!("activated");
    let key = Secret::new(grant["bearer"].as_str().context("key")?.to_owned());
    let mut live: Option<tokio_tungstenite::WebSocketStream<tokio::io::DuplexStream>> = None;
    while let Some(op) = lines.next_line().await? {
        let session = client_ws::dial(endpoint, &route, &dial).await;
        if op == "revoked" {
            ensure!(matches!(
                session,
                Err(client_ws::Error::Refused(
                    sheprd_relay::wire::Status::Offline
                ))
            ));
            if let Some(mut ws) = live {
                while let Some(Ok(frame)) = ws.next().await {
                    if frame.is_close() {
                        break;
                    }
                }
            }
            println!("offline");
            return Ok(());
        }
        let (start, msg) = Initiator::session(&keys, &host, route.as_bytes())?;
        let mut stream = stream::connect(session?, start, &msg, x).await?.io;
        if op == "chat" {
            let mut request = "ws://localhost/ws/chat".into_client_request()?;
            request.headers_mut().insert(
                "Authorization",
                format!("Bearer {}", key.expose_secret()).parse()?,
            );
            let (mut ws, _) = tokio_tungstenite::client_async(request, stream).await?;
            let hello = json!({"type":"req","id":"hello","method":"connect","params":{
                "minProtocol":4,"maxProtocol":4,"role":"operator",
                "client":{"id":"relay-test","version":"1","platform":"cli","mode":"operator"},
                "auth":{"api_key":key.expose_secret()}
            }});
            ws.send(Message::text(hello.to_string())).await?;
            loop {
                let frame = ws.next().await.context("no hello")??;
                if let Message::Text(text) = frame {
                    let result: Value = serde_json::from_str(&text)?;
                    if result["id"] == "hello" {
                        ensure!(result["ok"] == true);
                        let methods = result["payload"]["features"]["methods"]
                            .as_array()
                            .context("methods")?;
                        ensure!(
                            methods.iter().any(|v| v == "chat.send")
                                && !methods.iter().any(|v| v == "exec.approval.resolve")
                        );
                        break;
                    }
                }
            }
            let select = json!({"type":"req","id":"select","method":"sessions.switch","params":{"key":"main"}});
            ws.send(Message::text(select.to_string())).await?;
            loop {
                let frame = ws.next().await.context("no session selection")??;
                if let Message::Text(text) = frame {
                    let result: Value = serde_json::from_str(&text)?;
                    if result["id"] == "select" {
                        ensure!(result["ok"] == true);
                        break;
                    }
                }
            }
            live = Some(ws);
            println!("ok");
            continue;
        }
        let auth = if op == "anonymous" {
            String::new()
        } else {
            format!("Authorization: Bearer {}\r\n", key.expose_secret())
        };
        if op == "upload" {
            // One byte above the gateway's ordinary JSON limit.
            let size = 2 * 1024 * 1024 + 1;
            let headers = format!(
                "POST /api/sessions/main/upload HTTP/1.1\r\nHost: localhost\r\n{auth}Content-Type: text/plain\r\nX-Filename: relay-test.txt\r\nConnection: close\r\nContent-Length: {size}\r\n\r\n"
            );
            stream.write_all(headers.as_bytes()).await?;
            stream.write_all(&vec![b'a'; size]).await?;
            let mut response = String::new();
            stream.read_to_string(&mut response).await?;
            ensure!(
                response.starts_with("HTTP/1.1 200"),
                "upload status {:?}",
                response.split_whitespace().nth(1)
            );
            let (_, body) = response
                .split_once("\r\n\r\n")
                .context("missing upload response")?;
            let data: Value = serde_json::from_str(body)?;
            ensure!(data["size"] == size && data["filename"] == "relay-test.txt");
            println!("ok");
            continue;
        }
        let query = r#"{"query":"{sessions{list{key}}}"}"#;
        let path = if op == "admin" {
            "/api/sheprd-relay/status"
        } else {
            "/graphql"
        };
        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\n{auth}Content-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{query}",
            query.len()
        );
        stream.write_all(request.as_bytes()).await?;
        let mut response = String::new();
        stream.read_to_string(&mut response).await?;
        if op == "sessions" {
            ensure!(response.starts_with("HTTP/1.1 200") && response.contains("\"sessions\""));
        } else {
            ensure!(
                response.starts_with("HTTP/1.1 4"),
                "unexpected {op} HTTP status {:?}",
                response.split_whitespace().nth(1)
            );
        }
        println!("ok");
    }
    Ok(())
}
