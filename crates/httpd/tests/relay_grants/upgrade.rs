use {
    crate::{Stores, peer},
    moltis_auth::CredentialStore,
    moltis_gateway::pairing::{
        PairingStore,
        relay::{RelayAccess, RelayCredential},
    },
    secrecy::ExposeSecret,
};

#[tokio::test]
#[serial_test::serial(config_dir)]
async fn upgrade_preserves_paired_node_and_key_then_real_reset_removes_only_relay_access() {
    let dir = crate::TestHome::new();
    let pool = Stores::pool(dir.path()).await;
    let mut previous = sqlx::migrate!("../gateway/migrations");
    previous
        .migrations
        .to_mut()
        .retain(|migration| migration.version < 20261212070000);
    previous.run(&pool).await.unwrap();

    let pairing = PairingStore::new(pool.clone());
    let request = pairing
        .request_pair("existing-node", Some("Existing"), "ios", None)
        .await
        .unwrap();
    let legacy = pairing.approve(&request.id).await.unwrap();
    let auth = CredentialStore::with_config(pool.clone(), &Default::default())
        .await
        .unwrap();
    let scopes = ["operator.read".to_owned()];
    let (id, api_key) = auth
        .create_api_key("existing", Some(&scopes))
        .await
        .unwrap();
    pool.close().await;

    let db = Stores::open(dir.path()).await;
    let verified = db.auth.verify_api_key(&api_key).await.unwrap().unwrap();
    assert_eq!(verified.key_id, id);
    assert_eq!(verified.scopes, scopes);
    assert!(
        db.pairing
            .relay_lease(RelayCredential::Operator(id))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        db.pairing
            .verify_device_token(&legacy.token)
            .await
            .unwrap()
            .is_some()
    );
    let rotated = db.pairing.rotate_token(&legacy.device_id).await.unwrap();
    let pending = db
        .pairing
        .prepare_relay_grant(peer(), RelayAccess::Chat)
        .await
        .unwrap();
    let receipt = pending.grant_id();
    let token = pending.device_token().clone();
    let bearer = pending.operator_key().clone();
    let grant = db
        .pairing
        .activate_relay_grant(peer(), &receipt, pending)
        .await
        .unwrap();
    db.pool.close().await;

    let db = Stores::open(dir.path()).await;
    assert_eq!(
        db.pairing
            .relay_grants(peer().host_fingerprint)
            .await
            .unwrap(),
        [grant]
    );
    db.auth.reset_all().await.unwrap();
    assert!(dir.path().join("moltis.toml").is_file());
    db.pool.close().await;
    let db = Stores::open(dir.path()).await;
    db.assert_invalid(bearer.expose_secret(), token.expose_secret())
        .await;
    assert!(db.auth.verify_api_key(&api_key).await.unwrap().is_none());
    assert!(
        db.pairing
            .verify_device_token(&rotated.token)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        sqlx::query("PRAGMA foreign_key_check")
            .fetch_all(&db.pool)
            .await
            .unwrap()
            .is_empty()
    );
}
