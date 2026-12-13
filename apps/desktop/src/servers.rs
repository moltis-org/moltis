//! Saved daemons the app can connect to, stored as JSON next to the moltis
//! config (`<config_dir>/desktop/servers.json`). API keys are never stored
//! here; they live in the OS keychain under [`ServerProfile::keychain_url`].

use std::{
    io,
    path::{Path, PathBuf},
};

use {
    anyhow::Context,
    moltis_client::{Endpoint, TlsTrust},
    serde::{Deserialize, Serialize},
};

#[cfg(feature = "ssh")]
use moltis_client::{
    SecretString,
    ssh::{SshTarget, SshTunnel},
};

#[cfg(feature = "ssh")]
#[derive(Deserialize)]
pub struct SshRequest {
    name: Option<String>,
    destination: String,
    remote_port: u16,
    ssh_port: Option<u16>,
    #[serde(flatten)]
    login: SshLogin,
}

#[cfg(feature = "ssh")]
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SshLogin {
    Ssh { tls: bool },
    PrivateSsh { api_key: SecretString },
}

/// The registry can advance even when credential storage fails. Install the
/// durable snapshot before exposing the result of selecting the new server.
#[cfg(feature = "ssh")]
#[must_use]
pub struct SshHandoff {
    store: ServerStore,
    selection: anyhow::Result<ServerProfile>,
}

#[cfg(feature = "ssh")]
impl SshHandoff {
    pub fn apply(self, store: &mut ServerStore) -> anyhow::Result<ServerProfile> {
        *store = self.store;
        self.selection
    }
}

#[cfg(feature = "ssh")]
impl SshRequest {
    pub async fn connect(
        self,
        path: PathBuf,
        save_key: impl FnOnce(&ServerProfile, &SecretString) -> anyhow::Result<()> + Send + 'static,
    ) -> anyhow::Result<SshHandoff> {
        use secrecy::ExposeSecret;
        let (tls, key) = match self.login {
            SshLogin::Ssh { tls } => (tls, None),
            SshLogin::PrivateSsh { api_key } => {
                let trimmed = api_key.expose_secret().trim();
                anyhow::ensure!(!trimmed.is_empty(), "Enter a Moltis API key.");
                (false, Some(SecretString::new(trimmed.to_owned())))
            },
        };
        let target = SshTarget {
            destination: self.destination.trim().to_owned(),
            remote_port: self.remote_port,
            ssh_port: self.ssh_port,
            identity_file: None,
            tls,
        };
        if let Some(key) = &key {
            SshTunnel::verify_gateway(&target, key).await?;
        } else {
            SshTunnel::open(&target).await?.close().await;
        }
        let name = self
            .name
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        tokio::task::spawn_blocking(move || {
            ServerStore::handoff_ssh(&path, target, name, |profile| {
                if let Some(key) = key {
                    save_key(profile, &key)?;
                }
                Ok(())
            })
        })
        .await?
    }
}

/// Id of the daemon configured on this machine (never saved to disk).
pub const LOCAL_ID: &str = "local";
pub const DESKTOP_ID: &str = "desktop-local";

pub fn desktop_dir() -> PathBuf {
    moltis_config::data_dir().join("desktop-instance")
}

pub fn builtin(id: &str) -> bool {
    matches!(id, LOCAL_ID | DESKTOP_ID)
}

/// How a daemon is reached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ServerKind {
    /// Straight to its HTTP(S) port.
    Direct { endpoint: Endpoint },
    /// Through an SSH port forward to its loopback port.
    #[cfg(feature = "ssh")]
    Ssh {
        target: SshTarget,
        #[serde(default)]
        tls: TlsTrust,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerProfile {
    pub id: String,
    pub name: String,
    #[serde(flatten)]
    pub kind: ServerKind,
}

impl ServerProfile {
    /// Offer the local service even before its first launch writes moltis.toml.
    /// Read-only discovery also honours config overrides.
    #[cfg(feature = "local-daemon")]
    pub fn local() -> Option<Self> {
        let config = moltis_config::discover_and_load_readonly();
        Self::local_for(&config, &moltis_config::config_dir()?).ok()
    }

    #[cfg(feature = "local-daemon")]
    pub fn discover(id: &str) -> Option<Self> {
        match id {
            LOCAL_ID => Self::local(),
            #[cfg(target_os = "macos")]
            DESKTOP_ID => Self::desktop_in(&desktop_dir()),
            _ => None,
        }
    }

    #[cfg(all(feature = "local-daemon", target_os = "macos"))]
    fn desktop_in(dir: &Path) -> Option<Self> {
        let path = dir.join("moltis.toml");
        let mut config = if path.try_exists().ok()? {
            moltis_config::loader::load_config(&path).ok()?
        } else {
            moltis_config::MoltisConfig::default()
        };
        // The separate launch agent always binds to loopback.
        config.server.bind = "127.0.0.1".into();
        let mut profile = Self::local_for(&config, dir).ok()?;
        profile.id = DESKTOP_ID.into();
        profile.name = "Moltis Desktop".into();
        Some(profile)
    }

    pub fn onboarding_marker(&self) -> PathBuf {
        if self.id == DESKTOP_ID {
            desktop_dir().join(".onboarded")
        } else {
            moltis_config::onboarded_sentinel_path()
        }
    }

    /// The local profile read again when its endpoint (port, scheme, host, or
    /// TLS CA) has changed since this copy was made. On a clean install the
    /// profile is read before the daemon's first launch writes `moltis.toml`
    /// (with a generated port) and `certs/ca.pem`.
    #[cfg(feature = "local-daemon")]
    pub fn reloaded_local(&self) -> Option<Self> {
        self.reloaded(Self::discover(&self.id))
    }

    #[cfg(feature = "local-daemon")]
    fn reloaded(&self, fresh: Option<Self>) -> Option<Self> {
        fresh.filter(|fresh| self.is_local() && fresh != self)
    }

    /// True when this is the local profile before `moltis.toml` exists
    /// (default port is `0`, which `moltis` replaces with a random port on
    /// first launch).
    #[cfg(feature = "local-daemon")]
    #[must_use]
    pub fn is_unconfigured_local(&self) -> bool {
        self.is_local()
            && match &self.kind {
                ServerKind::Direct { endpoint } => endpoint.base_url().port() == Some(0),
                #[cfg(feature = "ssh")]
                ServerKind::Ssh { .. } => false,
            }
    }

    #[cfg(feature = "local-daemon")]
    fn local_for(config: &moltis_config::MoltisConfig, dir: &Path) -> moltis_client::Result<Self> {
        Ok(Self {
            id: LOCAL_ID.into(),
            name: "This computer".into(),
            kind: ServerKind::Direct {
                endpoint: moltis_client::local::endpoint_for(config, dir)?,
            },
        })
    }

    #[must_use]
    pub fn direct(name: impl Into<String>, endpoint: Endpoint) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.into(),
            kind: ServerKind::Direct { endpoint },
        }
    }

    #[must_use]
    pub fn is_local(&self) -> bool {
        // A forward terminates on loopback, but its service belongs to the remote host.
        builtin(&self.id) && matches!(self.kind, ServerKind::Direct { .. })
    }

    /// Keychain entry holding this server's API key.
    #[must_use]
    pub fn keychain_url(&self) -> String {
        format!("moltis-desktop://{}", self.id)
    }

    /// Where it is, for display.
    #[must_use]
    pub fn address(&self) -> String {
        match &self.kind {
            ServerKind::Direct { endpoint } => endpoint.to_string(),
            #[cfg(feature = "ssh")]
            ServerKind::Ssh { target, .. } => {
                format!("ssh {} → port {}", target.destination, target.remote_port)
            },
        }
    }

    /// The TLS trust used for this server.
    #[must_use]
    pub fn tls(&self) -> &TlsTrust {
        match &self.kind {
            ServerKind::Direct { endpoint } => &endpoint.tls,
            #[cfg(feature = "ssh")]
            ServerKind::Ssh { tls, .. } => tls,
        }
    }

    /// Replace the TLS trust (after the user accepted a fingerprint).
    pub fn set_tls(&mut self, trust: TlsTrust) {
        match &mut self.kind {
            ServerKind::Direct { endpoint } => endpoint.tls = trust,
            #[cfg(feature = "ssh")]
            ServerKind::Ssh { tls, .. } => *tls = trust,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    servers: Vec<ServerProfile>,
    #[serde(default)]
    last_used: Option<String>,
}

const BUSY: &str = "Another window is saving a server. Try again.";
const CHANGED: &str = "Saved servers changed in another window. Check the list and try again.";
const UNREADABLE: &str = "Could not read saved servers. Check servers.json and try again.";
const UNSAVED: &str = "Could not save servers. Check disk space and permissions, then try again.";

/// Lock the stable sidecar, never the JSON inode that atomic rename replaces.
/// Keep the original name so existing SSH handoffs also participate.
struct RegistryLock<'a> {
    path: &'a Path,
    file: std::fs::File,
}

impl Drop for RegistryLock<'_> {
    fn drop(&mut self) {
        // A concurrent fork can keep the open file description alive until
        // exec. Release ownership now, even if a child still has a descriptor.
        if let Err(error) = self.file.unlock() {
            crate::logging::warn!(%error, "failed to unlock the server registry");
        }
    }
}

impl<'a> RegistryLock<'a> {
    fn open(path: &'a Path) -> io::Result<std::fs::File> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("ssh.lock"))
    }

    // Ordinary actions hold provider state. Never wait there for a credential prompt.
    fn try_acquire(path: &'a Path) -> anyhow::Result<Self> {
        let file = Self::open(path).context(UNSAVED)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { path, file }),
            Err(std::fs::TryLockError::WouldBlock) => anyhow::bail!(BUSY),
            Err(std::fs::TryLockError::Error(error)) => Err(error).context(UNSAVED),
        }
    }

    #[cfg(feature = "ssh")]
    fn acquire(path: &'a Path) -> anyhow::Result<Self> {
        let file = Self::open(path).context(UNSAVED)?;
        file.lock().context(UNSAVED)?;
        Ok(Self { path, file })
    }

    fn read(&self) -> anyhow::Result<StoreFile> {
        let file: StoreFile = match std::fs::read(self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).context(UNREADABLE)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => StoreFile::default(),
            Err(error) => return Err(error).context(UNREADABLE),
        };
        let mut ids = std::collections::HashSet::new();
        anyhow::ensure!(
            file.servers
                .iter()
                .all(|p| !builtin(&p.id) && !p.id.is_empty() && ids.insert(&p.id)),
            UNREADABLE
        );
        Ok(file)
    }

    fn write(&self, file: &StoreFile) -> anyhow::Result<()> {
        let bytes = serde_json::to_vec_pretty(file).context(UNSAVED)?;
        write_private(self.path, &bytes).context(UNSAVED)
    }
}

/// The saved servers and which one was used last.
#[derive(Debug)]
pub struct ServerStore {
    path: Option<PathBuf>,
    file: StoreFile,
}

impl ServerStore {
    /// `<config_dir>/desktop/servers.json`.
    #[must_use]
    pub fn default_path() -> Option<PathBuf> {
        Some(
            moltis_config::config_dir()?
                .join("desktop")
                .join("servers.json"),
        )
    }

    /// Load from `path`; a missing or unreadable file starts empty.
    #[must_use]
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut file: StoreFile = path
            .as_deref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| match serde_json::from_str(&text) {
                Ok(file) => Some(file),
                Err(error) => {
                    crate::logging::warn!(%error, "ignoring unreadable servers.json");
                    None
                },
            })
            .unwrap_or_default();
        // Only discovery can supply the local profile. Its ID is valid as a
        // last-used selection, never as an entry in the saved server list.
        file.servers.retain(|profile| !builtin(&profile.id));
        Self { path, file }
    }

    #[must_use]
    pub fn servers(&self) -> &[ServerProfile] {
        &self.file.servers
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ServerProfile> {
        self.file.servers.iter().find(|server| server.id == id)
    }

    #[must_use]
    pub fn last_used(&self) -> Option<&str> {
        self.file.last_used.as_deref()
    }

    /// Reserve a stable keychain address before saving a credential. A crash
    /// between the two writes leaves a reusable profile and the prior selection.
    #[cfg(feature = "ssh")]
    fn handoff_ssh(
        path: &Path,
        target: SshTarget,
        name: Option<String>,
        save_credential: impl FnOnce(&ServerProfile) -> anyhow::Result<()>,
    ) -> anyhow::Result<SshHandoff> {
        target.validate()?;
        let lock = RegistryLock::acquire(path)?;
        let mut store = Self {
            path: Some(path.to_owned()),
            file: lock.read()?,
        };
        let mut matches = store.servers().iter().filter(|profile| {
            matches!(&profile.kind, ServerKind::Ssh { target: saved, .. }
                if saved.destination == target.destination && saved.ssh_port == target.ssh_port
                && saved.remote_port == target.remote_port)
        });
        let profile = match matches.next() {
            Some(existing) => {
                anyhow::ensure!(
                    matches.next().is_none(),
                    "Multiple saved SSH profiles match. Select the intended server in Servers."
                );
                anyhow::ensure!(
                    matches!(&existing.kind, ServerKind::Ssh { target: saved, .. } if saved == &target),
                    "A saved SSH profile uses different TLS or identity settings. Select that profile instead."
                );
                existing.clone()
            },
            None => {
                let profile = ServerProfile {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: name.unwrap_or_else(|| target.destination.clone()),
                    kind: ServerKind::Ssh {
                        target,
                        tls: TlsTrust::System,
                    },
                };
                store.file.servers.push(profile.clone());
                lock.write(&store.file)?;
                profile
            },
        };
        let selection = save_credential(&profile)
            .context("Could not save the SSH gateway key. Check credential storage and retry.")
            .and_then(|()| {
                let previous = store.file.last_used.replace(profile.id.clone());
                if let Err(error) = lock.write(&store.file) {
                    store.file.last_used = previous;
                    return Err(error);
                }
                Ok(profile)
            });
        Ok(SshHandoff { store, selection })
    }

    /// Refresh even on conflict, so a retry acts on the current list. Never
    /// publish an attempted change in memory before its write succeeds.
    fn mutate(
        &mut self,
        change: impl FnOnce(&mut StoreFile) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let lock = self
            .path
            .as_deref()
            .map(RegistryLock::try_acquire)
            .transpose()?;
        if let Some(lock) = &lock {
            self.file = lock.read()?;
        }
        let mut next = self.file.clone();
        change(&mut next)?;
        if let Some(lock) = lock {
            lock.write(&next)?;
        }
        self.file = next;
        Ok(())
    }

    pub fn add_and_select(&mut self, profile: &ServerProfile) -> anyhow::Result<()> {
        let previous = self.file.last_used.clone();
        self.mutate(|file| {
            anyhow::ensure!(
                !builtin(&profile.id)
                    && !profile.id.is_empty()
                    && file.last_used == previous
                    && !file.servers.iter().any(|p| p.id == profile.id),
                CHANGED
            );
            file.servers.push(profile.clone());
            file.last_used = Some(profile.id.clone());
            Ok(())
        })
    }

    pub fn select(&mut self, id: &str) -> anyhow::Result<()> {
        let previous = self.file.last_used.clone();
        let expected = self.get(id).cloned();
        self.mutate(|file| {
            anyhow::ensure!(
                file.last_used == previous || file.last_used.as_deref() == Some(id),
                CHANGED
            );
            if !builtin(id) {
                anyhow::ensure!(expected.is_some_and(|p| file.servers.contains(&p)), CHANGED);
            }
            file.last_used = Some(id.to_owned());
            Ok(())
        })
    }

    pub fn remove(&mut self, profile: &ServerProfile) -> anyhow::Result<()> {
        let was_selected = self.last_used() == Some(&profile.id);
        self.mutate(|file| {
            anyhow::ensure!(
                was_selected || file.last_used.as_deref() != Some(&profile.id),
                CHANGED
            );
            let index = file
                .servers
                .iter()
                .position(|p| p == profile)
                .context(CHANGED)?;
            file.servers.remove(index);
            if file.last_used.as_deref() == Some(&profile.id) {
                file.last_used = None;
            }
            Ok(())
        })
    }

    pub fn trust(
        &mut self,
        profile: &ServerProfile,
        trust: TlsTrust,
    ) -> anyhow::Result<ServerProfile> {
        let mut updated = profile.clone();
        updated.set_tls(trust);
        if !profile.is_local() {
            self.mutate(|file| {
                let saved = file
                    .servers
                    .iter_mut()
                    .find(|p| *p == profile)
                    .context(CHANGED)?;
                *saved = updated.clone();
                Ok(())
            })?;
        }
        Ok(updated)
    }
}

pub(crate) fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    use std::io::Write;
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut options = std::fs::File::options();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    let result = (|| {
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result?;
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        std::fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use crate::servers::*;

    fn endpoint(url: &str) -> Endpoint {
        Endpoint::parse(url, TlsTrust::System).unwrap()
    }

    #[cfg(feature = "local-daemon")]
    #[test]
    #[cfg(target_os = "macos")]
    fn native_onboarding_separate_profile_uses_its_own_settings() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let initial = ServerProfile::desktop_in(dir.path()).unwrap();
        assert!(initial.is_unconfigured_local());
        assert_ne!(
            initial.onboarding_marker(),
            moltis_config::onboarded_sentinel_path()
        );
        assert_ne!(
            initial.keychain_url(),
            format!("moltis-desktop://{LOCAL_ID}")
        );
        std::fs::write(
            dir.path().join("moltis.toml"),
            "[server]\nport = 50123\nbind = '192.0.2.1'\n[tls]\nloopback_http = true\n",
        )?;
        let profile = initial
            .reloaded(ServerProfile::desktop_in(dir.path()))
            .unwrap();
        assert_eq!(profile.address(), "http://localhost:50123");
        let path = dir.path().join("servers.json");
        let mut store = ServerStore::load(Some(path.clone()));
        assert!(store.add_and_select(&profile).is_err());
        store.select(DESKTOP_ID)?;
        let reloaded = ServerStore::load(Some(path));
        assert_eq!(reloaded.last_used(), Some(DESKTOP_ID));
        assert!(reloaded.servers().is_empty());
        Ok(())
    }

    #[cfg(feature = "local-daemon")]
    #[test]
    fn clean_install_has_a_local_service_profile() {
        let dir = tempfile::tempdir().unwrap();
        let config = moltis_config::MoltisConfig::default();
        let profile = ServerProfile::local_for(&config, dir.path()).unwrap();
        assert!(profile.is_local());
        assert_eq!(profile.name, "This computer");
        assert!(profile.address().contains("localhost"));
        assert!(!dir.path().join("moltis.toml").exists());
    }

    #[cfg(feature = "local-daemon")]
    #[test]
    fn local_profile_picks_up_a_ca_written_after_it_was_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = moltis_config::MoltisConfig::default();
        config.tls.enabled = true;
        let before = ServerProfile::local_for(&config, dir.path()).unwrap();
        assert_eq!(before.tls(), &TlsTrust::System);
        // Unchanged trust: keep the profile as is.
        let same = ServerProfile::local_for(&config, dir.path()).unwrap();
        assert_eq!(before.reloaded(Some(same)), None);

        // The daemon's first launch writes its CA and picks a real port.
        std::fs::create_dir_all(dir.path().join("certs")).unwrap();
        std::fs::write(dir.path().join("certs/ca.pem"), "PEM").unwrap();
        let after = ServerProfile::local_for(&config, dir.path()).unwrap();
        let reloaded = before.reloaded(Some(after)).unwrap();
        assert_eq!(reloaded.tls(), &TlsTrust::CaPem { pem: "PEM".into() });

        // Picking a random port on first launch also triggers a reload even
        // before/without TLS changes.
        let mut with_port = config.clone();
        with_port.server.port = 58446;
        let port_before = ServerProfile::local_for(&config, dir.path()).unwrap();
        assert!(port_before.is_unconfigured_local());
        let port_after = ServerProfile::local_for(&with_port, dir.path()).unwrap();
        assert!(!port_after.is_unconfigured_local());
        let port_reloaded = port_before.reloaded(Some(port_after)).unwrap();
        assert_eq!(port_reloaded.address(), "https://localhost:58446");

        // Remote profiles are never replaced by the local one.
        let remote = ServerProfile::direct("studio", endpoint("https://studio.local:13131"));
        let fresh = ServerProfile::local_for(&config, dir.path()).unwrap();
        assert_eq!(remote.reloaded(Some(fresh)), None);
    }

    #[cfg(feature = "local-daemon")]
    #[test]
    fn local_profile_honours_custom_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = moltis_config::MoltisConfig::default();
        config.server.port = 4321;
        config.tls.enabled = false;
        let profile = ServerProfile::local_for(&config, dir.path()).unwrap();
        assert!(profile.is_local());
        assert_eq!(profile.address(), "http://localhost:4321");
    }

    #[test]
    fn round_trips_through_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop/servers.json");
        let mut store = ServerStore::load(Some(path.clone()));
        assert!(store.servers().is_empty());

        let mut profile = ServerProfile::direct("Studio", endpoint("https://studio:1"));
        store.add_and_select(&profile).unwrap();

        let loaded = ServerStore::load(Some(path.clone()));
        assert_eq!(loaded.servers(), std::slice::from_ref(&profile));
        assert_eq!(loaded.last_used(), Some(profile.id.as_str()));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        profile = store
            .trust(&profile, TlsTrust::Fingerprint {
                sha256: "ab".into(),
            })
            .unwrap();
        assert_eq!(store.servers().len(), 1);
        assert_eq!(store.get(&profile.id).unwrap().tls(), profile.tls());

        store.remove(&profile).unwrap();
        assert!(store.servers().is_empty());
        assert_eq!(store.last_used(), None);
    }

    #[test]
    fn corrupt_or_missing_file_starts_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("servers.json");
        std::fs::write(&path, "{not json").unwrap();
        assert!(ServerStore::load(Some(path)).servers().is_empty());
        assert!(ServerStore::load(None).servers().is_empty());
        ServerStore::load(None).select(LOCAL_ID).unwrap();
    }

    #[test]
    fn local_daemon_is_never_saved() {
        let mut store = ServerStore::load(None);
        let mut local = ServerProfile::direct("This Mac", endpoint("http://localhost:1"));
        local.id = LOCAL_ID.into();
        assert!(store.add_and_select(&local).is_err());
        assert!(store.servers().is_empty());
    }

    #[test]
    fn keychain_url_and_address() {
        let profile = ServerProfile::direct("x", endpoint("https://h:2"));
        assert!(profile.keychain_url().starts_with("moltis-desktop://"));
        assert_eq!(profile.address(), "https://h:2");
        assert!(!profile.is_local());
    }

    #[cfg(feature = "ssh")]
    fn ssh_target() -> SshTarget {
        SshTarget {
            destination: "me@box".into(),
            remote_port: 13131,
            ssh_port: None,
            identity_file: None,
            tls: false,
        }
    }

    #[cfg(feature = "ssh")]
    #[test]
    fn saved_forwards_stay_remote_after_reconnect_and_switch() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("servers.json");
        let mut store = ServerStore::load(Some(path.clone()));
        let ssh = ServerStore::handoff_ssh(
            &path,
            ssh_target(),
            Some("This computer".into()),
            |_| Ok(()),
        )?
        .apply(&mut store)?;
        let forwarded = ServerProfile::direct("This computer", endpoint("http://127.0.0.1:13131"));
        store.add_and_select(&forwarded)?;
        for profile in [&ssh, &forwarded, &ssh] {
            store.select(&profile.id)?;
            store = ServerStore::load(Some(path.clone()));
            let selected = store.get(store.last_used().unwrap()).unwrap();
            assert_eq!(selected, profile);
            assert!(!selected.is_local());
            #[cfg(feature = "local-daemon")]
            {
                let local = ServerProfile::local_for(&Default::default(), dir.path())?;
                assert!(!selected.is_unconfigured_local());
                assert!(selected.reloaded(Some(local)).is_none());
            }
        }
        Ok(())
    }

    #[cfg(feature = "ssh")]
    #[test]
    fn saved_profiles_cannot_claim_the_local_daemon_id() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("servers.json");
        let mut store = ServerStore::load(Some(path.clone()));
        let ssh =
            ServerStore::handoff_ssh(&path, ssh_target(), None, |_| Ok(()))?.apply(&mut store)?;
        let mut reserved = ssh.clone();
        reserved.id = LOCAL_ID.into();
        assert!(!reserved.is_local());
        assert!(store.add_and_select(&reserved).is_err());
        assert!(store.get(LOCAL_ID).is_none());

        let mut direct = ServerProfile::direct("Forward", endpoint("https://localhost:1234"));
        direct.id = LOCAL_ID.into();
        let invalid = serde_json::to_vec(&StoreFile {
            servers: vec![reserved, direct, ssh.clone()],
            last_used: Some(ssh.id.clone()),
        })?;
        std::fs::write(&path, &invalid)?;
        let loaded = ServerStore::load(Some(path.clone()));
        assert_eq!(loaded.servers(), std::slice::from_ref(&ssh));
        assert_eq!(loaded.last_used(), Some(ssh.id.as_str()));
        let other = SshTarget {
            destination: "other".into(),
            ..ssh_target()
        };
        assert!(
            ServerStore::handoff_ssh(&path, other, None, |_| panic!(
                "unexpected credential write"
            ))
            .is_err()
        );
        assert_eq!(std::fs::read(path)?, invalid);
        Ok(())
    }

    #[cfg(feature = "ssh")]
    #[test]
    fn failed_credential_write_survives_selection_and_retry() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("servers.json");
        let mut store = ServerStore::load(Some(path.clone()));
        let other = ServerProfile::direct("Existing", endpoint("https://example.com"));
        store.add_and_select(&other)?;
        store.select(LOCAL_ID)?;

        // A directory cannot accept a credential file. Fail after reservation
        // without accessing the OS credential store.
        let failed = ServerStore::handoff_ssh(&path, ssh_target(), None, |profile| {
            std::fs::write(dir.path(), profile.keychain_url())?;
            Ok(())
        })?;
        assert!(failed.apply(&mut store).is_err());
        assert_eq!(store.last_used(), Some(LOCAL_ID));
        let reserved = ServerStore::load(Some(path.clone())).servers()[1].clone();
        assert_eq!(store.get(&reserved.id), Some(&reserved));
        store.select(&other.id)?;
        assert_eq!(
            ServerStore::load(Some(path.clone())).get(&reserved.id),
            Some(&reserved)
        );

        let delivered = dir.path().join("address");
        let retry = ServerStore::handoff_ssh(&path, ssh_target(), None, |profile| {
            std::fs::write(&delivered, profile.keychain_url())?;
            Ok(())
        })?
        .apply(&mut store)?;
        assert_eq!(retry, reserved);
        assert_eq!(std::fs::read_to_string(delivered)?, reserved.keychain_url());
        let saved = ServerStore::load(Some(path));
        assert_eq!(saved.last_used(), Some(reserved.id.as_str()));
        assert_eq!(saved.servers(), &[other, reserved]);
        Ok(())
    }

    #[cfg(feature = "ssh")]
    #[test]
    fn failed_selection_rename_retains_the_credential_address() -> anyhow::Result<()> {
        use std::fs;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("servers.json");
        let reservation = dir.path().join("reserved");
        let address = dir.path().join("address");
        let mut store = ServerStore::load(Some(path.clone()));
        store.select(LOCAL_ID)?;
        let handoff = ServerStore::handoff_ssh(&path, ssh_target(), None, |profile| {
            fs::write(&address, profile.keychain_url())?;
            // Force the final atomic rename to fail even when running as root.
            fs::rename(&path, &reservation)?;
            fs::create_dir(&path)?;
            Ok(())
        })?;
        let error = handoff.apply(&mut store).unwrap_err();
        assert!(error.is::<io::Error>());
        assert_eq!(error.to_string(), UNSAVED);
        assert_eq!(store.last_used(), Some(LOCAL_ID));
        fs::remove_dir(&path)?;
        fs::rename(reservation, &path)?;
        let restarted = ServerStore::load(Some(path.clone()));
        assert_eq!(restarted.last_used(), Some(LOCAL_ID));
        assert_eq!(restarted.servers(), store.servers());
        let retry = ServerStore::handoff_ssh(&path, ssh_target(), None, |_| Ok(()))?.selection?;
        assert_eq!(fs::read_to_string(address)?, retry.keychain_url());
        assert_eq!(restarted.servers(), &[retry]);
        Ok(())
    }

    #[cfg(feature = "ssh")]
    #[test]
    fn independent_writer_preserves_ssh_reservation() -> anyhow::Result<()> {
        use std::{
            env, fs,
            io::{BufRead, BufReader, Write},
            process::{Command, Stdio},
        };

        // Run the real handoff in a second process. Stop at the credential
        // boundary while the reservation is on disk and the lock is held.
        const CHILD: &str = "MOLTIS_TEST_HANDOFF_DIR";
        if let Some(dir) = env::var_os(CHILD) {
            let dir = PathBuf::from(dir);
            let path = dir.join("servers.json");
            let fail = dir.join("fail").exists();
            let handoff = ServerStore::handoff_ssh(&path, ssh_target(), None, |profile| {
                println!("reserved");
                io::stdout().flush()?;
                let (send, receive) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let mut signal = String::new();
                    io::stdin().read_line(&mut signal).unwrap();
                    let _ = send.send(signal);
                });
                assert_eq!(
                    receive
                        .recv_timeout(std::time::Duration::from_secs(15))
                        .unwrap(),
                    "continue\n"
                );
                let destination = if fail {
                    dir.clone()
                } else {
                    dir.join("address")
                };
                fs::write(destination, profile.keychain_url())?;
                Ok(())
            })?;
            if fail {
                let error = handoff.selection.unwrap_err();
                assert!(error.is::<io::Error>());
                assert_eq!(
                    error.to_string(),
                    "Could not save the SSH gateway key. Check credential storage and retry."
                );
            } else {
                assert_eq!(
                    fs::read_to_string(dir.join("address"))?,
                    handoff.selection?.keychain_url()
                );
            }
            return Ok(());
        }

        for fail in [false, true] {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("servers.json");
            if fail {
                fs::create_dir(dir.path().join("fail"))?;
            }
            let mut stale = ServerStore::load(Some(path.clone()));
            let other = ServerProfile::direct("Existing", endpoint("https://example.com"));
            stale.add_and_select(&other)?;
            stale.select(LOCAL_ID)?;
            let mut child = Command::new(env::current_exe()?)
                .args([
                    "independent_writer_preserves_ssh_reservation",
                    "--nocapture",
                ])
                .env(CHILD, dir.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let mut output = BufReader::new(child.stdout.take().unwrap());
            let mut line = String::new();
            while !line.ends_with("reserved\n") {
                assert_ne!(
                    output.read_line(&mut line)?,
                    0,
                    "missing reservation: {line}"
                );
            }
            let reserved = ServerStore::load(Some(path.clone())).servers()[1].clone();
            let before = fs::read(&path)?;
            assert_eq!(stale.select(&other.id).unwrap_err().to_string(), BUSY);
            assert_eq!(stale.remove(&other).unwrap_err().to_string(), BUSY);
            assert_eq!(
                stale
                    .trust(&other, TlsTrust::System)
                    .unwrap_err()
                    .to_string(),
                BUSY
            );
            assert_eq!(stale.add_and_select(&other).unwrap_err().to_string(), BUSY);
            assert_eq!(stale.last_used(), Some(LOCAL_ID));
            assert_eq!(fs::read(&path)?, before);
            child.stdin.take().unwrap().write_all(b"continue\n")?;
            assert!(child.wait()?.success());

            // A successful handoff selected SSH. Reject the stale selection
            // once and refresh before accepting an explicit retry.
            if !fail {
                assert_eq!(stale.select(&other.id).unwrap_err().to_string(), CHANGED);
                assert_eq!(
                    ServerStore::load(Some(path.clone())).last_used(),
                    Some(reserved.id.as_str())
                );
            }
            stale.select(&other.id)?;
            let mut restarted = ServerStore::load(Some(path.clone()));
            assert_eq!(restarted.last_used(), Some(other.id.as_str()));
            assert_eq!(restarted.servers(), &[other, reserved.clone()]);
            let retry = ServerStore::handoff_ssh(&path, ssh_target(), None, |profile| {
                fs::write(dir.path().join("address"), profile.keychain_url())?;
                Ok(())
            })?
            .apply(&mut restarted)?;
            assert_eq!(retry, reserved);
            assert_eq!(
                fs::read_to_string(dir.path().join("address"))?,
                reserved.keychain_url()
            );
            assert_eq!(ServerStore::load(Some(path)).servers().len(), 2);
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn child_holding_a_registry_descriptor_does_not_extend_the_write_lock() -> anyhow::Result<()> {
        use std::process::{Command, Stdio};

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("servers.json");
        let mut store = ServerStore::load(Some(path.clone()));
        let profile = ServerProfile::direct("One", endpoint("https://one.test"));
        let guard = RegistryLock::try_acquire(&path)?;
        // Keep a duplicate open across the next save, just as a concurrent
        // fork can between fork and exec. No data is sent to the child.
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(guard.file.try_clone()?)
            .spawn()?;
        let during = store.add_and_select(&profile);
        drop(guard);
        let after = store.add_and_select(&profile);
        let running = child.try_wait()?.is_none();
        assert!(child.wait()?.success());
        assert!(running);
        assert_eq!(during.unwrap_err().to_string(), BUSY);
        after?;
        let saved = ServerStore::load(Some(path));
        assert_eq!(saved.last_used(), Some(profile.id.as_str()));
        assert_eq!(saved.servers(), &[profile]);
        Ok(())
    }

    #[test]
    fn stale_profile_edits_preserve_selection_and_never_revive_a_deleted_target()
    -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("servers.json");
        let mut first = ServerStore::load(Some(path.clone()));
        let one = ServerProfile::direct("One", endpoint("https://one.test"));
        let two = ServerProfile::direct("Two", endpoint("https://two.test"));
        first.add_and_select(&one)?;
        first.add_and_select(&two)?;
        let mut stale = ServerStore::load(Some(path.clone()));
        let mut older = ServerStore::load(Some(path.clone()));
        first.select(&one.id)?;
        let mut adding = ServerStore::load(Some(path.clone()));
        let mut removing = ServerStore::load(Some(path.clone()));
        first.select(&two.id)?;
        let three = ServerProfile::direct("Three", endpoint("https://three.test"));
        assert_eq!(
            adding.add_and_select(&three).unwrap_err().to_string(),
            CHANGED
        );
        assert_eq!(removing.remove(&two).unwrap_err().to_string(), CHANGED);
        assert_eq!(removing.last_used(), Some(two.id.as_str()));
        first.select(&one.id)?;
        let updated = stale.trust(&two, TlsTrust::Fingerprint {
            sha256: "ab".into(),
        })?;
        assert_eq!(stale.last_used(), Some(one.id.as_str()));
        assert!(first.remove(&two).is_err());
        assert!(first.trust(&two, TlsTrust::System).is_err());
        assert!(older.select(&two.id).is_err());
        assert_eq!(
            ServerStore::load(Some(path.clone())).get(&two.id),
            Some(&updated)
        );
        first.select(LOCAL_ID)?;
        stale.remove(&updated)?;
        assert!(first.trust(&updated, TlsTrust::System).is_err());
        assert!(first.select(&two.id).is_err());
        let saved = ServerStore::load(Some(path));
        assert_eq!(saved.last_used(), Some(LOCAL_ID));
        assert_eq!(saved.servers(), &[one]);
        Ok(())
    }

    #[test]
    fn ordinary_writes_fail_closed_on_unreadable_or_ambiguous_stores() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("servers.json");
        let mut store = ServerStore::load(Some(path.clone()));
        let profile = ServerProfile::direct("Existing", endpoint("https://example.com"));
        store.add_and_select(&profile)?;
        let duplicate = serde_json::to_vec(&StoreFile {
            servers: vec![profile.clone(), profile.clone()],
            last_used: None,
        })?;
        for invalid in [duplicate, b"{".to_vec()] {
            std::fs::write(&path, &invalid)?;
            assert_eq!(store.select(LOCAL_ID).unwrap_err().to_string(), UNREADABLE);
            assert_eq!(store.last_used(), Some(profile.id.as_str()));
            assert_eq!(std::fs::read(&path)?, invalid);
        }
        let lock = path.with_extension("ssh.lock");
        std::fs::remove_file(&lock)?;
        std::fs::create_dir(lock)?;
        assert_eq!(store.remove(&profile).unwrap_err().to_string(), UNSAVED);
        assert_eq!(store.servers(), &[profile]);
        Ok(())
    }

    #[cfg(feature = "ssh")]
    #[test]
    fn competing_ssh_handoffs_reuse_the_original_keychain_entry() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("servers.json");
        let first =
            ServerStore::handoff_ssh(&path, ssh_target(), Some("Original".into()), |_| Ok(()))?
                .selection?;
        std::thread::scope(|scope| {
            let attempts: Vec<_> = (0..6)
                .map(|_| {
                    scope.spawn(|| {
                        ServerStore::handoff_ssh(
                            &path,
                            ssh_target(),
                            Some("Another name".into()),
                            |_| Ok(()),
                        )
                    })
                })
                .collect();
            for attempt in attempts {
                let handoff = attempt.join().unwrap().unwrap();
                let profile = handoff.selection.unwrap();
                let store = handoff.store;
                assert_eq!(profile, first);
                assert_eq!(profile.keychain_url(), first.keychain_url());
                assert_eq!(store.servers(), std::slice::from_ref(&first));
            }
        });
        let loaded = ServerStore::load(Some(path));
        assert_eq!(loaded.last_used(), Some(first.id.as_str()));
        assert_eq!(loaded.servers(), &[first]);
        Ok(())
    }

    #[cfg(feature = "ssh")]
    #[test]
    fn conflicting_ssh_settings_and_damaged_registries_are_preserved() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("servers.json");
        let mut store = ServerStore::load(Some(path.clone()));
        let mut profile =
            ServerStore::handoff_ssh(&path, ssh_target(), None, |_| Ok(()))?.apply(&mut store)?;
        let before = std::fs::read(&path)?;
        let different = SshTarget {
            tls: true,
            ..ssh_target()
        };
        assert!(
            ServerStore::handoff_ssh(&path, different, None, |_| panic!("unexpected key write"))
                .is_err()
        );
        assert_eq!(std::fs::read(&path)?, before);
        profile.id = uuid::Uuid::new_v4().to_string();
        store.add_and_select(&profile)?;
        let duplicate = std::fs::read(&path)?;
        for invalid in [duplicate, b"{".to_vec()] {
            std::fs::write(&path, &invalid)?;
            assert!(
                ServerStore::handoff_ssh(&path, ssh_target(), None, |_| panic!(
                    "unexpected key write"
                ))
                .is_err()
            );
            assert_eq!(std::fs::read(&path)?, invalid);
        }
        Ok(())
    }

    #[cfg(feature = "ssh")]
    #[test]
    fn ssh_profiles_serialize() {
        let profile = ServerProfile {
            id: "s".into(),
            name: "Remote".into(),
            kind: ServerKind::Ssh {
                target: SshTarget {
                    destination: "me@box".into(),
                    remote_port: 18789,
                    ssh_port: None,
                    identity_file: None,
                    tls: true,
                },
                tls: TlsTrust::System,
            },
        };
        let json = serde_json::to_value(&profile).unwrap();
        assert_eq!(json["kind"], "ssh");
        assert_eq!(
            serde_json::from_value::<ServerProfile>(json).unwrap(),
            profile
        );
        assert_eq!(profile.address(), "ssh me@box → port 18789");
    }
}
