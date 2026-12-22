//! Passive credential detection and private API-key storage.
//!
//! Saved keys live in `<data_dir>/agent-env/<agent>.env` (directory `0700`,
//! file `0600`) and are injected into the agent's process environment when a
//! session starts. Values are held as [`SecretString`] and never logged.

use std::{
    fmt,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::SystemTime,
};

use secrecy::{ExposeSecret, SecretString};

use crate::manage::{
    catalog::AgentId,
    error::{ManageError, ManageResult},
    types::MAX_AUTH_CODE_BYTES,
};

/// API keys loaded from an agent's private env file. `Debug` is redacted.
#[derive(Default)]
pub struct SavedEnv(Vec<(String, SecretString)>);

impl SavedEnv {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.0.iter().map(|(name, _)| name.as_str()).collect()
    }

    /// Digest of the saved names and values, so callers can tell that the
    /// keys changed (for example to restart an agent process started with an
    /// older key) without keeping a copy of the secrets.
    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash, Hasher};

        let mut hasher = DefaultHasher::new();
        for (name, value) in &self.0 {
            name.hash(&mut hasher);
            value.expose_secret().hash(&mut hasher);
        }
        hasher.finish()
    }

    /// Consumes the keys for injection into a child process environment.
    #[must_use]
    pub fn into_pairs(self) -> Vec<(String, SecretString)> {
        self.0
    }
}

impl fmt::Debug for SavedEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map()
            .entries(self.0.iter().map(|(name, _)| (name, "[REDACTED]")))
            .finish()
    }
}

fn env_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("agent-env")
}

/// Path of `agent`'s private env file under `data_dir`.
#[must_use]
pub fn env_file(data_dir: &Path, agent: AgentId) -> PathBuf {
    env_dir(data_dir).join(format!("{}.env", agent.as_str()))
}

/// Loads `agent`'s saved keys. Missing or unreadable files yield no keys.
#[must_use]
pub fn load_saved_env(data_dir: &Path, agent: AgentId) -> SavedEnv {
    std::fs::read_to_string(env_file(data_dir, agent))
        .map(|text| parse_env(&text))
        .unwrap_or_default()
}

fn parse_env(text: &str) -> SavedEnv {
    SavedEnv(
        text.lines()
            .filter_map(|line| {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    return None;
                }
                let (name, value) = line.split_once('=')?;
                let (name, value) = (name.trim(), value.trim());
                (is_env_name(name) && !value.is_empty())
                    .then(|| (name.to_owned(), SecretString::new(value.to_owned())))
            })
            .collect(),
    )
}

fn is_env_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Validates a pasted API key: trimmed, bounded, printable ASCII only, so it
/// cannot break the env file format.
pub fn validate_api_key(value: &str) -> ManageResult<&str> {
    let cleaned = value.trim();
    if cleaned.is_empty()
        || cleaned.len() > MAX_AUTH_CODE_BYTES
        || !cleaned.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(ManageError::InvalidApiKey);
    }
    Ok(cleaned)
}

/// Saves an API key for `agent`, replacing any previous value of the same
/// variable. Returns the variable name the key was stored as.
pub fn save_api_key(
    data_dir: &Path,
    agent: AgentId,
    value: &SecretString,
) -> ManageResult<&'static str> {
    let cleaned = validate_api_key(value.expose_secret())?;
    let dir = env_dir(data_dir);
    create_private_dir(&dir)?;
    let key_name = agent.api_key_env_var(cleaned);
    let mut existing = load_saved_env(data_dir, agent).into_pairs();
    existing.retain(|(name, _)| name != key_name);
    let mut body = String::new();
    for (name, secret) in &existing {
        body.push_str(name);
        body.push('=');
        body.push_str(secret.expose_secret());
        body.push('\n');
    }
    body.push_str(key_name);
    body.push('=');
    body.push_str(cleaned);
    body.push('\n');
    write_private_file(&dir, &env_file(data_dir, agent), body.as_bytes())
        .map_err(ManageError::WriteEnvFile)?;
    Ok(key_name)
}

#[cfg(unix)]
fn create_private_dir(dir: &Path) -> ManageResult<()> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(ManageError::CreateEnvDir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(ManageError::CreateEnvDir)
}

#[cfg(not(unix))]
fn create_private_dir(dir: &Path) -> ManageResult<()> {
    std::fs::create_dir_all(dir).map_err(ManageError::CreateEnvDir)
}

/// Writes `bytes` to `path` atomically through a `0600` temp file.
fn write_private_file(dir: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    let (tmp_path, mut file) = loop {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!(".tmp.{pid}.{seq}"));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&candidate) {
            Ok(file) => break (candidate, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = (|| {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o600))?;
        }
        std::fs::rename(&tmp_path, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    result
}

/// Environment variables that, when set, mean the agent can authenticate.
#[must_use]
pub fn auth_env_vars(agent: AgentId) -> &'static [&'static str] {
    match agent {
        AgentId::Claude => &["ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN"],
        AgentId::Codex => &["OPENAI_API_KEY"],
        AgentId::Copilot => &["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"],
        AgentId::Gemini => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        AgentId::Kimi => &["KIMI_API_KEY", "MOONSHOT_API_KEY"],
        AgentId::Antigravity => &["GEMINI_API_KEY"],
        AgentId::Muse => &["MUSE_API_KEY"],
        AgentId::Opencode | AgentId::Pi => {
            &["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GEMINI_API_KEY"]
        },
        AgentId::Augment => &["AUGMENT_SESSION_AUTH"],
        AgentId::Stakpak => &["STAKPAK_API_KEY"],
        AgentId::Kiro
        | AgentId::Openclaw
        | AgentId::Openhands
        | AgentId::MinimaxCode
        | AgentId::FastAgent => &[],
    }
}

fn env_dir_or(
    env_lookup: &impl Fn(&str) -> Option<String>,
    var: &str,
    fallback: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    env_lookup(var)
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .or_else(fallback)
}

/// Standard credential files the agent's own CLI writes after sign-in.
#[must_use]
pub fn credential_files(
    agent: AgentId,
    home: Option<&Path>,
    env_lookup: &impl Fn(&str) -> Option<String>,
) -> Vec<PathBuf> {
    let Some(home) = home else {
        return match agent {
            AgentId::Codex => env_dir_or(env_lookup, "CODEX_HOME", || None)
                .map(|dir| vec![dir.join("auth.json")])
                .unwrap_or_default(),
            _ => Vec::new(),
        };
    };
    let xdg_config = || {
        env_dir_or(env_lookup, "XDG_CONFIG_HOME", || Some(home.join(".config")))
            .unwrap_or_else(|| home.join(".config"))
    };
    match agent {
        AgentId::Claude => vec![
            home.join(".claude").join(".credentials.json"),
            home.join(".claude").join("credentials.json"),
        ],
        AgentId::Codex => {
            let dir = env_dir_or(env_lookup, "CODEX_HOME", || Some(home.join(".codex")))
                .unwrap_or_else(|| home.join(".codex"));
            vec![dir.join("auth.json")]
        },
        AgentId::Copilot => {
            let cfg = xdg_config();
            vec![
                cfg.join("gh").join("hosts.yml"),
                cfg.join("github-copilot").join("hosts.json"),
                cfg.join("github-copilot").join("apps.json"),
                home.join(".copilot").join("config.json"),
            ]
        },
        AgentId::Gemini => vec![home.join(".gemini").join("oauth_creds.json")],
        AgentId::Antigravity => vec![
            home.join(".gemini")
                .join("antigravity")
                .join("credentials.json"),
            home.join(".gemini").join("oauth_creds.json"),
        ],
        AgentId::Muse => vec![home.join(".muse").join("credentials.json")],
        AgentId::Kimi => {
            let kimi_code = env_dir_or(env_lookup, "KIMI_CODE_HOME", || {
                Some(home.join(".kimi-code"))
            })
            .unwrap_or_else(|| home.join(".kimi-code"));
            vec![
                kimi_code.join("credentials").join("kimi-code.json"),
                home.join(".kimi").join("credentials.json"),
                home.join(".kimi").join("config.toml"),
            ]
        },
        AgentId::Opencode => {
            let data = env_dir_or(env_lookup, "XDG_DATA_HOME", || {
                Some(home.join(".local").join("share"))
            })
            .unwrap_or_else(|| home.join(".local").join("share"));
            vec![data.join("opencode").join("auth.json")]
        },
        AgentId::Pi => vec![home.join(".pi").join("agent").join("auth.json")],
        AgentId::Augment => vec![home.join(".augment").join("session.json")],
        AgentId::Kiro
        | AgentId::Openclaw
        | AgentId::Openhands
        | AgentId::MinimaxCode
        | AgentId::Stakpak
        | AgentId::FastAgent => Vec::new(),
    }
}

fn non_empty_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// Passive, non-interactive check for whether `agent` holds credentials:
/// a saved key, an auth environment variable, or the CLI's credential files.
#[must_use]
pub fn is_authenticated_in(
    agent: AgentId,
    home: Option<&Path>,
    data_dir: &Path,
    env_lookup: impl Fn(&str) -> Option<String>,
) -> bool {
    if !load_saved_env(data_dir, agent).is_empty() {
        return true;
    }
    if auth_env_vars(agent)
        .iter()
        .any(|name| env_lookup(name).is_some_and(|value| !value.trim().is_empty()))
    {
        return true;
    }
    if credential_files(agent, home, &env_lookup)
        .iter()
        .any(|path| non_empty_file(path))
    {
        return true;
    }
    agent == AgentId::Claude && home.is_some_and(|home| claude_oauth_account_digest(home).is_some())
}

/// Snapshot of credential state, used to notice a CLI finishing sign-in even
/// when it keeps running (for example an interactive TUI).
///
/// Dedicated credential files are tracked by size and modification time.
/// Claude's `~/.claude.json` is a general settings file (MCP servers,
/// preferences, …), so only its `oauthAccount` entry is tracked: editing a
/// setting while a sign-in waits must not look like a completed sign-in.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CredentialFingerprint {
    files: Vec<(PathBuf, Option<(u64, Option<SystemTime>)>)>,
    claude_oauth_account: Option<u64>,
}

impl CredentialFingerprint {
    #[must_use]
    pub fn capture(
        agent: AgentId,
        home: Option<&Path>,
        env_lookup: &impl Fn(&str) -> Option<String>,
    ) -> Self {
        let files = credential_files(agent, home, env_lookup)
            .into_iter()
            .map(|path| {
                let meta = std::fs::metadata(&path)
                    .ok()
                    .filter(|meta| meta.is_file() && meta.len() > 0)
                    .map(|meta| (meta.len(), meta.modified().ok()));
                (path, meta)
            })
            .collect();
        let claude_oauth_account = match (agent, home) {
            (AgentId::Claude, Some(home)) => claude_oauth_account_digest(home),
            _ => None,
        };
        Self {
            files,
            claude_oauth_account,
        }
    }

    /// Whether any tracked credential is present.
    #[must_use]
    pub fn has_credentials(&self) -> bool {
        self.claude_oauth_account.is_some() || self.files.iter().any(|(_, meta)| meta.is_some())
    }
}

/// Digest of the `oauthAccount` object in `~/.claude.json`, or `None` when
/// the file is missing, unreadable, or holds no account.
fn claude_oauth_account_digest(home: &Path) -> Option<u64> {
    use std::hash::{DefaultHasher, Hash, Hasher};

    let text = std::fs::read_to_string(home.join(".claude.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let account = value
        .get("oauthAccount")
        .filter(|account| !account.is_null())?;
    let mut hasher = DefaultHasher::new();
    account.to_string().hash(&mut hasher);
    Some(hasher.finish())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn saved_env_fingerprint_tracks_key_changes() {
        let data = tempfile::tempdir().unwrap();
        let empty = load_saved_env(data.path(), AgentId::Codex).fingerprint();
        save_api_key(
            data.path(),
            AgentId::Codex,
            &SecretString::new("sk-a".into()),
        )
        .unwrap();
        let first = load_saved_env(data.path(), AgentId::Codex).fingerprint();
        assert_ne!(empty, first);
        assert_eq!(
            first,
            load_saved_env(data.path(), AgentId::Codex).fingerprint()
        );
        save_api_key(
            data.path(),
            AgentId::Codex,
            &SecretString::new("sk-b".into()),
        )
        .unwrap();
        assert_ne!(
            first,
            load_saved_env(data.path(), AgentId::Codex).fingerprint()
        );
    }

    #[test]
    fn claude_settings_edits_do_not_look_like_sign_in() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".claude.json");
        std::fs::write(&config, r#"{"theme":"dark"}"#).unwrap();
        let before = CredentialFingerprint::capture(AgentId::Claude, Some(home.path()), &no_env);
        assert!(!before.has_credentials());

        std::fs::write(
            &config,
            r#"{"theme":"dark","mcpServers":{"x":{"command":"y"}}}"#,
        )
        .unwrap();
        let settings = CredentialFingerprint::capture(AgentId::Claude, Some(home.path()), &no_env);
        assert_eq!(before, settings);
        assert!(!settings.has_credentials());

        std::fs::write(
            &config,
            r#"{"theme":"dark","oauthAccount":{"emailAddress":"a@b.c"}}"#,
        )
        .unwrap();
        let signed_in = CredentialFingerprint::capture(AgentId::Claude, Some(home.path()), &no_env);
        assert_ne!(settings, signed_in);
        assert!(signed_in.has_credentials());

        // Further settings edits after sign-in keep the same fingerprint.
        std::fs::write(
            &config,
            r#"{"theme":"light","oauthAccount":{"emailAddress":"a@b.c"}}"#,
        )
        .unwrap();
        let edited = CredentialFingerprint::capture(AgentId::Claude, Some(home.path()), &no_env);
        assert_eq!(signed_in, edited);
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn detects_credentials_files_with_temp_home() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        for agent in AgentId::ALL {
            assert!(
                !is_authenticated_in(*agent, Some(home.path()), data.path(), no_env),
                "{agent} should start unauthenticated"
            );
        }

        let write = |rel: &str, body: &str| {
            let path = home.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        };
        // Empty credential files do not count.
        write(".codex/auth.json", "");
        assert!(!is_authenticated_in(
            AgentId::Codex,
            Some(home.path()),
            data.path(),
            no_env
        ));
        write(".codex/auth.json", "{}");
        assert!(is_authenticated_in(
            AgentId::Codex,
            Some(home.path()),
            data.path(),
            no_env
        ));
        write(".claude.json", r#"{"oauthAccount":{"email":"x"}}"#);
        assert!(is_authenticated_in(
            AgentId::Claude,
            Some(home.path()),
            data.path(),
            no_env
        ));
        write(".gemini/oauth_creds.json", "{}");
        assert!(is_authenticated_in(
            AgentId::Gemini,
            Some(home.path()),
            data.path(),
            no_env
        ));
        write(".config/gh/hosts.yml", "github.com:\n");
        assert!(is_authenticated_in(
            AgentId::Copilot,
            Some(home.path()),
            data.path(),
            no_env
        ));
        assert!(!is_authenticated_in(
            AgentId::Kimi,
            Some(home.path()),
            data.path(),
            no_env
        ));
    }

    #[test]
    fn detects_antigravity_and_muse_credentials() {
        let home = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        let authed = |agent| is_authenticated_in(agent, Some(home.path()), data.path(), no_env);
        assert!(!authed(AgentId::Antigravity));
        assert!(!authed(AgentId::Muse));
        let dir = home.path().join(".gemini/antigravity");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("credentials.json"), "{}").unwrap();
        assert!(authed(AgentId::Antigravity));
        assert!(!authed(AgentId::Gemini));
        std::fs::create_dir_all(home.path().join(".muse")).unwrap();
        std::fs::write(home.path().join(".muse/credentials.json"), "{}").unwrap();
        assert!(authed(AgentId::Muse));

        // The shared Gemini CLI OAuth file also signs Antigravity in.
        let other = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(other.path().join(".gemini")).unwrap();
        std::fs::write(other.path().join(".gemini/oauth_creds.json"), "{}").unwrap();
        assert!(is_authenticated_in(
            AgentId::Antigravity,
            Some(other.path()),
            data.path(),
            no_env
        ));
        assert!(is_authenticated_in(AgentId::Muse, None, data.path(), |k| {
            (k == "MUSE_API_KEY").then(|| "m-key".to_owned())
        }));
        assert!(is_authenticated_in(
            AgentId::Antigravity,
            None,
            data.path(),
            |k| { (k == "GEMINI_API_KEY").then(|| "AIza".to_owned()) }
        ));
    }

    #[test]
    fn detects_env_vars_and_respects_codex_home() {
        let data = tempfile::tempdir().unwrap();
        let codex_home = tempfile::tempdir().unwrap();
        std::fs::write(codex_home.path().join("auth.json"), "{}").unwrap();
        let codex_dir = codex_home.path().to_string_lossy().into_owned();
        assert!(is_authenticated_in(
            AgentId::Codex,
            None,
            data.path(),
            |k| { (k == "CODEX_HOME").then(|| codex_dir.clone()) }
        ));
        assert!(is_authenticated_in(
            AgentId::Copilot,
            None,
            data.path(),
            |k| { (k == "GH_TOKEN").then(|| "ghp_x".to_owned()) }
        ));
        assert!(!is_authenticated_in(
            AgentId::Copilot,
            None,
            data.path(),
            |k| { (k == "GH_TOKEN").then(|| "   ".to_owned()) }
        ));
    }

    #[test]
    fn save_api_key_round_trips_and_replaces_same_variable() {
        let data = tempfile::tempdir().unwrap();
        let name = save_api_key(
            data.path(),
            AgentId::Pi,
            &SecretString::new("sk-ant-first".into()),
        )
        .unwrap();
        assert_eq!(name, "ANTHROPIC_API_KEY");
        save_api_key(
            data.path(),
            AgentId::Pi,
            &SecretString::new("sk-proj-openai".into()),
        )
        .unwrap();
        save_api_key(
            data.path(),
            AgentId::Pi,
            &SecretString::new("  sk-ant-second  ".into()),
        )
        .unwrap();
        let env = load_saved_env(data.path(), AgentId::Pi);
        assert_eq!(env.names(), ["OPENAI_API_KEY", "ANTHROPIC_API_KEY"]);
        let pairs = env.into_pairs();
        assert_eq!(pairs[1].1.expose_secret(), "sk-ant-second");
        assert!(is_authenticated_in(AgentId::Pi, None, data.path(), no_env));
        assert!(!is_authenticated_in(
            AgentId::Codex,
            None,
            data.path(),
            no_env
        ));
    }

    #[test]
    fn rejects_malformed_api_keys() {
        let data = tempfile::tempdir().unwrap();
        for bad in ["", "   ", "a\nB=c", "with space", "tab\tkey", "nul\0"] {
            assert!(
                save_api_key(data.path(), AgentId::Claude, &SecretString::new(bad.into())).is_err(),
                "{bad:?}"
            );
        }
        let huge = "k".repeat(MAX_AUTH_CODE_BYTES + 1);
        assert!(save_api_key(data.path(), AgentId::Claude, &SecretString::new(huge)).is_err());
        assert!(!env_file(data.path(), AgentId::Claude).exists());
    }

    #[cfg(unix)]
    #[test]
    fn api_key_file_and_dir_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let data = tempfile::tempdir().unwrap();
        save_api_key(
            data.path(),
            AgentId::Claude,
            &SecretString::new("sk-ant-secret".into()),
        )
        .unwrap();
        let file_mode = std::fs::metadata(env_file(data.path(), AgentId::Claude))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(file_mode & 0o777, 0o600);
        let dir_mode = std::fs::metadata(data.path().join("agent-env"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(dir_mode & 0o777, 0o700);
        let leftovers: Vec<_> = std::fs::read_dir(data.path().join("agent-env"))
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn saved_env_debug_is_redacted() {
        let env = parse_env("ANTHROPIC_API_KEY=sk-ant-secret\nbad name=x\n# c\nEMPTY=\n");
        let debug = format!("{env:?}");
        assert!(debug.contains("ANTHROPIC_API_KEY"));
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains("sk-ant-secret"));
        assert_eq!(env.names(), ["ANTHROPIC_API_KEY"]);
    }

    #[test]
    fn fingerprint_changes_when_credentials_appear() {
        let home = tempfile::tempdir().unwrap();
        let before = CredentialFingerprint::capture(AgentId::Gemini, Some(home.path()), &no_env);
        std::fs::create_dir_all(home.path().join(".gemini")).unwrap();
        std::fs::write(home.path().join(".gemini/oauth_creds.json"), "{}").unwrap();
        let after = CredentialFingerprint::capture(AgentId::Gemini, Some(home.path()), &no_env);
        assert_ne!(before, after);
    }
}
