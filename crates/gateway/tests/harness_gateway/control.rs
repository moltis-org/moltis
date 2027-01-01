//! Exercise stream-only dispatch, cooldown across chat.send calls, exact
//! selection, and a real abort while the backup waits to send its tool call.
use super::*;

pub(super) async fn run(
    case: Case,
    gateway: &Gateway,
    primary: TcpListener,
    backup: TcpListener,
    mut writer: mpsc::Receiver<String>,
    mut params: Value,
) -> Result<()> {
    let (tx, mut requests) = mpsc::unbounded_channel::<endpoint::Request>();
    params["stream_only"] = (!matches!(
        case,
        Case::AbortFallback | Case::BlockFallback | Case::Circuit
    ))
    .into();
    let drive = async {
        if case == Case::Circuit {
            for index in 0..4 {
                let response = gateway
                    .rpc(scopes::WRITE, "chat.send_sync", params.clone())
                    .await;
                ensure!(response.ok, "turn {index} failed {:?}", response.error);
                assert_eq!(response.payload.context("no response")?["provider"], BACKUP);
                if index < 3 {
                    assert_eq!(requests.try_recv()?.body["model"], MODEL);
                }
                assert_eq!(requests.try_recv()?.body["model"], BACKUP_MODEL);
                assert!(requests.try_recv().is_err());
            }
        } else if case == Case::AbortFallback {
            let response = gateway
                .rpc(scopes::WRITE, "chat.send", params.clone())
                .await;
            ensure!(response.ok, "start failed {:?}", response.error);
            let started = response.payload.context("no run id")?;
            assert_eq!(
                requests.recv().await.context("missing primary")?.body["model"],
                MODEL
            );
            let mut backup = requests.recv().await.context("missing secondary")?;
            assert_eq!(backup.body["model"], BACKUP_MODEL);
            loop {
                let frame: Value =
                    serde_json::from_str(&writer.recv().await.context("writer closed")?)?;
                let payload = &frame["payload"];
                if frame["event"] != "chat" {
                    continue;
                }
                match payload["state"].as_str() {
                    Some("delta") => {
                        assert_eq!(payload["text"], endpoint::FIRST);
                        let abort = gateway
                            .rpc(
                                scopes::WRITE,
                                "chat.abort",
                                json!({"runId":started["runId"]}),
                            )
                            .await;
                        ensure!(abort.ok, "abort failed {:?}", abort.error);
                        assert_eq!(
                            abort.payload.context("missing abort result")?["aborted"],
                            true
                        );
                    },
                    Some("aborted") => {
                        let saved = gateway.store.read(SESSION).await?;
                        let partial = saved.last().context("missing partial answer")?;
                        assert_eq!(partial["provider"], BACKUP);
                        assert_eq!(partial["model"], format!("{BACKUP}::{BACKUP_MODEL}"));
                        assert_eq!(partial["content"], endpoint::FIRST);
                        break;
                    },
                    Some("tool_call_start" | "error" | "final" | "retrying") => {
                        anyhow::bail!("unexpected event {payload}")
                    },
                    _ => {},
                }
            }
            // No arbitrary sleep. Closing the HTTP body drops the server's gate.
            backup.release.closed().await;
            // The prior tool-capable turn and this plain turn use different
            // dispatch paths. A received Retry-After outlives cancellation.
            params["stream_only"] = true.into();
            let next = gateway.rpc(scopes::WRITE, "chat.send_sync", params).await;
            ensure!(next.ok, "after abort {:?}", next.error);
            assert_eq!(requests.try_recv()?.body["model"], BACKUP_MODEL);
        } else {
            let response = gateway
                .rpc(scopes::WRITE, "chat.send_sync", params.clone())
                .await;
            assert_eq!(requests.try_recv()?.body["model"], MODEL);
            if case == Case::PlainLimit {
                ensure!(response.ok, "plain fallback {:?}", response.error);
                let answer = response.payload.context("missing answer")?;
                assert_eq!(answer["provider"], BACKUP);
                assert_eq!(answer["model"], format!("{BACKUP}::{BACKUP_MODEL}"));
                assert_eq!(requests.try_recv()?.body["model"], BACKUP_MODEL);
                // Reverse the transition. A newly constructed tool-enabled
                // turn must honor the stream-only request's live hint.
                params["stream_only"] = false.into();
                let next = gateway.rpc(scopes::WRITE, "chat.send_sync", params).await;
                ensure!(next.ok, "second turn failed {:?}", next.error);
                assert_eq!(requests.try_recv()?.body["model"], BACKUP_MODEL);
                let saved = gateway.store.read(SESSION).await?;
                assert_eq!(saved.last().context("no assistant")?["provider"], BACKUP);
            } else {
                assert!(!response.ok);
            }
        }
        assert!(requests.try_recv().is_err(), "unexpected request or replay");
        assert!(gateway.approvals.pending_ids().await.is_empty());
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        result=axum::serve(primary,endpoint::router(case,false,tx.clone())).into_future()=>anyhow::bail!("primary stopped: {result:?}"),
        result=axum::serve(backup,endpoint::router(case,true,tx)).into_future()=>anyhow::bail!("secondary stopped: {result:?}"),
        result=drive=>result,
    }
}
