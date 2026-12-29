//! Moltis policy for the shared agent catalog. RPC parameters select a
//! supported identity and method, never an arbitrary program or arguments.

use std::{fmt, str::FromStr};

use {
    moonkit_agents::{Agent, Catalog, Entry, Input, Method, Programs},
    serde::{Deserialize, Serialize},
};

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

// Credential and URL policies match exhaustively on this closed set. A new
// upstream Agent must not implicitly enable a sign-in flow on the gateway.
macro_rules! identities {
    ($($id:ident => [$($kind:ident),+]),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum AgentId { $($id),+ }

        impl AgentId {
            pub const ALL: &'static [Self] = &[$(Self::$id),+];

            fn agent(self) -> Agent {
                match self { $(Self::$id => Agent::$id),+ }
            }

            #[must_use]
            pub fn kinds(self) -> &'static [AgentTransportKind] {
                match self { $(Self::$id => &[$(AgentTransportKind::$kind),+]),+ }
            }
        }
    };
}

identities! {
    Codex => [AcpCodex, Codex],
    Claude => [AcpClaude, ClaudeCode],
    Antigravity => [AcpAntigravity],
    Copilot => [AcpCopilot],
    Gemini => [AcpGemini],
    Kimi => [AcpKimi],
    Muse => [AcpMuse],
    Opencode => [AcpOpencode, Opencode],
    Pi => [AcpPi, PiAgent],
    Augment => [AcpAugment],
    Kiro => [AcpKiro],
    Openclaw => [AcpOpenclaw],
    Openhands => [AcpOpenhands],
    MinimaxCode => [AcpMinimaxCode],
    Stakpak => [AcpStakpak],
    FastAgent => [AcpFastAgent],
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
    pub(crate) fn entry(self) -> Option<Entry> {
        Catalog::Moltis.entry(self.agent())
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.agent().name()
    }

    #[must_use]
    pub fn display_name(self) -> &'static str {
        self.entry().map_or(self.as_str(), Entry::display_name)
    }

    /// Default direct ACP command. Generic ACP has no managed identity.
    #[must_use]
    pub fn acp_command(kind: AgentTransportKind) -> Option<moonkit_agents::Command> {
        if !kind.is_acp() {
            return None;
        }
        Self::for_kind(kind)?.entry()?.candidates().next()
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
        match self.entry().map(Entry::programs) {
            Some(Programs::All(names)) => names,
            _ => &[],
        }
    }

    #[must_use]
    pub fn version_program(self) -> Option<&'static str> {
        self.entry().and_then(Entry::version_program)
    }

    #[must_use]
    pub fn membership(self) -> Option<&'static str> {
        self.entry().and_then(Entry::membership)
    }

    #[must_use]
    pub fn installable(self) -> bool {
        cfg!(unix) && self.entry().and_then(Entry::unix_recipe).is_some()
    }

    // Moltis includes host-specific setup and API-key guidance in the phone UI.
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
        self.entry()
            .into_iter()
            .flat_map(Entry::methods)
            .filter_map(|method| self.auth_option(*method))
            .collect()
    }

    // Only offer flows that have a gateway UI and a supported input policy.
    // In particular, Gemini's interactive prompt must never receive login codes.
    fn auth_option(self, method: Method) -> Option<AuthOption> {
        let id = method.id().to_owned();
        let kind = match method {
            Method::ApiKey(_) => {
                let provider = match self {
                    Self::Claude => "Anthropic",
                    Self::Codex => "OpenAI",
                    Self::Copilot => "GitHub",
                    Self::Gemini => "Gemini",
                    Self::Kimi => "Kimi",
                    Self::Muse => "Muse",
                    Self::Opencode | Self::Pi => "Anthropic, OpenAI or Gemini",
                    _ => return None,
                };
                return Some(AuthOption {
                    id,
                    name: format!("Use {provider} API key"),
                    description: Some(format!(
                        "Saves {} privately on the gateway host.",
                        self.api_key_label()
                    )),
                    kind: AuthMethodKind::ApiKey,
                });
            },
            Method::Device(_) => AuthMethodKind::DeviceCode,
            Method::OAuth(..) => AuthMethodKind::OAuth,
            _ => return None,
        };
        let (name, description) = match self {
            Self::Claude => (
                "Sign in with Claude",
                "Uses your Claude subscription. Open the link, then paste the code shown.",
            ),
            Self::Codex => (
                "Sign in with ChatGPT",
                "Uses your ChatGPT plan. Shows a one-time code to approve.",
            ),
            Self::Copilot => (
                "Sign in with GitHub",
                "Uses your Copilot subscription. Shows a one-time GitHub code.",
            ),
            Self::Kimi => ("Sign in with Kimi", "Starts Kimi device-code sign-in."),
            Self::Antigravity => (
                "Sign in with Google",
                "Uses your Google AI plan. Opens Antigravity sign-in.",
            ),
            Self::Muse => (
                "Sign in with Muse",
                "Starts `muse login` on the gateway host, then paste the code shown.",
            ),
            Self::Opencode => (
                "Run OpenCode login",
                "Starts `opencode auth login` on the gateway host.",
            ),
            _ => return None,
        };
        Some(AuthOption {
            id,
            name: name.to_owned(),
            description: Some(description.to_owned()),
            kind,
        })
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
        let method = self
            .entry()?
            .methods()
            .iter()
            .find(|m| m.id() == method_id)?;
        let (command, expects_code) = match method {
            Method::Device(command) => (command, false),
            Method::OAuth(command, input) => (command, *input == Input::Code),
            _ => return None,
        };
        Some(LoginSpec {
            program: command.program,
            args: command.args,
            expects_code,
        })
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

    use crate::manage::catalog::{API_KEY_METHOD, AgentId, AgentTransportKind, AuthMethodKind};

    #[test]
    fn moltis_catalog_matches_local_policy_and_transport_order() {
        let entries = moonkit_agents::Catalog::Moltis.entries();
        assert_eq!(entries.len(), AgentId::ALL.len());
        for (agent, entry) in AgentId::ALL.iter().zip(entries) {
            assert_eq!(agent.entry(), Some(entry));
            assert_eq!(
                agent
                    .kinds()
                    .iter()
                    .map(AgentTransportKind::as_str)
                    .collect::<Vec<_>>(),
                entry.agent().moltis_kinds()
            );
            assert_eq!(
                agent
                    .auth_methods()
                    .iter()
                    .map(|method| method.id.as_str())
                    .collect::<Vec<_>>(),
                entry
                    .methods()
                    .iter()
                    .map(|method| method.id())
                    .collect::<Vec<_>>()
            );
            assert!(!agent.programs().is_empty());
            let command = AgentId::acp_command(agent.kinds()[0]).unwrap();
            assert_eq!(command.program, agent.programs()[0]);
        }
        assert_eq!(
            AgentId::acp_command(AgentTransportKind::AcpGemini)
                .unwrap()
                .args,
            ["--experimental-acp"]
        );
        assert!(AgentId::Gemini.login_spec("oauth").is_none());
        assert!(AgentId::acp_command(AgentTransportKind::ClaudeCode).is_none());
        assert!(AgentId::acp_command(AgentTransportKind::Acp).is_none());
    }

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
