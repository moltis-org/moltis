//! Keep this test in its own binary. Tracing caches callsite interest process-wide,
//! so a parallel grant test without our subscriber can disable a span on first use.

#![cfg(feature = "tracing")]

use std::sync::mpsc;

use {
    moltis_gateway::pairing::{
        PairingStore,
        relay::{RelayAccess, RelayPeer},
    },
    sqlx::SqlitePool,
    tracing::{
        Subscriber,
        span::{Attributes, Id},
    },
    tracing_subscriber::{
        Layer,
        layer::{Context, SubscriberExt},
    },
};

struct GrantSpans(mpsc::Sender<&'static str>);

impl<S: Subscriber> Layer<S> for GrantSpans {
    fn on_new_span(&self, attrs: &Attributes<'_>, _: &Id, _: Context<'_, S>) {
        let meta = attrs.metadata();
        if meta
            .module_path()
            .is_some_and(|path| path.ends_with("pairing::relay"))
        {
            assert!(
                meta.fields().is_empty(),
                "{} recorded arguments",
                meta.name()
            );
            assert!(self.0.send(meta.name()).is_ok());
        }
    }
}

#[tokio::test]
async fn grant_spans_do_not_record_arguments() -> anyhow::Result<()> {
    let pool = SqlitePool::connect("sqlite::memory:").await?;
    moltis_gateway::run_migrations(&pool).await?;
    let store = PairingStore::new(pool);
    let (tx, rx) = mpsc::channel();
    let subscriber = tracing_subscriber::registry().with(GrantSpans(tx));
    let _guard = tracing::subscriber::set_default(subscriber);
    let peer = RelayPeer {
        host_fingerprint: [1; 32],
        x25519: [2; 32],
        dial_key: [3; 33],
    };
    let pending = store.prepare_relay_grant(peer, RelayAccess::Chat).await?;
    let id = pending.grant_id();
    store.activate_relay_grant(peer, &id, pending).await?;
    assert!(store.recover_relay_grant(peer, &id).await?.is_some());

    let spans: Vec<_> = rx.try_iter().collect();
    for name in [
        "prepare_relay_grant",
        "activate_relay_grant",
        "recover_relay_grant",
        "relay_grants",
    ] {
        assert!(spans.contains(&name), "missing {name} among {spans:?}");
    }
    Ok(())
}
