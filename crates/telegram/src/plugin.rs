use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
    time::Instant,
};

use {
    async_trait::async_trait,
    secrecy::ExposeSecret,
    teloxide::prelude::Requester,
    tracing::{info, warn},
};

use moltis_channels::{
    ChannelConfigView, ChannelEventSink, Error as ChannelError, Result as ChannelResult,
    message_log::MessageLog,
    otp::OtpChallengeInfo,
    plugin::{
        ChannelHealthSnapshot, ChannelOtpProvider, ChannelOutbound, ChannelPlugin, ChannelStatus,
        ChannelStreamOutbound,
    },
};

use crate::{
    bot, config::TelegramAccountConfig, outbound::TelegramOutbound, start_check::StartCheck,
    state::AccountStateMap,
};

/// Cache TTL for probe results (30 seconds).
const PROBE_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(30);

/// Telegram channel plugin.
pub struct TelegramPlugin {
    accounts: AccountStateMap,
    outbound: TelegramOutbound,
    message_log: Option<Arc<dyn MessageLog>>,
    event_sink: Option<Arc<dyn ChannelEventSink>>,
    probe_cache: RwLock<HashMap<String, (ChannelHealthSnapshot, Instant)>>,
    start_checks: HashMap<String, Arc<Mutex<StartCheck>>>,
}

impl TelegramPlugin {
    pub fn new() -> Self {
        let accounts: AccountStateMap = Arc::new(RwLock::new(HashMap::new()));
        let outbound = TelegramOutbound {
            accounts: Arc::clone(&accounts),
        };
        Self {
            accounts,
            outbound,
            message_log: None,
            event_sink: None,
            probe_cache: RwLock::new(HashMap::new()),
            start_checks: HashMap::new(),
        }
    }

    fn with_start_check(&self, mut snapshot: ChannelHealthSnapshot) -> ChannelHealthSnapshot {
        // The health probe is cached, but a Start receipt must be visible immediately.
        if snapshot.connected
            && let Some(check) = self.start_checks.get(&snapshot.account_id)
        {
            snapshot.extra = Some(
                check
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .status(Instant::now()),
            );
        }
        snapshot
    }

    pub fn with_message_log(mut self, log: Arc<dyn MessageLog>) -> Self {
        self.message_log = Some(log);
        self
    }

    pub fn with_event_sink(mut self, sink: Arc<dyn ChannelEventSink>) -> Self {
        self.event_sink = Some(sink);
        self
    }

    /// Get a shared reference to the outbound sender (for use outside the plugin).
    pub fn shared_outbound(&self) -> Arc<dyn ChannelOutbound> {
        Arc::new(TelegramOutbound {
            accounts: Arc::clone(&self.accounts),
        })
    }

    /// Get a shared reference to streaming outbound sender.
    pub fn shared_stream_outbound(&self) -> Arc<dyn ChannelStreamOutbound> {
        Arc::new(TelegramOutbound {
            accounts: Arc::clone(&self.accounts),
        })
    }

    /// List all active account IDs.
    pub fn account_ids(&self) -> Vec<String> {
        let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
        accounts.keys().cloned().collect()
    }

    pub fn has_account(&self, account_id: &str) -> bool {
        let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
        accounts.contains_key(account_id)
    }

    /// Get the config for a specific account (serialized to JSON).
    pub async fn account_config(&self, account_id: &str) -> Option<serde_json::Value> {
        let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
        accounts
            .get(account_id)
            .and_then(|s| serde_json::to_value(&s.config).ok())
    }

    /// Update the in-memory config for an account without restarting the
    /// polling loop.  Use for allowlist changes that don't need
    /// re-authentication or bot restart.
    pub async fn update_account_config(
        &self,
        account_id: &str,
        config: serde_json::Value,
    ) -> ChannelResult<()> {
        let tg_config: TelegramAccountConfig = serde_json::from_value(config)?;
        let mut accounts = self.accounts.write().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = accounts.get_mut(account_id) {
            state.config = tg_config;
            Ok(())
        } else {
            Err(ChannelError::unknown_account(account_id))
        }
    }

    /// List pending OTP challenges for a specific account.
    pub fn pending_otp_challenges(&self, account_id: &str) -> Vec<OtpChallengeInfo> {
        let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
        accounts
            .get(account_id)
            .map(|s| {
                let otp = s.otp.lock().unwrap_or_else(|e| e.into_inner());
                otp.list_pending()
            })
            .unwrap_or_default()
    }
}

impl Default for TelegramPlugin {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl ChannelPlugin for TelegramPlugin {
    fn id(&self) -> &str {
        "telegram"
    }

    fn name(&self) -> &str {
        "Telegram"
    }

    async fn start_account(
        &mut self,
        account_id: &str,
        config: serde_json::Value,
    ) -> ChannelResult<()> {
        let tg_config: TelegramAccountConfig = serde_json::from_value(config)?;

        if tg_config.token.expose_secret().is_empty() {
            return Err(ChannelError::invalid_input(
                "telegram bot token is required",
            ));
        }

        // Starting another poller would let two account bindings compete for
        // the same Telegram updates. Updates stop the old binding first.
        {
            let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
            if accounts.contains_key(account_id) {
                return Err(ChannelError::invalid_input(
                    "Telegram account already active. Edit the existing account.",
                ));
            }
            if accounts
                .values()
                .any(|account| account.bot.token() == tg_config.token.expose_secret())
            {
                return Err(ChannelError::invalid_input(
                    "This Telegram bot is already connected to another account.",
                ));
            }
        }

        info!(account_id, "starting telegram account");

        let check = Arc::new(Mutex::new(StartCheck::default()));
        bot::start_polling_with_check(
            account_id.to_string(),
            tg_config,
            Arc::clone(&self.accounts),
            self.message_log.clone(),
            self.event_sink.clone(),
            Some(Arc::clone(&check)),
        )
        .await
        .map_err(|e| ChannelError::unavailable(format!("start telegram polling: {e}")))?;
        self.probe_cache
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .remove(account_id);
        self.start_checks.insert(account_id.to_owned(), check);

        Ok(())
    }

    async fn stop_account(&mut self, account_id: &str) -> ChannelResult<()> {
        self.probe_cache
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .remove(account_id);
        self.start_checks.remove(account_id);
        let cancel = {
            let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
            accounts.get(account_id).map(|s| s.cancel.clone())
        };

        if let Some(cancel) = cancel {
            info!(account_id, "stopping telegram account");
            cancel.cancel();
            let mut accounts = self.accounts.write().unwrap_or_else(|e| e.into_inner());
            accounts.remove(account_id);
        } else {
            warn!(account_id, "telegram account not found");
        }

        Ok(())
    }

    fn outbound(&self) -> Option<&dyn ChannelOutbound> {
        Some(&self.outbound)
    }

    fn status(&self) -> Option<&dyn ChannelStatus> {
        Some(self)
    }

    fn has_account(&self, account_id: &str) -> bool {
        let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
        accounts.contains_key(account_id)
    }

    fn account_ids(&self) -> Vec<String> {
        let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
        accounts.keys().cloned().collect()
    }

    async fn account_config(&self, account_id: &str) -> Option<Box<dyn ChannelConfigView>> {
        let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
        accounts
            .get(account_id)
            .map(|s| Box::new(s.config.clone()) as Box<dyn ChannelConfigView>)
    }

    async fn account_config_json(&self, account_id: &str) -> Option<serde_json::Value> {
        let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
        accounts
            .get(account_id)
            .and_then(|s| serde_json::to_value(crate::config::RedactedConfig(&s.config)).ok())
    }

    async fn update_account_config(
        &self,
        account_id: &str,
        config: serde_json::Value,
    ) -> ChannelResult<()> {
        let tg_config: TelegramAccountConfig = serde_json::from_value(config)?;
        let mut accounts = self.accounts.write().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = accounts.get_mut(account_id) {
            state.config = tg_config;
            Ok(())
        } else {
            Err(ChannelError::unknown_account(account_id))
        }
    }

    fn shared_outbound(&self) -> Arc<dyn ChannelOutbound> {
        Arc::new(TelegramOutbound {
            accounts: Arc::clone(&self.accounts),
        })
    }

    fn shared_stream_outbound(&self) -> Arc<dyn ChannelStreamOutbound> {
        Arc::new(TelegramOutbound {
            accounts: Arc::clone(&self.accounts),
        })
    }

    fn as_otp_provider(&self) -> Option<&dyn ChannelOtpProvider> {
        Some(self)
    }
}

impl ChannelOtpProvider for TelegramPlugin {
    fn pending_otp_challenges(&self, account_id: &str) -> Vec<OtpChallengeInfo> {
        let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
        accounts
            .get(account_id)
            .map(|s| {
                let otp = s.otp.lock().unwrap_or_else(|e| e.into_inner());
                otp.list_pending()
            })
            .unwrap_or_default()
    }
}

#[async_trait]
impl ChannelStatus for TelegramPlugin {
    async fn probe(&self, account_id: &str) -> ChannelResult<ChannelHealthSnapshot> {
        // Return cached result if fresh enough.
        if let Ok(cache) = self.probe_cache.read()
            && let Some((snap, ts)) = cache.get(account_id)
            && ts.elapsed() < PROBE_CACHE_TTL
        {
            return Ok(self.with_start_check(snap.clone()));
        }

        let bot = {
            let accounts = self.accounts.read().unwrap_or_else(|e| e.into_inner());
            accounts.get(account_id).map(|s| s.bot.clone())
        };

        let result = match bot {
            Some(bot) => match bot.get_me().await {
                Ok(me) => ChannelHealthSnapshot {
                    connected: true,
                    account_id: account_id.to_string(),
                    details: Some(format!(
                        "Bot: @{}",
                        me.username.as_deref().unwrap_or("unknown")
                    )),
                    extra: None,
                },
                Err(e) => ChannelHealthSnapshot {
                    connected: false,
                    account_id: account_id.to_string(),
                    details: Some(format!("API error: {e}")),
                    extra: None,
                },
            },
            None => ChannelHealthSnapshot {
                connected: false,
                account_id: account_id.to_string(),
                details: Some("account not started".into()),
                extra: None,
            },
        };

        if let Ok(mut cache) = self.probe_cache.write() {
            cache.insert(account_id.to_string(), (result.clone(), Instant::now()));
        }

        Ok(self.with_start_check(result))
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{otp::OtpState, outbound::TelegramOutbound, state::AccountState},
        moltis_channels::gating::DmPolicy,
        secrecy::{ExposeSecret, Secret},
        tokio_util::sync::CancellationToken,
    };

    /// Build a minimal `AccountState` for unit tests (no network calls).
    fn test_account_state(accounts: &AccountStateMap, cancel: CancellationToken) -> AccountState {
        AccountState {
            bot: teloxide::Bot::new("test:fake_token_for_unit_tests"),
            bot_username: Some("test_bot".into()),
            account_id: "test".into(),
            config: TelegramAccountConfig {
                token: Secret::new("test:fake_token_for_unit_tests".into()),
                ..Default::default()
            },
            outbound: Arc::new(TelegramOutbound {
                accounts: Arc::clone(accounts),
            }),
            cancel,
            message_log: None,
            event_sink: None,
            otp: Mutex::new(OtpState::new(300)),
        }
    }

    #[tokio::test]
    async fn start_check_rejects_duplicate_account_or_bot_before_polling() {
        let mut plugin = TelegramPlugin::new();
        let cancel = CancellationToken::new();
        let account = test_account_state(&plugin.accounts, cancel.clone());
        let same_token = serde_json::json!({"token": account.bot.token()});
        plugin
            .accounts
            .write()
            .unwrap()
            .insert("test".into(), account);
        let other_token = serde_json::json!({"token":"fixture-only"});
        let duplicate_account = plugin.start_account("test", other_token).await.unwrap_err();
        assert!(duplicate_account.to_string().contains("already active"));
        let duplicate_bot = plugin.start_account("other", same_token).await.unwrap_err();
        assert!(duplicate_bot.to_string().contains("already connected"));
        assert_eq!(plugin.account_ids(), ["test"]);
        assert!(!cancel.is_cancelled());
    }

    #[tokio::test]
    async fn start_check_refreshes_cached_probe_and_resets_on_stop() {
        let mut plugin = TelegramPlugin::new();
        let account = test_account_state(&plugin.accounts, CancellationToken::new());
        let crate::otp::OtpInitResult::Created(code) =
            account.otp.lock().unwrap().initiate("42", None, None)
        else {
            panic!("expected a new sender challenge");
        };
        plugin
            .accounts
            .write()
            .unwrap()
            .insert("test".into(), account);
        let check = Arc::new(Mutex::new(StartCheck::default()));
        plugin
            .start_checks
            .insert("test".into(), Arc::clone(&check));
        plugin.probe_cache.write().unwrap().insert(
            "test".into(),
            (
                ChannelHealthSnapshot {
                    connected: true,
                    account_id: "test".into(),
                    details: Some("Bot: @test_bot".into()),
                    extra: None,
                },
                Instant::now(),
            ),
        );
        let before = plugin.probe("test").await.unwrap().extra.unwrap();
        let parameter = before["start_parameter"].as_str().unwrap();
        let message = serde_json::from_value(serde_json::json!({
            "message_id": 1, "date": 1,
            "chat": {"type":"private", "id":42, "first_name":"Fixture"},
            "from": {"is_bot":false, "id":42, "first_name":"Fixture"},
            "text":format!("/start {parameter}"),
        }))
        .unwrap();
        check.lock().unwrap().receive(&message, Instant::now());
        let after = plugin.probe("test").await.unwrap().extra.unwrap();
        assert_eq!(after["received_start"], parameter);
        assert_ne!(after["start_parameter"], parameter);
        // A Start receipt confirms routing without approving the sender.
        let pending = plugin.pending_otp_challenges("test");
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].peer_id, "42");
        assert!(pending[0].code == code);
        assert!(
            plugin.accounts.read().unwrap()["test"]
                .config
                .allowlist
                .is_empty()
        );
        plugin.stop_account("test").await.unwrap();
        assert!(!plugin.start_checks.contains_key("test"));
        let stopped = plugin.probe("test").await.unwrap();
        assert!(!stopped.connected);
        assert!(stopped.extra.is_none());
    }

    #[tokio::test]
    async fn update_account_config_updates_allowlist() {
        let plugin = TelegramPlugin::new();
        let cancel = CancellationToken::new();
        {
            let mut map = plugin.accounts.write().unwrap();
            map.insert("test".into(), test_account_state(&plugin.accounts, cancel));
        }

        // Initially empty allowlist.
        {
            let map = plugin.accounts.read().unwrap();
            assert!(map.get("test").unwrap().config.allowlist.is_empty());
        }

        // Update config with a populated allowlist.
        let new_config = serde_json::json!({
            "token": "test:fake_token_for_unit_tests",
            "dm_policy": "allowlist",
            "allowlist": ["alice", "bob"],
        });
        plugin
            .update_account_config("test", new_config)
            .await
            .unwrap();

        // Verify the change is immediately visible.
        let map = plugin.accounts.read().unwrap();
        let state = map.get("test").unwrap();
        assert_eq!(state.config.dm_policy, DmPolicy::Allowlist);
        assert_eq!(state.config.allowlist, vec!["alice", "bob"]);
    }

    /// Security: `update_account_config` must NOT cancel the polling
    /// CancellationToken.  Cancelling it restarts the bot polling loop with
    /// offset 0, causing Telegram to re-deliver the OTP code message.  The
    /// re-delivered message would pass access control (user is now on the
    /// allowlist) and get forwarded to the LLM.
    #[tokio::test]
    async fn security_update_config_does_not_cancel_polling() {
        let plugin = TelegramPlugin::new();
        let cancel = CancellationToken::new();
        let cancel_witness = cancel.clone();

        {
            let mut map = plugin.accounts.write().unwrap();
            map.insert("test".into(), test_account_state(&plugin.accounts, cancel));
        }

        let new_config = serde_json::json!({
            "token": "test:fake_token_for_unit_tests",
            "allowlist": ["new_user"],
        });
        plugin
            .update_account_config("test", new_config)
            .await
            .unwrap();

        assert!(
            !cancel_witness.is_cancelled(),
            "update_account_config must NOT cancel the polling token — \
             cancelling restarts the bot and causes Telegram to re-deliver messages"
        );
    }

    /// Security: after a hot config update, the access control check must
    /// immediately reflect the new allowlist.  This simulates the exact
    /// sequence that happens during OTP self-approval.
    #[tokio::test]
    async fn security_config_update_immediately_affects_access_control() {
        use {crate::access, moltis_common::types::ChatType};

        let plugin = TelegramPlugin::new();
        let cancel = CancellationToken::new();
        {
            let mut map = plugin.accounts.write().unwrap();
            let mut state = test_account_state(&plugin.accounts, cancel);
            state.config.dm_policy = DmPolicy::Allowlist;
            state.config.allowlist = vec![];
            map.insert("test".into(), state);
        }

        // Before approval: user is denied.
        {
            let map = plugin.accounts.read().unwrap();
            let config = &map.get("test").unwrap().config;
            assert!(
                access::check_access(config, &ChatType::Dm, "12345", Some("alice"), None, false)
                    .is_err()
            );
        }

        // OTP approval adds user to allowlist via update_account_config.
        let new_config = serde_json::json!({
            "token": "test:fake_token_for_unit_tests",
            "dm_policy": "allowlist",
            "allowlist": ["alice"],
        });
        plugin
            .update_account_config("test", new_config)
            .await
            .unwrap();

        // After approval: user is allowed.
        {
            let map = plugin.accounts.read().unwrap();
            let config = &map.get("test").unwrap().config;
            assert!(
                access::check_access(config, &ChatType::Dm, "12345", Some("alice"), None, false)
                    .is_ok(),
                "approved user must pass access control immediately after config update"
            );
        }
    }

    #[tokio::test]
    async fn update_account_config_nonexistent_account_errors() {
        let plugin = TelegramPlugin::new();
        let result = plugin
            .update_account_config("nonexistent", serde_json::json!({"token": "t"}))
            .await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn update_account_config_preserves_otp_state() {
        let plugin = TelegramPlugin::new();
        let cancel = CancellationToken::new();
        {
            let mut map = plugin.accounts.write().unwrap();
            map.insert("test".into(), test_account_state(&plugin.accounts, cancel));
        }

        // Create a pending OTP challenge.
        {
            let map = plugin.accounts.read().unwrap();
            let state = map.get("test").unwrap();
            let mut otp = state.otp.lock().unwrap();
            otp.initiate("12345", Some("alice".into()), None);
        }

        // Update config.
        let new_config = serde_json::json!({
            "token": "test:fake_token_for_unit_tests",
            "allowlist": ["alice"],
        });
        plugin
            .update_account_config("test", new_config)
            .await
            .unwrap();

        // OTP challenge must still be pending (state was not wiped).
        let map = plugin.accounts.read().unwrap();
        let state = map.get("test").unwrap();
        let otp = state.otp.lock().unwrap();
        assert!(
            otp.has_pending("12345"),
            "config update must preserve in-flight OTP challenges"
        );
    }

    #[tokio::test]
    async fn update_account_config_preserves_bot_token() {
        let plugin = TelegramPlugin::new();
        let cancel = CancellationToken::new();
        {
            let mut map = plugin.accounts.write().unwrap();
            map.insert("test".into(), test_account_state(&plugin.accounts, cancel));
        }

        // Update config with a new allowlist but same token.
        let new_config = serde_json::json!({
            "token": "test:fake_token_for_unit_tests",
            "allowlist": ["alice"],
        });
        plugin
            .update_account_config("test", new_config)
            .await
            .unwrap();

        // Bot instance itself is untouched (same object in memory).
        let map = plugin.accounts.read().unwrap();
        let state = map.get("test").unwrap();
        assert_eq!(
            state.config.token.expose_secret(),
            "test:fake_token_for_unit_tests"
        );
    }

    #[test]
    fn descriptor_coherence() {
        use moltis_channels::{ChannelType, InboundMode};
        let plugin = TelegramPlugin::new();
        let desc = ChannelType::Telegram.descriptor();

        assert_eq!(desc.channel_type, ChannelType::Telegram);
        assert_eq!(desc.display_name, "Telegram");
        assert_eq!(desc.capabilities.inbound_mode, InboundMode::Polling);

        // OTP: Telegram implements ChannelOtpProvider
        assert!(desc.capabilities.supports_otp);
        assert!(plugin.as_otp_provider().is_some());

        // Threads: Telegram does NOT implement ChannelThreadContext
        assert!(!desc.capabilities.supports_threads);
        assert!(plugin.thread_context().is_none());
    }
}
