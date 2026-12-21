//! Fixed catalog of login-identity agents. Every id, program name, login
//! command, and install recipe comes from this table: RPC params only ever
//! select an entry, they never name a binary or command themselves.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    manage::{
        error::ManageError,
        types::{AuthMethodKind, AuthOption},
    },
    types::AgentTransportKind,
};

/// Sign-in method id for saving a provider API key.
pub const API_KEY_METHOD: &str = "api_key";
/// Sign-in method id for an OAuth flow that may accept a pasted code.
pub const OAUTH_METHOD: &str = "oauth";
/// Sign-in method id for a device-code flow.
pub const DEVICE_AUTH_METHOD: &str = "device_auth";

/// One login identity shared by one or more Moltis external agent kinds.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentId {
    Codex,
    Claude,
    Antigravity,
    Copilot,
    Gemini,
    Kimi,
    Muse,
    Opencode,
    Pi,
    Augment,
    Kiro,
    Openclaw,
    Openhands,
    MinimaxCode,
    Stakpak,
    FastAgent,
}

/// Headless CLI login command for one agent sign-in method.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LoginSpec {
    pub program: &'static str,
    pub args: &'static [&'static str],
    /// Whether the CLI asks for a pasted authorization code.
    pub expects_code: bool,
}

impl AgentId {
    /// Catalog order: subscription-backed agents first, then API-key and
    /// manually configured agents.
    pub const ALL: &'static [Self] = &[
        Self::Codex,
        Self::Claude,
        Self::Antigravity,
        Self::Copilot,
        Self::Gemini,
        Self::Kimi,
        Self::Muse,
        Self::Opencode,
        Self::Pi,
        Self::Augment,
        Self::Kiro,
        Self::Openclaw,
        Self::Openhands,
        Self::MinimaxCode,
        Self::Stakpak,
        Self::FastAgent,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Copilot => "copilot",
            Self::Gemini => "gemini",
            Self::Kimi => "kimi",
            Self::Antigravity => "antigravity",
            Self::Muse => "muse",
            Self::Opencode => "opencode",
            Self::Pi => "pi",
            Self::Augment => "augment",
            Self::Kiro => "kiro",
            Self::Openclaw => "openclaw",
            Self::Openhands => "openhands",
            Self::MinimaxCode => "minimax-code",
            Self::Stakpak => "stakpak",
            Self::FastAgent => "fast-agent",
        }
    }

    #[must_use]
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Copilot => "GitHub Copilot",
            Self::Gemini => "Gemini",
            Self::Kimi => "Kimi",
            Self::Antigravity => "Antigravity",
            Self::Muse => "Muse Code",
            Self::Opencode => "OpenCode",
            Self::Pi => "Pi",
            Self::Augment => "Augment",
            Self::Kiro => "Kiro",
            Self::Openclaw => "OpenClaw",
            Self::Openhands => "OpenHands",
            Self::MinimaxCode => "MiniMax Code",
            Self::Stakpak => "Stakpak",
            Self::FastAgent => "fast-agent",
        }
    }

    /// External agent kinds (ACP and native) that run under this identity.
    #[must_use]
    pub fn kinds(self) -> &'static [AgentTransportKind] {
        use AgentTransportKind as K;
        match self {
            Self::Claude => &[K::AcpClaude, K::ClaudeCode],
            Self::Codex => &[K::AcpCodex, K::Codex],
            Self::Copilot => &[K::AcpCopilot],
            Self::Gemini => &[K::AcpGemini],
            Self::Kimi => &[K::AcpKimi],
            Self::Antigravity => &[K::AcpAntigravity],
            Self::Muse => &[K::AcpMuse],
            Self::Opencode => &[K::AcpOpencode, K::Opencode],
            Self::Pi => &[K::AcpPi, K::PiAgent],
            Self::Augment => &[K::AcpAugment],
            Self::Kiro => &[K::AcpKiro],
            Self::Openclaw => &[K::AcpOpenclaw],
            Self::Openhands => &[K::AcpOpenhands],
            Self::MinimaxCode => &[K::AcpMinimaxCode],
            Self::Stakpak => &[K::AcpStakpak],
            Self::FastAgent => &[K::AcpFastAgent],
        }
    }

    /// The identity that owns `kind`, if any (the generic `acp` kind has none).
    #[must_use]
    pub fn for_kind(kind: AgentTransportKind) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|agent| agent.kinds().contains(&kind))
    }

    /// Programs that must all be present for the agent to count as installed:
    /// the ACP adapter plus the CLI used for sign-in where they differ.
    #[must_use]
    pub fn programs(self) -> &'static [&'static str] {
        match self {
            Self::Claude => &["claude-agent-acp", "claude"],
            Self::Codex => &["codex-acp", "codex"],
            Self::Copilot => &["copilot"],
            Self::Gemini => &["gemini"],
            Self::Kimi => &["kimi"],
            Self::Antigravity => &["agy"],
            Self::Muse => &["muse"],
            Self::Opencode => &["opencode"],
            Self::Pi => &["pi-acp", "pi"],
            Self::Augment => &["auggie"],
            Self::Kiro => &["kiro-cli"],
            Self::Openclaw => &["openclaw"],
            Self::Openhands => &["openhands"],
            Self::MinimaxCode => &["mcode"],
            Self::Stakpak => &["stakpak"],
            Self::FastAgent => &["fast-agent-acp"],
        }
    }

    /// CLI probed with `--version`. Only set for agents whose CLI is known to
    /// print a version and exit (ACP adapters may instead wait on stdin).
    #[must_use]
    pub fn version_program(self) -> Option<&'static str> {
        match self {
            Self::Claude => Some("claude"),
            Self::Codex => Some("codex"),
            Self::Copilot => Some("copilot"),
            Self::Gemini => Some("gemini"),
            Self::Kimi => Some("kimi"),
            Self::Opencode => Some("opencode"),
            Self::Pi => Some("pi"),
            _ => None,
        }
    }

    /// Subscription this agent can sign in with from a phone, for clients
    /// that list memberships. `None` for agents only usable with API keys or
    /// manual host setup.
    #[must_use]
    pub fn membership(self) -> Option<&'static str> {
        match self {
            Self::Codex => Some("ChatGPT Plus/Pro"),
            Self::Claude => Some("Claude Pro/Max"),
            Self::Antigravity => Some("Google AI Pro/Ultra"),
            Self::Copilot => Some("GitHub Copilot"),
            Self::Kimi => Some("Kimi"),
            Self::Muse => Some("Muse"),
            // Gemini's Google sign-in only runs inside the interactive agent,
            // so from a phone it is API-key only.
            Self::Gemini
            | Self::Opencode
            | Self::Pi
            | Self::Augment
            | Self::Kiro
            | Self::Openclaw
            | Self::Openhands
            | Self::MinimaxCode
            | Self::Stakpak
            | Self::FastAgent => None,
        }
    }

    /// Whether Moltis ships a pinned install recipe for this agent on the
    /// current platform.
    #[must_use]
    pub fn installable(self) -> bool {
        cfg!(unix)
            && matches!(
                self,
                Self::Claude
                    | Self::Codex
                    | Self::Copilot
                    | Self::Gemini
                    | Self::Kimi
                    | Self::Opencode
                    | Self::Pi
            )
    }

    #[must_use]
    pub fn login_hint(self) -> &'static str {
        match self {
            Self::Claude => {
                "Sign in with your Claude account, or save an Anthropic API key. On the host: `claude auth login`."
            },
            Self::Codex => {
                "Sign in with ChatGPT using a device code, or save an OpenAI API key. On the host: `codex login --device-auth`."
            },
            Self::Copilot => {
                "Sign in with GitHub using a device code, or save a GitHub token with Copilot access. On the host: `copilot login`."
            },
            Self::Gemini => {
                "Save a Gemini API key, or sign in with Google on the host: run `gemini` once."
            },
            Self::Kimi => "Sign in with Kimi, or save a Kimi API key. On the host: `kimi login`.",
            Self::Antigravity => {
                "Install the standalone Antigravity CLI (`agy`) on the gateway host, preferably in ~/.local/bin (an IDE launcher named `agy` may not support ACP; check `agy acp --help`). Then sign in with Google, or run `agy acp --login` on the host."
            },
            Self::Muse => {
                "Install the Muse Code CLI (`muse`) on the gateway host, then sign in with Muse or save a Muse API key. On the host: `muse login`."
            },
            Self::Opencode => "Save a provider API key, or run `opencode auth login` on the host.",
            Self::Pi => "Save a provider API key, or run `pi` on the host and use /login.",
            Self::Augment => "Install `auggie` on the host and run `auggie login`.",
            Self::Kiro => "Install `kiro-cli` on the host and run `kiro-cli login`.",
            Self::Openclaw => "Install OpenClaw on the host and run `openclaw onboard`.",
            Self::Openhands => {
                "Install the OpenHands CLI on the host and run `openhands` once to configure a provider."
            },
            Self::MinimaxCode => {
                "Install `@minimax-ai/code` on the host and run `mcode` once to sign in."
            },
            Self::Stakpak => "Install `stakpak` on the host and run `stakpak login`.",
            Self::FastAgent => {
                "Install fast-agent on the host and configure provider keys in fastagent.secrets.yaml."
            },
        }
    }

    /// Supported headless sign-in methods.
    #[must_use]
    pub fn auth_methods(self) -> Vec<AuthOption> {
        let cli = |id: &str, name: &str, description: &str, kind| AuthOption {
            id: id.to_owned(),
            name: name.to_owned(),
            description: Some(description.to_owned()),
            kind,
        };
        let api_key = |provider: &str| {
            let env_var = self.api_key_label();
            AuthOption {
                id: API_KEY_METHOD.to_owned(),
                name: format!("Use {provider} API key"),
                description: Some(format!("Saves {env_var} privately on the gateway host.")),
                kind: AuthMethodKind::ApiKey,
            }
        };
        match self {
            Self::Claude => vec![
                cli(
                    OAUTH_METHOD,
                    "Sign in with Claude",
                    "Uses your Claude subscription. Open the link, then paste the code shown.",
                    AuthMethodKind::OAuth,
                ),
                api_key("Anthropic"),
            ],
            Self::Codex => vec![
                cli(
                    DEVICE_AUTH_METHOD,
                    "Sign in with ChatGPT",
                    "Uses your ChatGPT plan. Shows a one-time code to approve.",
                    AuthMethodKind::DeviceCode,
                ),
                api_key("OpenAI"),
            ],
            Self::Copilot => vec![
                cli(
                    DEVICE_AUTH_METHOD,
                    "Sign in with GitHub",
                    "Uses your Copilot subscription. Shows a one-time GitHub code.",
                    AuthMethodKind::DeviceCode,
                ),
                api_key("GitHub"),
            ],
            // Gemini has no headless login subcommand: its OAuth flow runs inside
            // the interactive agent, so piping a "code" to it would hand a
            // phone-supplied prompt to an agent that can run shell tools.
            // Offer only the API key; Google sign-in stays a host login hint.
            Self::Gemini => vec![api_key("Gemini")],
            Self::Kimi => vec![
                cli(
                    DEVICE_AUTH_METHOD,
                    "Sign in with Kimi",
                    "Starts Kimi device-code sign-in.",
                    AuthMethodKind::DeviceCode,
                ),
                api_key("Kimi"),
            ],
            // `agy acp --login` is Antigravity's dedicated sign-in mode, not
            // the interactive agent. It expects no pasted code; submit is
            // refused unless the CLI itself asks for one.
            Self::Antigravity => vec![cli(
                OAUTH_METHOD,
                "Sign in with Google",
                "Uses your Google AI plan. Opens Antigravity sign-in.",
                AuthMethodKind::OAuth,
            )],
            Self::Muse => vec![
                cli(
                    OAUTH_METHOD,
                    "Sign in with Muse",
                    "Starts `muse login` on the gateway host, then paste the code shown.",
                    AuthMethodKind::OAuth,
                ),
                api_key("Muse"),
            ],
            Self::Opencode => vec![
                api_key("Anthropic, OpenAI or Gemini"),
                cli(
                    OAUTH_METHOD,
                    "Run OpenCode login",
                    "Starts `opencode auth login` on the gateway host.",
                    AuthMethodKind::OAuth,
                ),
            ],
            Self::Pi => vec![api_key("Anthropic, OpenAI or Gemini")],
            Self::Augment
            | Self::Kiro
            | Self::Openclaw
            | Self::Openhands
            | Self::MinimaxCode
            | Self::Stakpak
            | Self::FastAgent => Vec::new(),
        }
    }

    /// Finds `method_id` among this agent's supported methods.
    pub fn auth_method(self, method_id: &str) -> Result<AuthOption, ManageError> {
        self.auth_methods()
            .into_iter()
            .find(|method| method.id == method_id)
            .ok_or(ManageError::UnsupportedMethod)
    }

    /// Label for the API key input, naming the variable the key is saved as.
    #[must_use]
    pub fn api_key_label(self) -> &'static str {
        match self {
            Self::Claude => "ANTHROPIC_API_KEY",
            Self::Codex => "OPENAI_API_KEY",
            Self::Copilot => "GITHUB_TOKEN",
            Self::Gemini => "GEMINI_API_KEY",
            Self::Kimi => "KIMI_API_KEY",
            Self::Antigravity => "GEMINI_API_KEY",
            Self::Muse => "MUSE_API_KEY",
            Self::Opencode | Self::Pi => "ANTHROPIC_API_KEY, OPENAI_API_KEY or GEMINI_API_KEY",
            Self::Augment => "AUGMENT_SESSION_AUTH",
            Self::Stakpak => "STAKPAK_API_KEY",
            Self::Kiro | Self::Openclaw | Self::Openhands | Self::MinimaxCode | Self::FastAgent => {
                "API key"
            },
        }
    }

    /// Environment variable an API key is saved as. For multi-provider agents
    /// the provider is inferred from the key prefix.
    #[must_use]
    pub fn api_key_env_var(self, value: &str) -> &'static str {
        match self {
            Self::Opencode | Self::Pi => {
                let value = value.trim();
                if value.starts_with("sk-ant-") {
                    "ANTHROPIC_API_KEY"
                } else if value.starts_with("AIza") {
                    "GEMINI_API_KEY"
                } else if value.starts_with("sk-") {
                    "OPENAI_API_KEY"
                } else {
                    "ANTHROPIC_API_KEY"
                }
            },
            other => other.api_key_label(),
        }
    }

    /// Headless login command for `method_id`, if the method runs a CLI.
    #[must_use]
    pub fn login_spec(self, method_id: &str) -> Option<LoginSpec> {
        let spec = |program, args, expects_code| LoginSpec {
            program,
            args,
            expects_code,
        };
        match (self, method_id) {
            (Self::Claude, OAUTH_METHOD) => Some(spec("claude", &["auth", "login"], true)),
            (Self::Codex, DEVICE_AUTH_METHOD) => {
                Some(spec("codex", &["login", "--device-auth"], false))
            },
            (Self::Copilot, DEVICE_AUTH_METHOD) => Some(spec("copilot", &["login"], false)),
            (Self::Kimi, DEVICE_AUTH_METHOD) => Some(spec("kimi", &["login"], false)),
            (Self::Antigravity, OAUTH_METHOD) => Some(spec("agy", &["acp", "--login"], false)),
            (Self::Muse, OAUTH_METHOD) => Some(spec("muse", &["login"], true)),
            (Self::Opencode, OAUTH_METHOD) => Some(spec("opencode", &["auth", "login"], true)),
            _ => None,
        }
    }
}

impl fmt::Display for AgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AgentId {
    type Err = ManageError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|agent| agent.as_str() == value)
            .ok_or(ManageError::UnknownAgent)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ids_round_trip_through_str_and_serde() {
        for agent in AgentId::ALL {
            assert_eq!(agent.as_str().parse::<AgentId>().unwrap(), *agent);
            let json = serde_json::to_value(agent).unwrap();
            assert_eq!(json, agent.as_str());
        }
        assert!("../claude".parse::<AgentId>().is_err());
        assert!("Claude".parse::<AgentId>().is_err());
        assert!("".parse::<AgentId>().is_err());
    }

    #[test]
    fn catalog_has_expected_ids() {
        let ids: Vec<_> = AgentId::ALL.iter().map(|a| a.as_str()).collect();
        assert_eq!(ids, [
            "codex",
            "claude",
            "antigravity",
            "copilot",
            "gemini",
            "kimi",
            "muse",
            "opencode",
            "pi",
            "augment",
            "kiro",
            "openclaw",
            "openhands",
            "minimax-code",
            "stakpak",
            "fast-agent"
        ]);
    }

    #[test]
    fn every_named_kind_maps_to_exactly_one_identity() {
        let mut seen = HashSet::new();
        for agent in AgentId::ALL {
            for kind in agent.kinds() {
                assert!(seen.insert(*kind), "{kind} mapped twice");
                assert_eq!(AgentId::for_kind(*kind), Some(*agent));
            }
        }
        for kind in AgentTransportKind::ALL {
            if *kind == AgentTransportKind::Acp {
                assert_eq!(AgentId::for_kind(*kind), None);
            } else {
                assert!(seen.contains(kind), "{kind} missing from catalog");
            }
        }
    }

    #[test]
    fn claude_and_codex_cover_native_and_acp_kinds() {
        assert_eq!(AgentId::Claude.kinds(), &[
            AgentTransportKind::AcpClaude,
            AgentTransportKind::ClaudeCode
        ]);
        assert_eq!(AgentId::Codex.kinds(), &[
            AgentTransportKind::AcpCodex,
            AgentTransportKind::Codex
        ]);
    }

    #[cfg(unix)]
    #[test]
    fn installable_set_matches_recipes() {
        let installable: Vec<_> = AgentId::ALL
            .iter()
            .filter(|a| a.installable())
            .map(|a| a.as_str())
            .collect();
        assert_eq!(installable, [
            "codex", "claude", "copilot", "gemini", "kimi", "opencode", "pi"
        ]);
    }

    #[test]
    fn every_login_method_has_a_login_spec_and_api_key_methods_do_not() {
        for agent in AgentId::ALL {
            for method in agent.auth_methods() {
                match method.kind {
                    AuthMethodKind::ApiKey => {
                        assert_eq!(method.id, API_KEY_METHOD);
                        assert!(agent.login_spec(&method.id).is_none());
                    },
                    _ => assert!(
                        agent.login_spec(&method.id).is_some(),
                        "{agent} {} has no login spec",
                        method.id
                    ),
                }
            }
        }
    }

    #[test]
    fn auth_method_rejects_unknown_ids() {
        assert!(AgentId::Claude.auth_method("oauth").is_ok());
        assert!(AgentId::Claude.auth_method("device_auth").is_err());
        assert!(AgentId::Pi.auth_method("oauth").is_err());
        assert!(AgentId::Kiro.auth_method("api_key").is_err());
    }

    #[test]
    fn memberships_come_first_and_have_phone_sign_in() {
        let memberships: Vec<_> = AgentId::ALL
            .iter()
            .filter_map(|a| a.membership().map(|m| (a.as_str(), m)))
            .collect();
        assert_eq!(memberships, [
            ("codex", "ChatGPT Plus/Pro"),
            ("claude", "Claude Pro/Max"),
            ("antigravity", "Google AI Pro/Ultra"),
            ("copilot", "GitHub Copilot"),
            ("kimi", "Kimi"),
            ("muse", "Muse"),
        ]);
        for agent in AgentId::ALL.iter().filter(|a| a.membership().is_some()) {
            assert!(
                agent
                    .auth_methods()
                    .iter()
                    .any(|m| m.kind != AuthMethodKind::ApiKey),
                "{agent} membership without a CLI sign-in"
            );
        }
        // The membership block is contiguous at the front (Gemini sits in it
        // as API-key only).
        let last_membership = AgentId::ALL
            .iter()
            .rposition(|a| a.membership().is_some())
            .unwrap();
        assert_eq!(AgentId::ALL[last_membership], AgentId::Muse);
    }

    #[test]
    fn antigravity_and_muse_entries() {
        assert_eq!(AgentId::Antigravity.kinds(), &[
            AgentTransportKind::AcpAntigravity
        ]);
        assert_eq!(AgentId::Muse.kinds(), &[AgentTransportKind::AcpMuse]);
        assert!(!AgentId::Antigravity.installable());
        assert!(!AgentId::Muse.installable());
        assert_eq!(AgentId::Antigravity.programs(), &["agy"]);
        assert_eq!(AgentId::Muse.programs(), &["muse"]);

        let agy = AgentId::Antigravity.login_spec("oauth").unwrap();
        assert_eq!(
            (agy.program, agy.args, agy.expects_code),
            ("agy", &["acp", "--login"][..], false)
        );
        assert!(AgentId::Antigravity.auth_method("api_key").is_err());
        let muse = AgentId::Muse.login_spec("oauth").unwrap();
        assert_eq!(
            (muse.program, muse.args, muse.expects_code),
            ("muse", &["login"][..], true)
        );
        assert_eq!(AgentId::Muse.api_key_env_var("k"), "MUSE_API_KEY");
        assert_eq!(
            AgentId::Codex.auth_methods()[0].name,
            "Sign in with ChatGPT"
        );
        assert!(AgentId::Antigravity.login_hint().contains("~/.local/bin"));
    }

    #[test]
    fn api_key_env_var_infers_provider_for_multi_provider_agents() {
        assert_eq!(AgentId::Claude.api_key_env_var("sk-x"), "ANTHROPIC_API_KEY");
        assert_eq!(AgentId::Pi.api_key_env_var("sk-ant-x"), "ANTHROPIC_API_KEY");
        assert_eq!(AgentId::Pi.api_key_env_var("sk-proj-x"), "OPENAI_API_KEY");
        assert_eq!(AgentId::Opencode.api_key_env_var("AIzaX"), "GEMINI_API_KEY");
        assert_eq!(
            AgentId::Opencode.api_key_env_var("other"),
            "ANTHROPIC_API_KEY"
        );
    }
}
