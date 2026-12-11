//! OS keychain storage for per-server scoped API keys.
//!
//! Keys are stored under the server's [`ServerProfile::keychain_url`] service
//! identifier so they never touch disk in plaintext.

use {moltis_client::SecretString, secrecy::ExposeSecret};

use crate::servers::ServerProfile;

/// Account name under each server's keychain entry.
const KEYCHAIN_USER: &str = "api-key";

/// Read a stored API key for `profile`, returning `None` if absent or inaccessible.
pub fn read_api_key(profile: &ServerProfile) -> Option<SecretString> {
    let service = profile.keychain_url();
    let entry = keyring::Entry::new(&service, KEYCHAIN_USER).ok()?;
    match entry.get_password() {
        Ok(secret) if !secret.is_empty() => Some(SecretString::new(secret)),
        Ok(_) | Err(keyring::Error::NoEntry) => None,
        Err(error) => {
            crate::logging::warn!(%service, %error, "failed to read API key from keychain");
            None
        },
    }
}

/// Store `api_key` in the OS keychain for `profile`.
pub fn store_api_key(profile: &ServerProfile, api_key: &SecretString) -> anyhow::Result<()> {
    let service = profile.keychain_url();
    let entry = keyring::Entry::new(&service, KEYCHAIN_USER)?;
    entry.set_password(api_key.expose_secret())?;
    Ok(())
}

/// Delete any stored API key for `profile`. Missing entries are ignored.
pub fn delete_api_key(profile: &ServerProfile) -> anyhow::Result<()> {
    let service = profile.keychain_url();
    let entry = keyring::Entry::new(&service, KEYCHAIN_USER)?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(error.into()),
    }
}
