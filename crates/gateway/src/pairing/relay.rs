//! In-process boundary for a trusted relay transport. The transport authenticates
//! the handshake and obtains local confirmation before preparing a grant.
//! No invitation, private key or recoverable bearer is stored in the database.

use std::time::{Duration, Instant};

use {
    base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD},
    moltis_auth::PendingApiKey,
    moltis_protocol::scopes,
    secrecy::{ExposeSecret, Secret},
    sha2::{Digest, Sha256},
    sqlx::SqlitePool,
    tokio::sync::watch,
};

use crate::pairing::{PairingStore, generate_token, sha256_hex};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid relay peer or grant")]
    InvalidGrant,
    #[error("device already enrolled")]
    AlreadyEnrolled,
    #[error("relay grant acknowledgment expired or did not match the peer")]
    InvalidAcknowledgment,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    Auth(#[from] moltis_auth::Error),
}

type Result<T> = std::result::Result<T, Error>;

/// Public identities from the authenticated Sheprd exchange. Never construct
/// these from a gateway client ID or an unauthenticated invitation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RelayPeer {
    pub host_fingerprint: [u8; 32],
    pub x25519: [u8; 32],
    pub dial_key: [u8; 33],
}

/// Render the short-lived invitation locally. No external QR service sees the secret.
pub fn invitation_svg(invitation: &str) -> Option<String> {
    Some(
        qrcode::QrCode::new(invitation)
            .ok()?
            .render::<qrcode::render::svg::Color>()
            .quiet_zone(true)
            .build(),
    )
}

impl RelayPeer {
    pub fn device_id(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.x25519)
    }

    fn validate(&self) -> Result<()> {
        if self.host_fingerprint == [0; 32]
            || self.x25519 == [0; 32]
            || !matches!(self.dial_key[0], 2 | 3)
        {
            return Err(Error::InvalidGrant);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelayAccess {
    Chat,
    ChatAndApprovals,
}

impl RelayAccess {
    pub fn from_scopes(scopes: &[String]) -> Option<Self> {
        [Self::Chat, Self::ChatAndApprovals]
            .into_iter()
            .find(|access| access.scopes() == scopes)
    }

    fn scopes(self) -> Vec<String> {
        let mut scopes = vec![scopes::READ.into(), scopes::WRITE.into()];
        if self == Self::ChatAndApprovals {
            scopes.push(scopes::APPROVALS.into());
        }
        scopes
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct RelayGrant {
    pub peer: RelayPeer,
    pub access: RelayAccess,
    pub api_key_id: i64,
    pub grant_id: String,
}

/// Deliver both secrets over the confirmed channel. Drop on cancellation or
/// disconnect. Only the owner of this one-shot handle can commit the grant.
pub struct PendingRelayGrant {
    peer: RelayPeer,
    access: RelayAccess,
    generation: i64,
    issued: Instant,
    operator: PendingApiKey,
    node: Secret<String>,
}

// A receipt is a correlation value, never an authentication credential.
// Derive it from the per-issuance verifier without disclosing the verifier
// or persisting additional secrets. This also covers existing grant rows.
fn grant_id(token_hash: &str) -> String {
    let digest = Sha256::new()
        .chain_update(b"moltis/relay/grant/v1\0")
        .chain_update(token_hash.as_bytes())
        .finalize();
    URL_SAFE_NO_PAD.encode(digest)
}

impl PendingRelayGrant {
    pub fn grant_id(&self) -> String {
        grant_id(&sha256_hex(self.node.expose_secret()))
    }

    pub fn operator_key(&self) -> &Secret<String> {
        self.operator.secret()
    }

    pub fn device_token(&self) -> &Secret<String> {
        &self.node
    }
}

impl PairingStore {
    /// The generation invalidates sibling pending handles after a grant is issued.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub async fn prepare_relay_grant(
        &self,
        peer: RelayPeer,
        access: RelayAccess,
    ) -> Result<PendingRelayGrant> {
        peer.validate()?;
        let existing: Option<(i64, bool)> = sqlx::query_as(
            "SELECT relay_generation, status = 'revoked' FROM paired_devices WHERE device_id = ?",
        )
        .bind(peer.device_id())
        .fetch_optional(&self.pool)
        .await?;
        let generation = match existing {
            None => 0,
            Some((generation, true)) if generation > 0 => generation,
            _ => return Err(Error::AlreadyEnrolled),
        };
        Ok(PendingRelayGrant {
            peer,
            access,
            generation,
            issued: Instant::now(),
            operator: PendingApiKey::generate(),
            node: Secret::new(format!("mdt_{}", generate_token())),
        })
    }

    /// Call only for an acknowledgment on the original authenticated channel.
    /// If the commit receipt is lost, use recover_relay_grant on reconnect.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub async fn activate_relay_grant(
        &self,
        acknowledged_peer: RelayPeer,
        acknowledged_id: &str,
        pending: PendingRelayGrant,
    ) -> Result<RelayGrant> {
        let PendingRelayGrant {
            peer,
            access,
            issued,
            generation,
            operator,
            node,
        } = pending;
        let token = node.expose_secret();
        let hash = sha256_hex(token);
        let grant_id = grant_id(&hash);
        if peer != acknowledged_peer
            || grant_id != acknowledged_id
            || issued.elapsed() >= Duration::from_secs(120)
        {
            return Err(Error::InvalidAcknowledgment);
        }
        let device_id = peer.device_id();
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query(
            "INSERT INTO paired_devices (device_id, platform, relay_generation) VALUES (?, 'relay', 1)
             ON CONFLICT(device_id) DO UPDATE SET status = 'active', revoked_at = NULL,
                 relay_generation = relay_generation + 1
             WHERE status = 'revoked' AND relay_generation > 0 AND relay_generation = ?",
        )
        .bind(&device_id)
        .bind(generation)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() != 1 {
            return Err(Error::AlreadyEnrolled);
        }

        let scopes = access.scopes();
        let api_key_id = operator
            .insert(&mut tx, &format!("Relay {device_id}"), Some(&scopes))
            .await?;
        sqlx::query(
            "INSERT INTO device_tokens (token_hash, token_prefix, device_id, scopes)
             SELECT ?, ?, ?, scopes FROM api_keys WHERE id = ?",
        )
        .bind(&hash)
        .bind(token.get(..12).ok_or(Error::InvalidGrant)?)
        .bind(&device_id)
        .bind(api_key_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO relay_grants (device_id, api_key_id, token_hash, host_fingerprint, peer_key, dial_key)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(device_id)
        .bind(api_key_id)
        .bind(hash)
        .bind(peer.host_fingerprint.as_slice())
        .bind(peer.x25519.as_slice())
        .bind(peer.dial_key.as_slice())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.notify_grant_change();
        Ok(RelayGrant {
            grant_id,
            peer,
            access,
            api_key_id,
        })
    }

    /// Restore the dial allowlist for this host only. Recovery never mints
    /// credentials or treats missing or malformed scopes as unrestricted.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub async fn relay_grants(&self, host_fingerprint: [u8; 32]) -> Result<Vec<RelayGrant>> {
        let rows = sqlx::query_as::<_, (String, i64, Vec<u8>, Vec<u8>, String, String)>(
            "SELECT g.device_id, g.api_key_id, g.peer_key, g.dial_key, a.scopes, g.token_hash
             FROM relay_grants g
             JOIN api_keys a ON a.id = g.api_key_id AND a.revoked_at IS NULL
             JOIN paired_devices d ON d.device_id = g.device_id AND d.status = 'active'
             JOIN device_tokens t ON t.token_hash = g.token_hash AND t.device_id = d.device_id
             WHERE g.host_fingerprint = ? AND t.revoked = 0 AND a.scopes = t.scopes",
        )
        .bind(host_fingerprint.as_slice())
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(id, api_key_id, x, dial, scopes, hash)| {
                let peer = RelayPeer {
                    host_fingerprint,
                    x25519: x.try_into().map_err(|_| Error::InvalidGrant)?,
                    dial_key: dial.try_into().map_err(|_| Error::InvalidGrant)?,
                };
                peer.validate()?;
                if peer.device_id() != id {
                    return Err(Error::InvalidGrant);
                }
                let scopes: Vec<String> =
                    serde_json::from_str(&scopes).map_err(|_| Error::InvalidGrant)?;
                let access = RelayAccess::from_scopes(&scopes).ok_or(Error::InvalidGrant)?;
                Ok(RelayGrant {
                    grant_id: grant_id(&hash),
                    peer,
                    access,
                    api_key_id,
                })
            })
            .collect()
    }

    /// Wake active transports after an API-key change. The database remains
    /// authoritative even when the change happened in a different process.
    pub fn notify_grant_change(&self) {
        self.grant_changes.send_replace(());
    }

    /// Bind a transport to the exact authenticated host, peer and dial key,
    /// even if a different grant for the same peer was previously revoked.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub async fn recover_relay_grant(
        &self,
        peer: RelayPeer,
        expected_id: &str,
    ) -> Result<Option<(RelayGrant, RelayLease)>> {
        let changes = self.grant_changes.subscribe();
        let grants = self.relay_grants(peer.host_fingerprint).await?;
        Ok(grants
            .into_iter()
            .find(|g| g.peer == peer && g.grant_id == expected_id)
            .map(|grant| {
                let lease = RelayLease {
                    id: grant.api_key_id,
                    changes,
                    pool: self.pool.clone(),
                };
                (grant, lease)
            }))
    }

    /// Subscribe before reading to avoid losing a revoke between verification
    /// and registration. A missing credential is a rejected handshake, while a
    /// valid, unrelated credential needs no relay watcher.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub async fn relay_lease(&self, credential: RelayCredential<'_>) -> Result<Option<RelayLease>> {
        let changes = self.grant_changes.subscribe();
        let id: Option<Option<i64>> = match credential {
            RelayCredential::Operator(id) => sqlx::query_scalar(
                "SELECT g.api_key_id FROM api_keys a LEFT JOIN relay_grants g ON a.id = g.api_key_id
                 WHERE a.id = ? AND a.revoked_at IS NULL",
            ).bind(id).fetch_optional(&self.pool).await?,
            RelayCredential::Device(token) => sqlx::query_scalar(
                "SELECT g.api_key_id FROM device_tokens t LEFT JOIN relay_grants g ON t.token_hash = g.token_hash
                 WHERE t.token_hash = ? AND t.revoked = 0",
            ).bind(sha256_hex(token)).fetch_optional(&self.pool).await?,
        };
        Ok(id.ok_or(Error::InvalidGrant)?.map(|id| RelayLease {
            id,
            changes,
            pool: self.pool.clone(),
        }))
    }
}

pub enum RelayCredential<'a> {
    Operator(i64),
    Device(&'a str),
}

pub struct RelayLease {
    id: i64,
    changes: watch::Receiver<()>,
    pool: SqlitePool,
}

impl RelayLease {
    /// An embedded router can have only a credential store. A migrated
    /// database still requires grant enforcement even without a watcher.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub async fn classify(
        pairing: Option<&PairingStore>,
        auth: Option<&moltis_auth::CredentialStore>,
        credential: RelayCredential<'_>,
    ) -> Result<Option<Self>> {
        if let Some(store) = pairing {
            return store.relay_lease(credential).await;
        }
        let Some(auth) = auth else {
            return Err(Error::InvalidGrant);
        };
        let pool = auth.db_pool();
        let migrated: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='relay_grants')",
        )
        .fetch_one(pool)
        .await?;
        if migrated
            && PairingStore::new(pool.clone())
                .relay_lease(credential)
                .await?
                .is_some()
        {
            return Err(Error::InvalidGrant);
        }
        Ok(None)
    }

    /// Stable, server-verified grant identity shared by the operator and node.
    pub fn api_key_id(&self) -> i64 {
        self.id
    }

    /// A new enrollment for the same peer cannot revive an old connection.
    /// Also cover out-of-process changes and API key resets without a wakeup.
    #[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
    pub async fn revoked(mut self) -> Result<()> {
        loop {
            tokio::select! {
                result = self.changes.changed() => result.map_err(|_| Error::InvalidGrant)?,
                () = tokio::time::sleep(Duration::from_secs(1)) => {},
            }
            let active: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM relay_grants WHERE api_key_id = ?)",
            )
            .bind(self.id)
            .fetch_one(&self.pool)
            .await?;
            if !active {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use {
        crate::pairing::{
            PairingStore,
            relay::{Error, RelayAccess, RelayPeer},
        },
        sqlx::SqlitePool,
        std::time::Duration,
    };

    fn test_peer() -> RelayPeer {
        RelayPeer {
            host_fingerprint: [1; 32],
            x25519: [2; 32],
            dial_key: [3; 33],
        }
    }

    #[tokio::test]
    async fn repeated_revoke_invalidates_pending_reenrollment_but_allows_fresh_grant() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        crate::run_migrations(&pool).await.unwrap();
        let store = PairingStore::new(pool.clone());
        let peer = test_peer();
        let initial = store
            .prepare_relay_grant(peer, RelayAccess::Chat)
            .await
            .unwrap();
        let original = store
            .activate_relay_grant(peer, &initial.grant_id(), initial)
            .await
            .unwrap();
        store.revoke_token(&peer.device_id()).await.unwrap();

        let pending = store
            .prepare_relay_grant(peer, RelayAccess::ChatAndApprovals)
            .await
            .unwrap();
        let stale = pending.grant_id();
        // A second store models a revocation from another connection owner.
        let other = PairingStore::new(pool.clone());
        other.revoke_token(&peer.device_id()).await.unwrap();
        let activation = store.activate_relay_grant(peer, &stale, pending).await;
        assert!(
            matches!(activation, Err(Error::AlreadyEnrolled)),
            "repeated revoke must invalidate the pending grant"
        );
        assert!(store.list_devices().await.unwrap().is_empty());
        let live: (i64, i64) = sqlx::query_as(
            "SELECT (SELECT COUNT(*) FROM api_keys WHERE revoked_at IS NULL),
                    (SELECT COUNT(*) FROM device_tokens WHERE revoked = 0)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(live, (0, 0));

        let fresh = store
            .prepare_relay_grant(peer, RelayAccess::Chat)
            .await
            .unwrap();
        let grant = store
            .activate_relay_grant(peer, &fresh.grant_id(), fresh)
            .await
            .unwrap();
        for id in [original.grant_id, stale] {
            assert!(
                other
                    .recover_relay_grant(peer, &id)
                    .await
                    .unwrap()
                    .is_none()
            );
        }
        let (recovered, _) = other
            .recover_relay_grant(peer, &grant.grant_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(recovered, grant);
    }

    #[cfg(feature = "tracing")]
    #[tokio::test]
    async fn grant_spans_do_not_record_arguments() {
        use {
            std::sync::mpsc,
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
                    assert!(meta.fields().is_empty());
                    self.0.send(meta.name()).unwrap();
                }
            }
        }

        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        crate::run_migrations(&pool).await.unwrap();
        let store = PairingStore::new(pool);
        let (tx, rx) = mpsc::channel();
        let subscriber = tracing_subscriber::registry().with(GrantSpans(tx));
        let _guard = tracing::subscriber::set_default(subscriber);
        let peer = test_peer();
        let pending = store
            .prepare_relay_grant(peer, RelayAccess::Chat)
            .await
            .unwrap();
        let id = pending.grant_id();
        store
            .activate_relay_grant(peer, &id, pending)
            .await
            .unwrap();
        assert!(
            store
                .recover_relay_grant(peer, &id)
                .await
                .unwrap()
                .is_some()
        );
        let spans: Vec<_> = rx.try_iter().collect();
        for name in [
            "prepare_relay_grant",
            "activate_relay_grant",
            "recover_relay_grant",
            "relay_grants",
        ] {
            assert!(spans.contains(&name));
        }
    }

    #[tokio::test]
    async fn acknowledgment_expires_even_if_the_peer_matches() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        crate::run_migrations(&pool).await.unwrap();
        let store = PairingStore::new(pool);
        let peer = test_peer();
        let mut pending = store
            .prepare_relay_grant(peer, RelayAccess::Chat)
            .await
            .unwrap();
        pending.issued -= Duration::from_secs(120);
        assert!(matches!(
            store
                .activate_relay_grant(peer, &pending.grant_id(), pending)
                .await,
            Err(Error::InvalidAcknowledgment)
        ));
        assert!(store.list_devices().await.unwrap().is_empty());
    }
}
