use std::sync::Arc;

use {
    axum::extract::ws::{CloseFrame, Message, WebSocket},
    futures::{
        SinkExt,
        stream::{SplitSink, SplitStream},
    },
    moltis_gateway::{
        auth::{AuthIdentity, AuthMethod},
        pairing::relay::{RelayAccess, RelayCredential, RelayLease},
        state::{ConnectedClient, GatewayState},
    },
    moltis_protocol::ConnectParams,
    tokio::sync::{mpsc, oneshot},
};

pub(crate) async fn write_frames(
    mut socket: SplitSink<WebSocket, Message>,
    mut frames: mpsc::Receiver<String>,
    revoked: oneshot::Receiver<()>,
) {
    tokio::select! {
        biased;
        Ok(()) = revoked => {
            let _ = socket.send(Message::Close(Some(CloseFrame {
                code: 4003,
                reason: "device revoked".into(),
            }))).await;
        }
        () = async {
            while let Some(frame) = frames.recv().await {
                if socket.send(Message::Text(frame.into())).await.is_err() {
                    break;
                }
            }
        } => {}
    }
}

/// Local setup and disabled auth normally ignore all frame credentials.
/// Do not upgrade an enrolled peer to an unrestricted local connection.
pub(crate) async fn relay_on_loopback(
    state: &GatewayState,
    identity: Option<&AuthIdentity>,
    params: &ConnectParams,
) -> bool {
    if !identity.is_some_and(|id| id.method == AuthMethod::Loopback) {
        return false;
    }
    let Some(auth) = &params.auth else {
        return false;
    };
    let pairing = state.pairing_store.as_deref();
    let store = state.credential_store.as_deref();
    if let (Some(key), Some(db)) = (&auth.api_key, store) {
        match db.verify_api_key(key).await {
            Ok(Some(verified)) => {
                if !matches!(
                    RelayLease::classify(
                        pairing,
                        store,
                        RelayCredential::Operator(verified.key_id)
                    )
                    .await,
                    Ok(None)
                ) {
                    return true;
                }
            },
            Err(_) => return true,
            Ok(None) => {},
        }
    }
    if let (Some(token), Some(pairing)) = (&auth.device_token, pairing)
        && matches!(pairing.verify_device_token(token).await, Ok(Some(_)))
    {
        return !matches!(
            pairing.relay_lease(RelayCredential::Device(token)).await,
            Ok(None)
        );
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run(
    state: &Arc<GatewayState>,
    client: ConnectedClient,
    ws_rx: &mut SplitStream<WebSocket>,
    lease: RelayLease,
    access: RelayAccess,
    node: bool,
    revoke_tx: oneshot::Sender<()>,
    mut write_handle: tokio::task::JoinHandle<()>,
) {
    let operator = (!node).then_some(crate::relay::Operator {
        key_id: lease.api_key_id(),
        access,
    });
    let revoked = tokio::select! {
        biased;
        result = lease.revoked() => result.is_ok(),
        () = crate::relay::socket::serve(state, client, ws_rx, operator) => false,
    };
    if revoked {
        let _ = revoke_tx.send(());
        let _ =
            tokio::time::timeout(std::time::Duration::from_millis(250), &mut write_handle).await;
    }
    write_handle.abort();
}
