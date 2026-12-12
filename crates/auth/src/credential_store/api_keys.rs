use secrecy::{ExposeSecret, Secret};

use crate::{
    Result,
    credential_store::{
        ApiKeyEntry, ApiKeyVerification, CredentialStore,
        util::{generate_token, hmac_sha256_hex, sha256_hex},
    },
};

/// A freshly generated credential that is unusable until its transaction commits.
pub struct PendingApiKey(Secret<String>);

impl PendingApiKey {
    #[must_use]
    pub fn generate() -> Self {
        Self(Secret::new(format!("mk_{}", generate_token())))
    }

    pub fn secret(&self) -> &Secret<String> {
        &self.0
    }

    /// Store only the salted verifier, alongside any records owned by the caller.
    pub async fn insert(
        self,
        connection: &mut sqlx::SqliteConnection,
        label: &str,
        scopes: Option<&[String]>,
    ) -> Result<i64> {
        let raw_key = self.0.expose_secret();
        let prefix = &raw_key[..raw_key.len().min(11)];
        let salt = generate_token();
        let hash = hmac_sha256_hex(raw_key, &salt);

        let scopes_json = scopes
            .filter(|s| !s.is_empty())
            .map(serde_json::to_string)
            .transpose()?;

        let result = sqlx::query(
            "INSERT INTO api_keys (label, key_hash, key_prefix, scopes, key_salt) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(label)
        .bind(&hash)
        .bind(prefix)
        .bind(&scopes_json)
        .bind(&salt)
        .execute(connection)
        .await?;
        Ok(result.last_insert_rowid())
    }
}

impl CredentialStore {
    /// Generate a new API key with optional scopes. Returns (id, raw_key).
    pub async fn create_api_key(
        &self,
        label: &str,
        scopes: Option<&[String]>,
    ) -> Result<(i64, String)> {
        let key = PendingApiKey::generate();
        let raw = key.secret().expose_secret().clone();
        let id = key
            .insert(&mut *self.pool.acquire().await?, label, scopes)
            .await?;
        Ok((id, raw))
    }

    /// List all API keys (active only, not revoked).
    pub async fn list_api_keys(&self) -> Result<Vec<ApiKeyEntry>> {
        let rows: Vec<(i64, String, String, String, Option<String>)> = sqlx::query_as(
            "SELECT id, label, key_prefix, strftime('%Y-%m-%dT%H:%M:%SZ', created_at), scopes FROM api_keys WHERE revoked_at IS NULL ORDER BY created_at DESC",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(id, label, key_prefix, created_at, scopes_json)| {
                let scopes = scopes_json
                    .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                    .filter(|v| !v.is_empty());
                ApiKeyEntry {
                    id,
                    label,
                    key_prefix,
                    created_at,
                    scopes,
                }
            })
            .collect())
    }

    /// Revoke an API key by id.
    pub async fn revoke_api_key(&self, key_id: i64) -> Result<()> {
        sqlx::query(
            "UPDATE api_keys SET revoked_at = datetime('now') WHERE id = ? AND revoked_at IS NULL",
        )
        .bind(key_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Verify a raw API key. Returns `Some(ApiKeyVerification)` if valid,
    /// `None` if invalid or revoked.
    ///
    /// Supports both salted (HMAC-SHA256) and legacy unsalted (SHA-256) keys.
    pub async fn verify_api_key(&self, raw_key: &str) -> Result<Option<ApiKeyVerification>> {
        let rows: Vec<(i64, String, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT id, key_hash, scopes, key_salt FROM api_keys WHERE revoked_at IS NULL",
        )
        .fetch_all(&self.pool)
        .await?;

        for (key_id, stored_hash, scopes_json, salt) in rows {
            let matches = if let Some(ref s) = salt {
                hmac_sha256_hex(raw_key, s) == stored_hash
            } else {
                sha256_hex(raw_key) == stored_hash
            };
            if matches {
                let scopes = scopes_json
                    .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
                    .unwrap_or_default();
                return Ok(Some(ApiKeyVerification { key_id, scopes }));
            }
        }
        Ok(None)
    }
}
