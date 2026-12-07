pub use moltis_auth::*;

/// Validity window for an in-memory setup code (30 minutes).
pub const SETUP_CODE_TTL: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Generate a random 8-character alphanumeric setup code (~48 bits of entropy).
///
/// Uses uppercase + digits only (no ambiguous chars like 0/O, 1/I/L) for easy
/// reading from a terminal.
pub fn generate_setup_code() -> String {
    use rand::RngExt;
    const CHARSET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
    let mut rng = rand::rng();
    (0..8)
        .map(|_| CHARSET[rng.random_range(0..CHARSET.len())] as char)
        .collect()
}

/// Store a newly minted setup code and its creation timestamp in [`GatewayState`].
pub async fn set_setup_code(state: &crate::state::GatewayState, code: String) {
    let mut inner = state.inner.write().await;
    inner.setup_code = Some(secrecy::Secret::new(code));
    inner.setup_code_created_at = Some(std::time::Instant::now());
}

/// Clear any active setup code and its creation timestamp from [`GatewayState`].
pub async fn clear_setup_code(state: &crate::state::GatewayState) {
    let mut inner = state.inner.write().await;
    inner.setup_code = None;
    inner.setup_code_created_at = None;
}

/// Generate and install a startup setup code whenever initial setup is not complete.
///
/// Crucially, this runs whenever `!credential_store.is_setup_complete()`,
/// **including** when `credential_store.is_auth_disabled()` is true (for example,
/// after `POST /api/auth/reset` or `moltis auth reset-password` followed by a
/// gateway restart). Remote requests still hit `SetupRequired` in that state, so
/// startup must mint a fresh setup code rather than leaving `setup_code` unset.
pub async fn ensure_startup_setup_code(
    state: &crate::state::GatewayState,
    credential_store: &CredentialStore,
    e2e_override: Option<String>,
) -> Option<String> {
    if credential_store.is_setup_complete() {
        return None;
    }

    let code = e2e_override
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(generate_setup_code);
    set_setup_code(state, code.clone()).await;
    Some(code)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use {
        super::*,
        crate::{services::GatewayServices, state::GatewayState},
        secrecy::ExposeSecret,
    };

    struct IsolatedConfigDir {
        _dir: tempfile::TempDir,
    }

    impl IsolatedConfigDir {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            moltis_config::set_config_dir(dir.path().to_path_buf());
            moltis_config::set_data_dir(dir.path().to_path_buf());
            Self { _dir: dir }
        }

        fn path(&self) -> &std::path::Path {
            self._dir.path()
        }
    }

    impl Drop for IsolatedConfigDir {
        fn drop(&mut self) {
            moltis_config::clear_config_dir();
            moltis_config::clear_data_dir();
        }
    }

    fn test_password() -> String {
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("pw-{id:016x}-{}", generate_setup_code())
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn startup_mints_setup_code_after_auth_reset_and_restart() {
        let iso = IsolatedConfigDir::new();
        let db_path = iso.path().join("moltis.db");
        let db_url = format!("sqlite:{}?mode=rwc", db_path.display());

        let pool = sqlx::SqlitePool::connect(&db_url).await.unwrap();
        let auth_config = moltis_config::AuthConfig::default();
        let store = CredentialStore::with_config(pool.clone(), &auth_config)
            .await
            .unwrap();
        let password = test_password();
        store.set_initial_password(&password).await.unwrap();
        assert!(store.is_setup_complete());

        // Reset auth (sets setup_complete=false, persists auth_disabled=true).
        store.reset_all().await.unwrap();
        assert!(!store.is_setup_complete());
        assert!(store.is_auth_disabled());
        drop(store);
        pool.close().await;

        // Simulate process restart: reopen DB and create a fresh GatewayState.
        let restarted_pool = sqlx::SqlitePool::connect(&db_url).await.unwrap();
        let restarted_store = CredentialStore::with_config(restarted_pool, &auth_config)
            .await
            .unwrap();
        assert!(!restarted_store.is_setup_complete());
        assert!(restarted_store.is_auth_disabled());

        let restarted_state = GatewayState::new(resolve_auth(None, None), GatewayServices::noop());
        let displayed = ensure_startup_setup_code(&restarted_state, &restarted_store, None).await;
        let code = displayed.expect("restart after auth reset must mint a fresh setup code");
        assert_eq!(code.len(), 8);

        let inner = restarted_state.inner.read().await;
        assert_eq!(
            inner
                .setup_code
                .as_ref()
                .map(|s| s.expose_secret().as_str()),
            Some(code.as_str())
        );
        assert!(inner.setup_code_created_at.is_some());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn startup_skips_setup_code_when_setup_is_complete() {
        let _iso = IsolatedConfigDir::new();
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let store = CredentialStore::with_config(pool, &moltis_config::AuthConfig::default())
            .await
            .unwrap();
        let password = test_password();
        store.set_initial_password(&password).await.unwrap();

        let state = GatewayState::new(resolve_auth(None, None), GatewayServices::noop());
        let displayed =
            ensure_startup_setup_code(&state, &store, Some("OVERRIDE".to_string())).await;
        assert!(displayed.is_none());
        assert!(state.inner.read().await.setup_code.is_none());
    }

    #[tokio::test]
    #[serial_test::serial]
    async fn startup_ignores_blank_e2e_override() {
        let _iso = IsolatedConfigDir::new();
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await.unwrap();
        let store = CredentialStore::with_config(pool, &moltis_config::AuthConfig::default())
            .await
            .unwrap();
        let state = GatewayState::new(resolve_auth(None, None), GatewayServices::noop());

        let displayed = ensure_startup_setup_code(&state, &store, Some("   ".to_string())).await;
        let code = displayed.expect("blank override should fall back to generated setup code");
        assert_eq!(code.len(), 8);
    }
}
