//! Bot Framework JWT token validation.
//!
//! Validates Bearer tokens sent by the Teams Bot Connector using JWKS
//! (JSON Web Key Sets) from Microsoft's well-known endpoints. Supports both
//! the Bot Framework issuer and the Entra (Azure AD) issuer.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use {
    jsonwebtoken::{
        Algorithm, DecodingKey, Validation,
        jwk::{AlgorithmParameters, JwkSet},
    },
    tracing::{debug, warn},
};

use crate::config::DEFAULT_TENANT;

/// Bot Framework JWKS endpoint.
const BOT_FRAMEWORK_JWKS_URL: &str = "https://login.botframework.com/v1/.well-known/keys";

/// Entra (Azure AD) common JWKS endpoint.
const ENTRA_JWKS_URL: &str = "https://login.microsoftonline.com/common/discovery/v2.0/keys";

/// Bot Framework token issuer.
const BOT_FRAMEWORK_ISSUER: &str = "https://api.botframework.com";

/// How long to cache JWKS before re-fetching.
const JWKS_CACHE_TTL: Duration = Duration::from_secs(300);

/// Cached JWKS key set with TTL.
struct CachedJwks {
    keys: JwkSet,
    fetched_at: Instant,
}

impl CachedJwks {
    fn is_fresh(&self) -> bool {
        self.fetched_at.elapsed() < JWKS_CACHE_TTL
    }
}

/// Validates Bot Framework JWT tokens from the `Authorization` header.
pub struct BotFrameworkJwtValidator {
    app_id: String,
    tenant_id: Option<String>,
    http: reqwest::Client,
    bot_framework_jwks: Arc<tokio::sync::RwLock<Option<CachedJwks>>>,
    entra_jwks: Arc<tokio::sync::RwLock<Option<CachedJwks>>>,
}

impl BotFrameworkJwtValidator {
    pub fn new(app_id: String, tenant_id: Option<String>, http: reqwest::Client) -> Self {
        Self {
            app_id,
            tenant_id,
            http,
            bot_framework_jwks: Arc::new(tokio::sync::RwLock::new(None)),
            entra_jwks: Arc::new(tokio::sync::RwLock::new(None)),
        }
    }

    /// Return the configured single-tenant Azure AD tenant ID, if any.
    pub fn tenant_id(&self) -> Option<&str> {
        self.effective_tenant()
    }

    /// Validate a JWT from the `Authorization: Bearer <token>` header.
    ///
    /// Returns `true` if the token is valid (signature, audience, issuer,
    /// expiry all check out).
    pub async fn validate(&self, auth_header: &str) -> bool {
        let token = match auth_header.strip_prefix("Bearer ") {
            Some(t) => t.trim(),
            None => {
                debug!("Teams JWT: missing Bearer prefix");
                return false;
            },
        };

        if token.is_empty() {
            debug!("Teams JWT: empty token");
            return false;
        }

        // Decode header to find the key ID.
        let header = match jsonwebtoken::decode_header(token) {
            Ok(h) => h,
            Err(e) => {
                debug!("Teams JWT: invalid header: {e}");
                return false;
            },
        };

        let kid = match header.kid.as_deref() {
            Some(k) => k,
            None => {
                debug!("Teams JWT: no kid in header");
                return false;
            },
        };

        // Try Bot Framework issuer first.
        if let Some(result) = self
            .try_validate_with_jwks(
                token,
                kid,
                BOT_FRAMEWORK_JWKS_URL,
                &self.bot_framework_jwks,
                &[BOT_FRAMEWORK_ISSUER],
            )
            .await
        {
            return result;
        }

        // Try Entra issuer (tenant-specific JWKS when configured, accepting
        // both v1 and v2 Entra token issuers).
        let entra_jwks_url = self.entra_jwks_url();
        let entra_issuers = self.entra_issuers();
        let entra_issuer_refs: Vec<&str> = entra_issuers.iter().map(String::as_str).collect();
        if let Some(result) = self
            .try_validate_with_jwks(
                token,
                kid,
                &entra_jwks_url,
                &self.entra_jwks,
                &entra_issuer_refs,
            )
            .await
        {
            return result;
        }

        debug!("Teams JWT: kid '{kid}' not found in any JWKS");
        false
    }

    async fn try_validate_with_jwks(
        &self,
        token: &str,
        kid: &str,
        jwks_url: &str,
        cache: &Arc<tokio::sync::RwLock<Option<CachedJwks>>>,
        expected_issuers: &[&str],
    ) -> Option<bool> {
        let jwks = self.get_or_fetch_jwks(jwks_url, cache).await?;

        let jwk = jwks
            .keys
            .iter()
            .find(|k| k.common.key_id.as_deref() == Some(kid))?;

        let decoding_key = match &jwk.algorithm {
            AlgorithmParameters::RSA(rsa) => {
                DecodingKey::from_rsa_components(&rsa.n, &rsa.e).ok()?
            },
            _ => {
                debug!("Teams JWT: unsupported algorithm for kid '{kid}'");
                return Some(false);
            },
        };

        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[&self.app_id]);
        validation.set_issuer(expected_issuers);
        validation.validate_exp = true;

        match jsonwebtoken::decode::<serde_json::Value>(token, &decoding_key, &validation) {
            Ok(_) => Some(true),
            Err(e) => {
                debug!("Teams JWT: validation failed with issuers {expected_issuers:?}: {e}");
                Some(false)
            },
        }
    }

    async fn get_or_fetch_jwks(
        &self,
        url: &str,
        cache: &Arc<tokio::sync::RwLock<Option<CachedJwks>>>,
    ) -> Option<Arc<JwkSet>> {
        // Check cache.
        {
            let guard = cache.read().await;
            if let Some(cached) = guard.as_ref()
                && cached.is_fresh()
            {
                return Some(Arc::new(cached.keys.clone()));
            }
        }

        // Fetch new JWKS. On failure, fall back to stale cache if available
        // so that a transient outage doesn't reject all legitimate requests.
        let jwks = match self.fetch_jwks(url).await {
            Ok(keys) => keys,
            Err(e) => {
                let guard = cache.read().await;
                if let Some(stale) = guard.as_ref() {
                    warn!("Teams JWT: JWKS refresh failed, using stale cache: {e}");
                    return Some(Arc::new(stale.keys.clone()));
                }
                warn!("Teams JWT: failed to fetch JWKS from {url} (no cache): {e}");
                return None;
            },
        };

        let result = Arc::new(jwks.clone());

        // Update cache.
        let mut guard = cache.write().await;
        *guard = Some(CachedJwks {
            keys: jwks,
            fetched_at: Instant::now(),
        });

        Some(result)
    }

    async fn fetch_jwks(&self, url: &str) -> anyhow::Result<JwkSet> {
        let resp = self
            .http
            .get(url)
            .timeout(Duration::from_secs(10))
            .send()
            .await?;

        if !resp.status().is_success() {
            anyhow::bail!("JWKS fetch returned {}", resp.status());
        }

        let jwks: JwkSet = resp.json().await?;
        Ok(jwks)
    }

    fn effective_tenant(&self) -> Option<&str> {
        self.tenant_id
            .as_deref()
            .map(str::trim)
            .filter(|tid| !tid.is_empty() && !tid.eq_ignore_ascii_case(DEFAULT_TENANT))
    }

    fn entra_jwks_url(&self) -> String {
        match self.effective_tenant() {
            Some(tid) => format!(
                "https://login.microsoftonline.com/{}/discovery/v2.0/keys",
                urlencoding::encode(tid),
            ),
            None => ENTRA_JWKS_URL.to_string(),
        }
    }

    fn entra_issuer(&self) -> String {
        match self.effective_tenant() {
            Some(tid) => format!("https://sts.windows.net/{tid}/"),
            None => format!("https://sts.windows.net/{DEFAULT_TENANT}/"),
        }
    }

    fn entra_issuers(&self) -> Vec<String> {
        let tid = self.effective_tenant().unwrap_or(DEFAULT_TENANT);
        vec![
            self.entra_issuer(),
            format!("https://login.microsoftonline.com/{tid}/v2.0"),
        ]
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use {
        super::*,
        base64::{Engine as _, engine::general_purpose::STANDARD},
        jsonwebtoken::{EncodingKey, Header, jwk::Jwk},
    };

    // Ephemeral 2048-bit RSA PKCS#1 DER test-only fixtures (not used outside unit tests).
    const TEST_ENTRA_RSA_DER_B64: &str = concat!(
        "MIIEogIBAAKCAQEA5vs7SNJDoUBKV54c3iFRNW19vhTqDPfO5ili/46aEIDFs2zTDKbdVyokQs6m",
        "5BJ2zJeFJzUOKGkdHGqd4wKFXxzB6XT74fBLJUpX+tdC3Nw7g+LfYeJ1h4e1FIVBQHKobZ1mtwbX",
        "j742JwCz4JiKs/bub6x1wiKrzYpYym2VweP15l2MXuZaWFyQUmAdF4RitO5iGMHBzkDGyyIJP7/6",
        "32oGyDnuoS7fnPes9FI51N1C09OPu7/mB0Pw+sINcJyPEmrSq3QkQEtGWNctoI4vUuKRo2ulZfHX",
        "zgreBT+DNy+/x4L6MFaAl3NdnfxzbCjBiniUTCUXn/vEgji+ciCrWQIDAQABAoIBAAR+t1/CisMi",
        "tIepuatXd+R7p96o+siLkoTPYaAyStx/GwnTuHQ2s5hAh1HfAmeuFc6DtNlHWqoN6J1+1CmAqS6J",
        "iVsFFilGkznLrXRh18jjRsu5YKo/nVSovw0CDlvmF1HBxkfRy+Rd2eEurfF1Gn7n02pML4L6iIAg",
        "nPt8gDV0lCOpuRFfDahlTGdb3n6R7VynbeLsmpeUgVlF4/Tk78F45bCJN+lBUFlB/qhzHJKmVPB7",
        "oCbFFFYw0DvHy1KExoA0f1yZH7A2bIi96PP8T/eTz+YlLW5dsn3UJtx+oVhOeqyabGne+PSnHgrE",
        "jQSNVR53AqKUfR1XPwauniAdTUECgYEA9HtaNGj8RSSVBqM35lBFiZVcre77mq+mYCsjYaKlHMfB",
        "MVcRgbJHnbvHKWLUoBFZK+Rq9wChU3kl3FkOB7E2U6kYaPVnAQ/LxG2L3sLIWEQbhCfd478267vP",
        "jP9tAMRkxAf4p0Vjli4bzMrJmPFHjVtNPEqkCVQvaHSe0wCRVBkCgYEA8d0Ne+v0Q4ekJmtIQlUM",
        "bfhLRCNAnfZQJZWVlEMGnUbGLrPxT9vDogM+blpP9MpVrdevU0agmJKnZFNqL2Kx4GLslOXm8TEH",
        "DELFfE0lq7kjI98/qLPTqkDSRiEMH/SFliO7mTzq+Lz6yqHAW40AB/CeEDQP4guYGOzHZcOe+UEC",
        "gYAzP7BXEDLho5uBurE7HFSXVLIK2+/uKyfrPN+71cZa1BzRZPkMgPy2Oeiz6j28GCbjJoytnnoy",
        "71BacmiYgDNtMiMlzVt8Q31pfbU2SwqIRi6mc1z2It02aTZGzjxhTsn4tdsP5WHM13mIYnIEF3/y",
        "R9NW8iaUtgsCEIBCpvnP8QKBgG+/eqNu+YTZ/vXhS5maQgvtVJk+0HQrggxbeKjv7vZr5NVfPndv",
        "Soxog0fpYlfvxHZ12QPY9gqId97ay4zpRNYv3q9NKc72oBMCJsyvuGAHQj0owPjpXTqkiILucfOx",
        "vqcIC31ZsBcM+bL12TJzizgf7GgAJfaC9NtPSzGxmJoBAoGAKZuYHjth7YW054Whdy2QFLXWPoJT",
        "ss/uN8gd1VUnJFb6rLA8Sr6OHPYCz8AJDTJFktOTpwYdPjQlODG9qeRyiz+GipOuurNvw9K74Gpb",
        "Jr35fFcWSp2gwmzdWYLkl1ypeG/UgT231b6OszZvuvGdeRMpCnK+Y635YAj6+AkA9dU=",
    );

    const TEST_BOT_FRAMEWORK_RSA_DER_B64: &str = concat!(
        "MIIEogIBAAKCAQEAiP6bdx6r+NKYhzuQbPO1EcURrkh94RjnrExoS4D/0NO53nhLucZcMFPc0kMm",
        "r9b9lVZCsokRmltFlvfjVq8Kus0lVp3AoLesIS58CR82UckJN4jPFQYFM3e1Vtb//p0ARVy3sUc0",
        "zOSAQxAtTldV06kJLI0vjJ9//cm89GYOtVQt/r7ozMJ6sfHE7EhmxJvkCaSJftNP+1MDLsMTYlrP",
        "X4IrvIDWmtuYwF9siKv6H4NrexveePW79e2kjL1Dz1iKUArFZXWMPzOJJ7Z5OU1skFI1qxFyuaUD",
        "gKi2cnKj6Ye6ZQyO2f7Yil4NI7HkLxsiqZW//0duqjQQx5QCSxWsrwIDAQABAoIBABr8fMeUZTAY",
        "3C8XjrXHtE2R0o/Qe+uRqmGIk6r7+Gi8rIqki9ZGuvZSLtfEnqRY5485dN4SnkMX47d/kWsMBEMU",
        "ElzjqoR+agwHSivJ2Dt4LLah3pk3nGKtHC3FIJyZdOo0/4KOkloiURnk3+fk0GVnkQUTsuAys1Xd",
        "HbnPOOqDJtULniCtG8yGiG/t6AVw+jlZr7TfEX9yidDRazGjMX1y/Etmvrbc/twuT0VRAKpL+i4y",
        "NvUaBqk6mMUQtmR91l9km+4wp3xd2nBhQhN77TQEF+waMA5dr2nsRUCz3EHSfOMR3D4c8+QBR2nQ",
        "4r8g/0VlwJobv+M0Bmk1RhaqshECgYEAwIcfia4blzRCPa+GBAQlGoyfheW6OZQZqISYPRzUY3RA",
        "zWptj+O8rzuWWBtsc8CP6DdZfIMCCoWA2Fz8PpfUzek7K77yBgZsI8JacP5fusIg1fszFzTWQWjW",
        "hJp/5vntefiKJpB/YQV0yUCDQZhPfAnUxx4oSICKpL5cOxv4kosCgYEAtiicz2OYPrbeG9TEIblE",
        "EdH4qLpRKIRpmCYyXzvC4SOFtM9COvvlQNMrIM7N5tX+zmAv5f/tMZe98Lgm9Ik/YtOn6i6xGWBz",
        "gD2WXJw2YE6VZTxCiI+FUFGSM31sgyioRuWnQ66lEE6YNp6bAzLR3pNH0DtCkJbOO78PvHosRu0C",
        "gYAhKeVz2Orlw9m5OHf0TyZ5CUodTXIjovA8iAKVXFb1frv+5ltTEt6YrMH8EVVAJyZi0M34VbTP",
        "TSnhmzrUKWE9yvQnV+/mu8p66mqb1iV1TSVM1sV5NN/HSqDRHK/1gI24mehqNi/K7Z6tYBB8BxmB",
        "+0uMtRQpUQMQ172ZbPsHewKBgByW9zWdnhGJxgZ8OGRKnaJmYC6rP32qeqBErnc/+/A2ERA1z2FO",
        "k8a+3fACRVLLl3hwpFPm/SVheZBEdui+edJbAenBdk5TUw13nRff9LDc5JnFAXRJglT+2IF4WAWl",
        "5fNqq/v1dza9/ynjbtTrrwDOAOFvy5zB7pB2BlRAoJ5pAoGAJ228PF/nJekEyBAwSRWQAXidBa4I",
        "NcNyo6N1rdLynwkBXj/l06s0EmC8YUG25aDfwJjv4gDapVYh4NubqN9OMNOmTYTrGHffArWnDNxq",
        "YNb89IUHzMR9+X1jknw8GiMhxEpPfYWp8M7zNHWlO6/EIsp61SIpiWkcFIRTXAamaf8=",
    );

    const TEST_APP_ID: &str = "test-app-id";
    const TEST_TENANT_ID: &str = "11111111-2222-3333-4444-555555555555";
    const ENTRA_KID: &str = "entra-test-key";
    const BOT_FRAMEWORK_KID: &str = "bf-test-key";

    struct TestKeyPair {
        kid: &'static str,
        encoding_key: EncodingKey,
        jwk: Jwk,
    }

    impl TestKeyPair {
        fn from_der_b64(kid: &'static str, der_b64: &str) -> Self {
            let der = STANDARD.decode(der_b64).unwrap();
            let encoding_key = EncodingKey::from_rsa_der(&der);
            let mut jwk = Jwk::from_encoding_key(&encoding_key, Algorithm::RS256).unwrap();
            jwk.common.key_id = Some(kid.to_string());
            Self {
                kid,
                encoding_key,
                jwk,
            }
        }

        fn sign(&self, kid: Option<&str>, iss: &str, aud: &str, exp: u64) -> String {
            let mut header = Header::new(Algorithm::RS256);
            header.kid = kid.map(str::to_string);
            let claims = serde_json::json!({
                "iss": iss,
                "aud": aud,
                "exp": exp,
            });
            jsonwebtoken::encode(&header, &claims, &self.encoding_key).unwrap()
        }
    }

    fn test_keys() -> (TestKeyPair, TestKeyPair) {
        (
            TestKeyPair::from_der_b64(BOT_FRAMEWORK_KID, TEST_BOT_FRAMEWORK_RSA_DER_B64),
            TestKeyPair::from_der_b64(ENTRA_KID, TEST_ENTRA_RSA_DER_B64),
        )
    }

    async fn validator_with_cached_jwks(
        app_id: &str,
        tenant_id: Option<&str>,
        bf_keys: Vec<Jwk>,
        entra_keys: Vec<Jwk>,
    ) -> BotFrameworkJwtValidator {
        let validator = BotFrameworkJwtValidator::new(
            app_id.to_string(),
            tenant_id.map(str::to_string),
            reqwest::Client::new(),
        );
        *validator.bot_framework_jwks.write().await = Some(CachedJwks {
            keys: JwkSet { keys: bf_keys },
            fetched_at: Instant::now(),
        });
        *validator.entra_jwks.write().await = Some(CachedJwks {
            keys: JwkSet { keys: entra_keys },
            fetched_at: Instant::now(),
        });
        validator
    }

    fn future_exp() -> u64 {
        jsonwebtoken::get_current_timestamp() + 3600
    }

    fn past_exp() -> u64 {
        jsonwebtoken::get_current_timestamp().saturating_sub(3600)
    }

    #[test]
    fn entra_issuer_with_tenant() {
        let v = BotFrameworkJwtValidator::new(
            "app".into(),
            Some("my-tenant-id".into()),
            reqwest::Client::new(),
        );
        assert_eq!(v.entra_issuer(), "https://sts.windows.net/my-tenant-id/");
        let expected_issuers = vec![
            "https://sts.windows.net/my-tenant-id/",
            "https://login.microsoftonline.com/my-tenant-id/v2.0",
        ];
        assert_eq!(v.entra_issuers(), expected_issuers);
        assert_eq!(
            v.entra_jwks_url(),
            "https://login.microsoftonline.com/my-tenant-id/discovery/v2.0/keys"
        );
    }

    #[test]
    fn entra_issuer_default() {
        let v = BotFrameworkJwtValidator::new("app".into(), None, reqwest::Client::new());
        assert_eq!(
            v.entra_issuer(),
            "https://sts.windows.net/botframework.com/"
        );
        let expected_issuers = vec![
            "https://sts.windows.net/botframework.com/",
            "https://login.microsoftonline.com/botframework.com/v2.0",
        ];
        assert_eq!(v.entra_issuers(), expected_issuers);
        assert_eq!(v.entra_jwks_url(), ENTRA_JWKS_URL);
    }

    #[test]
    fn entra_issuer_botframework_tenant() {
        let v = BotFrameworkJwtValidator::new(
            "app".into(),
            Some("botframework.com".into()),
            reqwest::Client::new(),
        );
        assert_eq!(
            v.entra_issuer(),
            "https://sts.windows.net/botframework.com/"
        );
        assert_eq!(v.entra_jwks_url(), ENTRA_JWKS_URL);
    }

    #[tokio::test]
    async fn validate_rejects_empty_bearer() {
        let v = BotFrameworkJwtValidator::new("app".into(), None, reqwest::Client::new());
        assert!(!v.validate("Bearer ").await);
    }

    #[tokio::test]
    async fn validate_rejects_no_bearer_prefix() {
        let v = BotFrameworkJwtValidator::new("app".into(), None, reqwest::Client::new());
        assert!(!v.validate("Basic abc123").await);
    }

    #[tokio::test]
    async fn validate_rejects_garbage_token() {
        let v = BotFrameworkJwtValidator::new("app".into(), None, reqwest::Client::new());
        assert!(!v.validate("Bearer not.a.jwt").await);
    }

    #[tokio::test]
    async fn validate_accepts_entra_v1_issuer() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            Some(TEST_TENANT_ID),
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        let token = entra_key.sign(
            Some(entra_key.kid),
            &format!("https://sts.windows.net/{TEST_TENANT_ID}/"),
            TEST_APP_ID,
            future_exp(),
        );
        assert!(validator.validate(&format!("Bearer {token}")).await);
    }

    #[tokio::test]
    async fn validate_accepts_entra_v2_issuer() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            Some(TEST_TENANT_ID),
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        let token = entra_key.sign(
            Some(entra_key.kid),
            &format!("https://login.microsoftonline.com/{TEST_TENANT_ID}/v2.0"),
            TEST_APP_ID,
            future_exp(),
        );
        assert!(validator.validate(&format!("Bearer {token}")).await);
    }

    #[tokio::test]
    async fn validate_accepts_default_tenant_entra_v1_and_v2_issuers() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            None,
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        let v1_token = entra_key.sign(
            Some(entra_key.kid),
            "https://sts.windows.net/botframework.com/",
            TEST_APP_ID,
            future_exp(),
        );
        assert!(validator.validate(&format!("Bearer {v1_token}")).await);

        let v2_token = entra_key.sign(
            Some(entra_key.kid),
            "https://login.microsoftonline.com/botframework.com/v2.0",
            TEST_APP_ID,
            future_exp(),
        );
        assert!(validator.validate(&format!("Bearer {v2_token}")).await);

        let wrong_tenant_token = entra_key.sign(
            Some(entra_key.kid),
            &format!("https://sts.windows.net/{TEST_TENANT_ID}/"),
            TEST_APP_ID,
            future_exp(),
        );
        assert!(
            !validator
                .validate(&format!("Bearer {wrong_tenant_token}"))
                .await
        );
    }

    #[tokio::test]
    async fn validate_accepts_bot_framework_issuer() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            Some(TEST_TENANT_ID),
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        let token = bf_key.sign(
            Some(bf_key.kid),
            BOT_FRAMEWORK_ISSUER,
            TEST_APP_ID,
            future_exp(),
        );
        assert!(validator.validate(&format!("Bearer {token}")).await);
    }

    #[tokio::test]
    async fn validate_rejects_wrong_tenant_issuer() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            Some(TEST_TENANT_ID),
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        for wrong_issuer in [
            "https://sts.windows.net/other-tenant-id/",
            "https://login.microsoftonline.com/other-tenant-id/v2.0",
            "https://sts.windows.net/botframework.com/",
            "https://login.microsoftonline.com/botframework.com/v2.0",
        ] {
            let token =
                entra_key.sign(Some(entra_key.kid), wrong_issuer, TEST_APP_ID, future_exp());
            assert!(
                !validator.validate(&format!("Bearer {token}")).await,
                "expected rejection for wrong issuer {wrong_issuer}"
            );
        }
    }

    #[tokio::test]
    async fn validate_rejects_cross_jwks_issuer_mismatch() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            Some(TEST_TENANT_ID),
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        // Bot Framework key must not validate an Entra issuer.
        let bf_key_with_entra_iss = bf_key.sign(
            Some(bf_key.kid),
            &format!("https://sts.windows.net/{TEST_TENANT_ID}/"),
            TEST_APP_ID,
            future_exp(),
        );
        assert!(
            !validator
                .validate(&format!("Bearer {bf_key_with_entra_iss}"))
                .await
        );

        // Entra key must not validate the Bot Framework issuer.
        let entra_key_with_bf_iss = entra_key.sign(
            Some(entra_key.kid),
            BOT_FRAMEWORK_ISSUER,
            TEST_APP_ID,
            future_exp(),
        );
        assert!(
            !validator
                .validate(&format!("Bearer {entra_key_with_bf_iss}"))
                .await
        );
    }

    #[tokio::test]
    async fn validate_rejects_wrong_audience() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            Some(TEST_TENANT_ID),
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        let entra_token = entra_key.sign(
            Some(entra_key.kid),
            &format!("https://login.microsoftonline.com/{TEST_TENANT_ID}/v2.0"),
            "wrong-app-id",
            future_exp(),
        );
        assert!(!validator.validate(&format!("Bearer {entra_token}")).await);

        let bf_token = bf_key.sign(
            Some(bf_key.kid),
            BOT_FRAMEWORK_ISSUER,
            "wrong-app-id",
            future_exp(),
        );
        assert!(!validator.validate(&format!("Bearer {bf_token}")).await);
    }

    #[tokio::test]
    async fn validate_rejects_expired_token() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            Some(TEST_TENANT_ID),
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        let entra_token = entra_key.sign(
            Some(entra_key.kid),
            &format!("https://login.microsoftonline.com/{TEST_TENANT_ID}/v2.0"),
            TEST_APP_ID,
            past_exp(),
        );
        assert!(!validator.validate(&format!("Bearer {entra_token}")).await);

        let bf_token = bf_key.sign(
            Some(bf_key.kid),
            BOT_FRAMEWORK_ISSUER,
            TEST_APP_ID,
            past_exp(),
        );
        assert!(!validator.validate(&format!("Bearer {bf_token}")).await);
    }

    #[tokio::test]
    async fn validate_rejects_unknown_or_missing_kid() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            Some(TEST_TENANT_ID),
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        let unknown_kid_token = entra_key.sign(
            Some("unknown-kid"),
            &format!("https://login.microsoftonline.com/{TEST_TENANT_ID}/v2.0"),
            TEST_APP_ID,
            future_exp(),
        );
        assert!(
            !validator
                .validate(&format!("Bearer {unknown_kid_token}"))
                .await
        );

        let missing_kid_token = entra_key.sign(
            None,
            &format!("https://login.microsoftonline.com/{TEST_TENANT_ID}/v2.0"),
            TEST_APP_ID,
            future_exp(),
        );
        assert!(
            !validator
                .validate(&format!("Bearer {missing_kid_token}"))
                .await
        );
    }

    #[tokio::test]
    async fn validate_rejects_untrusted_signing_key() {
        let (bf_key, entra_key) = test_keys();
        let validator = validator_with_cached_jwks(
            TEST_APP_ID,
            Some(TEST_TENANT_ID),
            vec![bf_key.jwk.clone()],
            vec![entra_key.jwk.clone()],
        )
        .await;

        // Signed by bf_key while claiming Entra's cached kid -> signature mismatch.
        let forged_entra_token = bf_key.sign(
            Some(entra_key.kid),
            &format!("https://login.microsoftonline.com/{TEST_TENANT_ID}/v2.0"),
            TEST_APP_ID,
            future_exp(),
        );
        assert!(
            !validator
                .validate(&format!("Bearer {forged_entra_token}"))
                .await
        );

        // Signed by entra_key while claiming Bot Framework's cached kid -> signature mismatch.
        let forged_bf_token = entra_key.sign(
            Some(bf_key.kid),
            BOT_FRAMEWORK_ISSUER,
            TEST_APP_ID,
            future_exp(),
        );
        assert!(
            !validator
                .validate(&format!("Bearer {forged_bf_token}"))
                .await
        );
    }
}
