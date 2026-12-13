//! External transport for the daemon's private stdin/stdout protocol.
//! No gateway admin credential, user-supplied destination, or public socket.
use {
    anyhow::{Context, Result, ensure},
    p256::ecdsa::SigningKey,
    secrecy::{ExposeSecret, Secret},
    serde_json::{Value, json},
    sheprd_relay::{
        Endpoint, RouteId,
        client_ws::{self, Applied, Listener, ListenerConfig, ListenerStatus},
        route::pairing_dial_key,
        wire::{Key, Status},
    },
    sheprd_tunnel::{Keys, Responder, handshake::pairing_code, stream},
    std::{net::Ipv4Addr, os::unix::fs::PermissionsExt, path::Path, sync::Arc, time::Duration},
    tokio::{
        fs,
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines, Stdin},
        net::TcpStream,
        task::JoinSet,
        time::timeout,
    },
};

async fn keys(path: &Path) -> Result<(SigningKey, Keys)> {
    let bytes = Secret::new(if path.try_exists()? {
        let meta = fs::symlink_metadata(path).await?;
        ensure!(meta.is_file() && meta.permissions().mode() & 0o077 == 0 && meta.len() == 128);
        fs::read(path).await?
    } else {
        let mut data = vec![0; 128];
        getrandom::fill(&mut data)?;
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .await?;
        file.write_all(&data).await?;
        file.sync_all().await?;
        data
    });
    let data = bytes.expose_secret().as_slice();
    let (sign, data) = data.split_first_chunk::<32>().context("signing key")?;
    let signing = SigningKey::from_slice(sign)?;
    let (x, data) = data.split_first_chunk::<32>().context("tunnel key")?;
    Ok((signing, Keys::from_secrets(*x, data.try_into()?)))
}

type Input = Lines<BufReader<Stdin>>;

async fn read(input: &mut Input) -> Result<Value> {
    let raw = Secret::new(input.next_line().await?.context("daemon closed")?);
    Ok(serde_json::from_str(raw.expose_secret())?)
}

async fn send(value: Value) -> Result<()> {
    let mut out = tokio::io::stdout();
    out.write_all(&serde_json::to_vec(&value)?).await?;
    out.write_all(b"\n").await?;
    out.flush().await?;
    Ok(())
}

async fn pair(
    input: &mut Input,
    listener: &mut Listener,
    keys: &Keys,
    secret: Secret<[u8; 32]>,
) -> Result<()> {
    listener
        .status()
        .wait_for(|s| *s == ListenerStatus::Listening)
        .await?;
    let public = client_ws::public(&pairing_dial_key(secret.expose_secret()));
    ensure!(listener.add_pairing_key(public, 120).await? == Applied::Answered(Status::Ok));
    send(json!(true)).await?;
    let incoming = listener.accept().await.context("listener stopped")??;
    ensure!(incoming.key == public);
    let responder = Responder::pairing(keys, listener.route().as_bytes(), secret.expose_secret())?;
    let mut tunnel = stream::accept(incoming.session, keys, responder, |_| true).await?;
    let mut dial = [0; 33];
    tunnel.io.read_exact(&mut dial).await?;
    p256::ecdsa::VerifyingKey::from_sec1_bytes(&dial)?;
    send(json!({"peer":tunnel.remote,"dial":dial.as_slice(),"code":format!("{:06}",pairing_code(&tunnel.hash))})).await?;
    let grant = Secret::new(serde_json::to_vec(&read(input).await?)?);
    tunnel.io.write_all(&keys.identity().to_bytes()).await?;
    tunnel
        .io
        .write_u16(u16::try_from(grant.expose_secret().len())?)
        .await?;
    tunnel.io.write_all(grant.expose_secret()).await?;
    let mut receipt = [0; 43];
    tunnel.io.read_exact(&mut receipt).await?;
    let ack = std::str::from_utf8(&receipt)?;
    send(json!(ack)).await?;
    ensure!(read(input).await?.as_str() == Some(ack));
    tunnel.io.write_all(&receipt).await?;
    Ok(())
}

async fn serve(mut listener: Listener, keys: Arc<Keys>, config: Value) -> Result<()> {
    let dial: Key = serde_json::from_value::<Vec<u8>>(config["dial"].clone())?
        .try_into()
        .map_err(|_| anyhow::anyhow!("dial key"))?;
    let peer: [u8; 32] = serde_json::from_value(config["peer"].clone())?;
    let port: u16 = serde_json::from_value(config["port"].clone())?;
    ensure!(matches!(
        listener.set_dial_keys(vec![dial]).await?,
        Applied::Queued | Applied::Answered(Status::Ok)
    ));
    let mut status = listener.status();
    let mut sessions = JoinSet::new();
    loop {
        let current = status.borrow_and_update().clone();
        ensure!(!matches!(
            current,
            ListenerStatus::Replaced | ListenerStatus::Stopped
        ));
        send(json!(current == ListenerStatus::Listening)).await?;
        loop {
            tokio::select! {
                changed=status.changed()=>{changed?;break;},
                _=sessions.join_next(),if !sessions.is_empty()=>{},
                incoming=listener.accept()=>{
                    let Some(incoming)=incoming else {anyhow::bail!("listener ended")};
                    let Ok(incoming)=incoming else {continue};
                    if incoming.key!=dial || sessions.len()>=4 {continue;}
                    let keys=keys.clone();
                    let route=listener.route();
                    sessions.spawn(async move{
                        let responder=Responder::session(&keys,route.as_bytes())?;
                        let mut tunnel=timeout(Duration::from_secs(15),stream::accept(incoming.session,&keys,responder,|x|*x==peer)).await??;
                        let mut connection=TcpStream::connect((Ipv4Addr::LOCALHOST,port)).await?;
                        tokio::io::copy_bidirectional(&mut tunnel.io,&mut connection).await?;
                        Ok::<_,anyhow::Error>(())
                    });
                }
            }
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    run(Endpoint::parse("https://sfo3.relay.sheprd.org")?).await
}

pub(crate) async fn run(endpoint: Endpoint) -> Result<()> {
    let path = std::env::args_os()
        .nth(1)
        .context("missing private identity path")?;
    let (signing, keys) = keys(Path::new(&path)).await?;
    let identity = keys.identity();
    let route = RouteId::of(signing.verifying_key());
    send(json!({"route":route.as_bytes(),"fingerprint":identity.fingerprint(),"x":identity.x25519()})).await?;
    let mut input = BufReader::new(tokio::io::stdin()).lines();
    let mut config = read(&mut input).await?;

    let mut listener = Listener::spawn(ListenerConfig::new(endpoint, signing));
    if config.is_array() {
        let secret = Secret::new(serde_json::from_value(config)?);
        timeout(
            Duration::from_secs(120),
            pair(&mut input, &mut listener, &keys, secret),
        )
        .await??;
        config = read(&mut input).await?;
    }
    tokio::select! {
        _=input.next_line()=>Ok(()),
        result=serve(listener,Arc::new(keys),config)=>result,
    }
}
