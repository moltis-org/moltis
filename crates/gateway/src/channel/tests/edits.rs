use std::sync::Arc;

use {
    moltis_channels::{ChannelRegistry, RegistryOutboundRouter, store::ChannelStore},
    moltis_msteams::MsTeamsPlugin,
    moltis_sessions::metadata::SqliteSessionMetadata,
    serde_json::{Value, json},
    sqlx::SqlitePool,
    tokio::sync::RwLock,
};

use crate::{
    channel::LiveChannelService, channel_store::SqliteChannelStore,
    message_log_store::SqliteMessageLog, services::ChannelService,
};

struct Fixture {
    service: LiveChannelService,
    registry: Arc<ChannelRegistry>,
    teams: Arc<RwLock<MsTeamsPlugin>>,
    store: Arc<SqliteChannelStore>,
    pool: SqlitePool,
    password: String,
    other: String,
}

impl Fixture {
    async fn new() -> anyhow::Result<Self> {
        let pool = SqlitePool::connect("sqlite::memory:").await?;
        SqliteChannelStore::init(&pool).await?;
        SqliteMessageLog::init(&pool).await?;
        SqliteSessionMetadata::init(&pool).await?;
        let store = Arc::new(SqliteChannelStore::new(pool.clone()));
        let teams = Arc::new(RwLock::new(MsTeamsPlugin::new()));
        let mut registry = ChannelRegistry::new();
        registry.register(teams.clone()).await;
        let registry = Arc::new(registry);
        let service = LiveChannelService::new(
            registry.clone(),
            Arc::new(RegistryOutboundRouter::new(registry.clone())),
            store.clone(),
            Arc::new(SqliteMessageLog::new(pool.clone())),
            Arc::new(SqliteSessionMetadata::new(pool.clone())),
        );

        // Teams waits for incoming webhooks, so these accounts need no network access.
        let password = uuid::Uuid::new_v4().to_string();
        let other = uuid::Uuid::new_v4().to_string();
        for (id, secret) in [("target", &password), ("other", &other)] {
            service
                .add(json!({
                    "type": "msteams", "account_id": id,
                    "config": {"app_id": id, "app_password": secret, "otp_self_approval": false}
                }))
                .await?;
            sqlx::query(
                "INSERT INTO message_log (channel_type, account_id, peer_id, chat_id, chat_type, body, created_at)
                 VALUES ('msteams', ?, 'peer', 'peer', 'dm', '', 1)"
            ).bind(id).execute(&pool).await?;
        }
        service
            .sender_approve(json!({
                "type": "msteams", "account_id": "target", "identifier": "peer"
            }))
            .await?;
        Ok(Self {
            service,
            registry,
            teams,
            store,
            pool,
            password,
            other,
        })
    }

    async fn check(&self, app_id: &str, password: &str, enabled: bool) -> anyhow::Result<()> {
        let status = self.service.status().await?;
        let live = status["channels"].as_array().expect("live channels");
        assert_eq!(live.len(), 2, "both accounts must stay live");
        for (id, app, expected, otp) in [
            ("target", app_id, password, enabled),
            ("other", "other", self.other.as_str(), false),
        ] {
            assert_eq!(
                self.registry.resolve_channel_type(id).as_deref(),
                Some("msteams")
            );
            let entry = live
                .iter()
                .find(|row| row["account_id"] == id)
                .expect("live account");
            assert_eq!(entry["status"], "connected");
            assert_eq!(entry["config"]["app_password"], "[REDACTED]");
            assert!(!status.to_string().contains(expected));
            let saved = self
                .store
                .get("msteams", id)
                .await?
                .expect("stored account");
            assert!(saved.config["app_password"] == expected);
            for config in [&entry["config"], &saved.config] {
                assert_eq!(config["app_id"], app);
                assert_eq!(config["otp_self_approval"], otp);
            }
            let senders = self.service.senders_list(json!({"account_id":id})).await?;
            assert_eq!(senders["senders"][0]["allowed"], id == "target");
        }
        Ok(())
    }

    async fn reject_writes(&self) -> anyhow::Result<()> {
        sqlx::query(
            "CREATE TRIGGER reject_edit BEFORE INSERT ON channels
             BEGIN SELECT RAISE(ABORT, 'edit rejected by SQLite'); END",
        )
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

fn edit(app_id: &str, secret: &str) -> Value {
    json!({
        "type": "msteams", "account_id": "target",
        "config": {"app_id": app_id, "app_password": secret, "otp_self_approval": true}
    })
}

#[tokio::test]
async fn rejected_edit_keeps_teams_live_and_isolated() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    let validator = async |id: &str| {
        f.teams
            .read()
            .await
            .jwt_validator(id)
            .expect("live validator")
    };
    let original = validator("target").await;
    let other = validator("other").await;
    let err = f
        .service
        .update(edit("", "[REDACTED]"))
        .await
        .expect_err("empty app ID");
    assert!(err.to_string().contains("Teams app_id is required"));
    f.check("target", &f.password, false).await?;
    assert!(Arc::ptr_eq(&original, &validator("target").await));

    f.service.update(edit("updated", "[REDACTED]")).await?;
    f.check("updated", &f.password, true).await?;
    assert!(!Arc::ptr_eq(&original, &validator("target").await));
    let rotated = uuid::Uuid::new_v4().to_string();
    f.service.update(edit("rotated", &rotated)).await?;
    f.check("rotated", &rotated, true).await?;
    assert!(Arc::ptr_eq(&other, &validator("other").await));
    Ok(())
}

#[tokio::test]
async fn wrong_channel_cannot_hot_update_a_teams_account() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    let mut patch = edit("unrelated", &f.other);
    patch["type"] = json!("whatsapp");
    assert!(f.service.update(patch).await.is_err());
    assert!(f.store.get("whatsapp", "target").await?.is_none());
    f.check("target", &f.password, false).await
}

#[tokio::test]
async fn missing_recovery_config_does_not_interrupt_a_live_account() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    f.store.delete("msteams", "target").await?;
    let original = f.teams.read().await.jwt_validator("target").expect("live");
    let err = f
        .service
        .update(edit("new", &f.password))
        .await
        .expect_err("no saved config");
    assert!(err.to_string().contains("without its saved configuration"));
    let current = f
        .teams
        .read()
        .await
        .jwt_validator("target")
        .expect("still live");
    assert!(Arc::ptr_eq(&original, &current));
    assert!(f.store.get("msteams", "target").await?.is_none());
    Ok(())
}

#[tokio::test]
async fn failed_save_restores_only_previously_live_accounts() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    f.reject_writes().await?;
    let replacement = uuid::Uuid::new_v4().to_string();
    let err = f
        .service
        .update(edit("new", &replacement))
        .await
        .expect_err("save failed");
    assert!(err.to_string().contains("edit rejected by SQLite"));
    assert!(!err.to_string().contains(&replacement));
    f.check("target", &f.password, false).await?;

    f.registry.stop_account("msteams", "target").await?;
    assert!(f.service.update(edit("new", &replacement)).await.is_err());
    assert!(!f.teams.read().await.has_account("target"));
    assert!(f.registry.resolve_channel_type("target").is_none());
    Ok(())
}

#[tokio::test]
async fn failed_restore_reports_both_errors_and_clears_route() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    // The running account predates a damaged row. The replacement is valid
    // but SQLite refuses to save it and the old config cannot be restarted.
    sqlx::query("UPDATE channels SET config = '{}' WHERE account_id = 'target'")
        .execute(&f.pool)
        .await?;
    f.reject_writes().await?;
    let err = f
        .service
        .update(edit("new", &f.password))
        .await
        .expect_err("restore failed");
    let message = err.to_string();
    assert!(message.contains("edit rejected by SQLite"));
    assert!(message.contains("rollback failed"));
    assert!(message.contains("Teams app_id is required"));
    assert!(!message.contains(&f.password));
    assert!(f.registry.resolve_channel_type("target").is_none());
    assert!(!f.teams.read().await.has_account("target"));
    assert!(f.teams.read().await.has_account("other"));
    Ok(())
}
