use {
    axum::extract::ws::{CloseFrame, Message, WebSocket},
    futures::{SinkExt, stream::SplitSink},
    moltis_gateway::pairing::relay::RelayLease,
    tokio::sync::{mpsc, oneshot},
};

/// Only a confirmed database revoke can produce a terminal close code.
/// On storage failure drop the connection and allow a new authentication.
pub(crate) async fn wait_for_revoke(lease: Option<RelayLease>) -> bool {
    match lease {
        Some(lease) => lease.revoked().await.is_ok(),
        None => std::future::pending().await,
    }
}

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
