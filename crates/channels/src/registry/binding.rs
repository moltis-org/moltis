use {moltis_common::secret_serde::SecretJson, serde_json::Value};

use crate::{Result, registry::ChannelRegistry};

/// A running file account can shadow a stale stored row. Its original input
/// stays with this binding until a successful edit or stop drops it.
pub(super) struct AccountBinding {
    pub(super) channel_type: String,
    file_config: Option<SecretJson>,
}

impl ChannelRegistry {
    pub(super) fn remove_binding(&self, channel_type: &str, account_id: &str) {
        let mut index = self
            .account_index
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if index
            .get(account_id)
            .is_some_and(|binding| binding.channel_type == channel_type)
        {
            index.remove(account_id);
        }
    }

    /// Register an account in the index without starting it.
    ///
    /// Used by flows that create accounts outside of `start_account`
    /// (e.g. OIDC two-phase login).
    pub fn index_account(&self, account_id: &str, channel_type: &str) {
        self.bind_account(account_id, channel_type, None);
    }

    /// Resolve account_id → channel_type via the index.
    pub fn resolve_channel_type(&self, account_id: &str) -> Option<String> {
        let index = self.account_index.read().unwrap_or_else(|e| e.into_inner());
        index
            .get(account_id)
            .map(|binding| binding.channel_type.clone())
    }

    pub(super) fn bind_account(
        &self,
        account_id: &str,
        channel_type: &str,
        file_config: Option<SecretJson>,
    ) {
        let mut index = self
            .account_index
            .write()
            .unwrap_or_else(|e| e.into_inner());
        index.insert(account_id.to_owned(), AccountBinding {
            channel_type: channel_type.to_owned(),
            file_config,
        });
    }

    /// Read only under the matching plugin's lifecycle lock. Keep the store
    /// row separate so a failed hot edit can restore exactly what was on disk.
    pub(super) fn file_config(
        &self,
        channel_type: &str,
        account_id: &str,
    ) -> Result<Option<Value>> {
        let index = self.account_index.read().unwrap_or_else(|e| e.into_inner());
        if let Some(binding) = index.get(account_id)
            && binding.channel_type == channel_type
            && let Some(config) = &binding.file_config
        {
            return Ok(Some(config.expose()?));
        }
        Ok(None)
    }
}
