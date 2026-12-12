use std::sync::Arc;

use {
    moltis_channels::{
        ChannelRegistry, RegistryOutboundRouter, registry::StartupConfig, store::ChannelStore,
    },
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
    async fn start_from_file(&self) -> anyhow::Result<()> {
        self.registry.stop_account("msteams", "target").await?;
        self.store.delete("msteams", "target").await?;
        let config: moltis_config::MoltisConfig = toml::from_str(&format!(
            r#"[channels.msteams.target]
app_id = "file"
app_password = "{}"
otp_self_approval = false
allowlist = ["peer"]
"#,
            self.password
        ))
        .map_err(|_| anyhow::anyhow!("invalid Teams fixture"))?;
        for (kind, accounts) in config.channels.all_channel_configs() {
            for (id, value) in accounts {
                self.registry
                    .start_account_from(kind, id, StartupConfig::File(value.clone()))
                    .await?;
            }
        }
        assert!(self.store.get("msteams", "target").await?.is_none());
        Ok(())
    }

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
async fn file_account_rejects_invalid_credentials_and_recovers_from_failed_save()
-> anyhow::Result<()> {
    let f = Fixture::new().await?;
    f.start_from_file().await?;
    let original = f.teams.read().await.jwt_validator("target").expect("live");
    let other = f.teams.read().await.jwt_validator("other").expect("live");
    let err = f
        .service
        .update(edit("bad", ""))
        .await
        .expect_err("empty password");
    assert!(err.to_string().contains("Teams app_password is required"));
    assert!(!err.to_string().contains(&f.password));
    assert!(Arc::ptr_eq(
        &original,
        &f.teams.read().await.jwt_validator("target").expect("live")
    ));

    f.reject_writes().await?;
    let replacement = uuid::Uuid::new_v4().to_string();
    let err = f
        .service
        .update(edit("new", &replacement))
        .await
        .expect_err("write rejected");
    assert!(err.to_string().contains("edit rejected by SQLite"));
    assert!(!err.to_string().contains(&replacement));
    assert!(!err.to_string().contains(&f.password));
    assert!(f.store.get("msteams", "target").await?.is_none());
    let status = f.service.status().await?;
    assert!(!status.to_string().contains(&f.password));
    let live = status["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .find(|entry| entry["account_id"] == "target")
        .expect("restored Teams account");
    assert_eq!(live["config"]["app_id"], "file");
    assert_eq!(live["config"]["app_password"], "[REDACTED]");
    assert_eq!(live["config"]["otp_self_approval"], false);
    let senders = f
        .service
        .senders_list(json!({"account_id":"target"}))
        .await?;
    assert_eq!(senders["senders"][0]["allowed"], true);

    sqlx::query("DROP TRIGGER reject_edit")
        .execute(&f.pool)
        .await?;
    f.service.update(edit("updated", "[REDACTED]")).await?;
    f.check("updated", &f.password, true).await?;
    f.service.update(edit("rotated", &replacement)).await?;
    f.service.update(edit("final", "[REDACTED]")).await?;
    f.check("final", &replacement, true).await?;
    assert!(Arc::ptr_eq(
        &other,
        &f.teams.read().await.jwt_validator("other").expect("live")
    ));
    Ok(())
}

#[tokio::test]
async fn file_account_can_rotate_credentials_on_first_edit() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    f.start_from_file().await?;
    let replacement = uuid::Uuid::new_v4().to_string();
    f.service.update(edit("rotated", &replacement)).await?;
    f.check("rotated", &replacement, true).await
}

#[tokio::test]
async fn removing_file_account_drops_its_credentials_and_sender_access() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    f.start_from_file().await?;
    let replacement = uuid::Uuid::new_v4().to_string();
    assert!(
        f.service
            .add(edit("duplicate", &replacement))
            .await
            .is_err()
    );
    assert!(f.store.get("msteams", "target").await?.is_none());
    f.service
        .remove(json!({"type":"msteams", "account_id":"target"}))
        .await?;
    assert!(f.registry.resolve_channel_type("target").is_none());
    assert!(
        f.service
            .sender_approve(json!({
                "type":"msteams", "account_id":"target", "identifier":"peer"
            }))
            .await
            .is_err()
    );
    assert!(f.store.get("msteams", "target").await?.is_none());
    f.service.add(edit("fresh", &replacement)).await?;
    let saved = f
        .store
        .get("msteams", "target")
        .await?
        .expect("new account");
    assert!(saved.config["app_password"] == replacement);
    let senders = f
        .service
        .senders_list(json!({"account_id":"target"}))
        .await?;
    assert_eq!(senders["senders"][0]["allowed"], false);
    Ok(())
}

#[tokio::test]
async fn file_account_wins_over_stale_storage_until_first_successful_sender_edit()
-> anyhow::Result<()> {
    let f = Fixture::new().await?;
    let mut stale = f
        .store
        .get("msteams", "target")
        .await?
        .expect("original row");
    let old_password = uuid::Uuid::new_v4().to_string();
    stale.config["app_password"] = json!(old_password);
    stale.config["otp_self_approval"] = json!(true);
    f.start_from_file().await?;
    f.store.upsert(stale).await?;
    f.reject_writes().await?;
    let deny = || {
        f.service
            .sender_deny(json!({"type":"msteams", "account_id":"target", "identifier":"peer"}))
    };
    assert!(deny().await.is_err());
    let saved = f.store.get("msteams", "target").await?.expect("unchanged");
    assert!(saved.config["app_password"] == old_password);
    let senders = f
        .service
        .senders_list(json!({"account_id":"target"}))
        .await?;
    assert_eq!(senders["senders"][0]["allowed"], true);
    sqlx::query("DROP TRIGGER reject_edit")
        .execute(&f.pool)
        .await?;
    deny().await?;
    let saved = f.store.get("msteams", "target").await?.expect("edited");
    assert!(saved.config["app_password"] == f.password);
    assert_eq!(saved.config["app_id"], "file");
    assert_eq!(saved.config["otp_self_approval"], false);
    f.service.update(edit("updated", "[REDACTED]")).await?;
    let senders = f
        .service
        .senders_list(json!({"account_id":"target"}))
        .await?;
    assert_eq!(senders["senders"][0]["allowed"], false);
    Ok(())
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
async fn failed_sender_writes_preserve_live_access_and_credentials() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    f.reject_writes().await?;
    let denied = f
        .service
        .sender_deny(json!({
            "type": "msteams", "account_id": "target", "identifier": "peer"
        }))
        .await;
    let approved = f
        .service
        .sender_approve(json!({
            "type": "msteams", "account_id": "other", "identifier": "peer",
            "role": "operator", "peer_id": "peer"
        }))
        .await;
    f.check("target", &f.password, false).await?;
    for result in [denied, approved] {
        let err = result.expect_err("refused write");
        assert!(err.to_string().contains("edit rejected by SQLite"));
    }
    Ok(())
}

#[tokio::test]
async fn failed_add_leaves_no_live_or_stored_account() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    f.reject_writes().await?;
    let result = f
        .service
        .add(json!({
            "type": "msteams", "account_id": "unsaved",
            "config": {"app_id": "unsaved", "app_password": f.password}
        }))
        .await;
    assert!(result.is_err());
    assert!(f.registry.resolve_channel_type("unsaved").is_none());
    assert!(!f.teams.read().await.has_account("unsaved"));
    assert!(f.store.get("msteams", "unsaved").await?.is_none());
    f.check("target", &f.password, false).await
}

#[tokio::test]
async fn duplicate_add_cannot_replace_a_saved_password() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    let result = f
        .service
        .add(json!({
            "type": "msteams", "account_id": "target",
            "config": {"app_id": "replacement", "app_password": f.other}
        }))
        .await;
    assert!(result.is_err());
    f.check("target", &f.password, false).await
}

#[tokio::test]
async fn offline_sender_edit_preserves_credentials_without_starting_the_account()
-> anyhow::Result<()> {
    let f = Fixture::new().await?;
    f.registry.stop_account("msteams", "target").await?;
    f.service
        .sender_deny(json!({
            "type": "msteams", "account_id": "target", "identifier": "peer"
        }))
        .await?;
    let saved = f.store.get("msteams", "target").await?.expect("stored");
    assert!(saved.config["app_password"] == f.password);
    assert_eq!(saved.config["allowlist"], json!([]));
    assert!(!f.teams.read().await.has_account("target"));
    Ok(())
}

#[tokio::test]
async fn failed_delete_does_not_report_removal_of_stored_credentials() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    sqlx::query(
        "CREATE TRIGGER reject_delete BEFORE DELETE ON channels
         BEGIN SELECT RAISE(ABORT, 'delete refused by SQLite'); END",
    )
    .execute(&f.pool)
    .await?;
    let result = f
        .service
        .remove(json!({"type":"msteams","account_id":"target"}))
        .await;
    let err = result.expect_err("delete failed");
    assert!(
        err.to_string()
            .contains("saved configuration could not be removed")
    );
    assert!(!err.to_string().contains(&f.password));
    assert!(f.store.get("msteams", "target").await?.is_some());
    assert!(f.teams.read().await.has_account("other"));
    sqlx::query("DROP TRIGGER reject_delete")
        .execute(&f.pool)
        .await?;
    f.service
        .remove(json!({"type":"msteams","account_id":"target"}))
        .await?;
    assert!(f.store.get("msteams", "target").await?.is_none());
    Ok(())
}

#[tokio::test]
async fn sender_change_during_rotation_preserves_both_updates() -> anyhow::Result<()> {
    let f = Fixture::new().await?;
    let replacement = uuid::Uuid::new_v4().to_string();
    let (update, denial) = tokio::join!(
        f.service.update(edit("rotated", &replacement)),
        f.service
            .sender_deny(json!({"type":"msteams","account_id":"target","identifier":"peer"}))
    );
    update?;
    denial?;
    let saved = f.store.get("msteams", "target").await?.expect("stored");
    assert!(saved.config["app_password"] == replacement);
    assert_eq!(saved.config["allowlist"], json!([]));
    let live = f
        .service
        .senders_list(json!({"account_id":"target"}))
        .await?;
    assert_eq!(live["senders"][0]["allowed"], false);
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
