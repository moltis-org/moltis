//! Demo Mode coding agents: the `external_agents.*` catalog, installs that
//! step through progress messages, and sign-ins (device code, browser code,
//! API key) that finish on their own or on submit, so every state of the
//! Coding Agents views can be explored without a gateway.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use {
    serde::Serialize,
    serde_json::{Value, json},
};

/// Steps an install shows, each for [`INSTALL_STEP`].
const INSTALL_STEPS: [&str; 3] = [
    "Downloading the pinned release…",
    "Verifying the SHA-256 checksum…",
    "Linking into ~/.local/bin…",
];
const INSTALL_STEP: Duration = Duration::from_millis(1200);
/// How long a device-code sign-in waits before the demo "approves" it.
const DEVICE_APPROVAL: Duration = Duration::from_secs(6);
/// Longest code or key accepted, as the gateway's limit.
const MAX_CODE_BYTES: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum MethodKind {
    #[serde(rename = "oauth")]
    OAuth,
    DeviceCode,
    ApiKey,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AuthMethod {
    id: &'static str,
    name: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'static str>,
    kind: MethodKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum InstallPhase {
    Idle,
    Running,
    Failed,
    Succeeded,
}

#[derive(Clone, Debug, Serialize)]
struct Install {
    state: InstallPhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(
    tag = "phase",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
enum Auth {
    InProgress {
        method_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        user_code: Option<String>,
        instructions: String,
        expects_code: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        code_label: Option<String>,
    },
    Succeeded,
}

/// One `ManagedAgent`, as `external_agents.catalog` returns it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Agent {
    id: &'static str,
    name: &'static str,
    kinds: Vec<&'static str>,
    installed: bool,
    installable: bool,
    authenticated: bool,
    membership: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<&'static str>,
    login_hint: &'static str,
    auth_methods: Vec<AuthMethod>,
    install: Install,
    #[serde(skip_serializing_if = "Option::is_none")]
    auth: Option<Auth>,
    #[serde(skip)]
    release: &'static str,
    #[serde(skip)]
    install_started: Option<Instant>,
    #[serde(skip)]
    device_started: Option<Instant>,
}

fn method(
    id: &'static str,
    name: &'static str,
    description: Option<&'static str>,
    kind: MethodKind,
) -> AuthMethod {
    AuthMethod {
        id,
        name,
        description,
        kind,
    }
}

impl Agent {
    fn new(id: &'static str, name: &'static str, kinds: Vec<&'static str>) -> Self {
        Self {
            id,
            name,
            kinds,
            installed: true,
            installable: true,
            authenticated: false,
            membership: None,
            version: None,
            login_hint: "",
            auth_methods: Vec::new(),
            install: Install {
                state: InstallPhase::Idle,
                detail: None,
            },
            auth: None,
            release: "1.0.0",
            install_started: None,
            device_started: None,
        }
    }

    /// Moves a running install or a waiting device-code sign-in on to where
    /// it is at `now`.
    fn advance(&mut self, now: Instant) {
        if let Some(started) = self.install_started {
            let step = now.saturating_duration_since(started).as_millis()
                / INSTALL_STEP.as_millis().max(1);
            match INSTALL_STEPS.get(usize::try_from(step).unwrap_or(usize::MAX)) {
                Some(detail) => self.install.detail = Some((*detail).to_owned()),
                None => {
                    self.install_started = None;
                    self.installed = true;
                    self.version = Some(self.release);
                    self.install = Install {
                        state: InstallPhase::Succeeded,
                        detail: None,
                    };
                },
            }
        }
        if let Some(started) = self.device_started
            && now.saturating_duration_since(started) >= DEVICE_APPROVAL
        {
            self.device_started = None;
            self.authenticated = true;
            self.auth = Some(Auth::Succeeded);
        }
    }
}

/// Demo Mode's coding agents and the chat sessions bound to them.
pub struct DemoExternalAgents {
    agents: Vec<Agent>,
    bindings: HashMap<String, String>,
}

impl Default for DemoExternalAgents {
    fn default() -> Self {
        Self::new()
    }
}

fn param<'a>(params: &'a Value, keys: &[&str]) -> Result<&'a str, String> {
    keys.iter()
        .find_map(|key| params.get(*key).and_then(Value::as_str))
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| format!("missing {}", keys.first().copied().unwrap_or("parameter")))
}

impl DemoExternalAgents {
    /// Memberships first, as the gateway orders them: a signed-in Codex,
    /// Claude waiting for sign-in, Antigravity that must be installed by
    /// hand, Copilot with a device code, then Gemini (API key only) and an
    /// OpenCode install that failed.
    #[must_use]
    pub fn new() -> Self {
        let mut codex = Agent::new("codex", "Codex", vec!["acp-codex", "codex"]);
        codex.authenticated = true;
        codex.membership = Some("ChatGPT Plus/Pro");
        codex.version = Some("0.46.0");
        codex.login_hint = "Sign in with ChatGPT using a device code, or save an OpenAI API key. On the host: `codex login --device-auth`.";
        codex.auth_methods = vec![
            method(
                "chatgpt",
                "Sign in with ChatGPT",
                Some("Use your ChatGPT Plus or Pro plan."),
                MethodKind::DeviceCode,
            ),
            method("openai-api-key", "OpenAI API key", None, MethodKind::ApiKey),
        ];

        let mut claude = Agent::new("claude", "Claude", vec!["acp-claude", "claude-code"]);
        claude.membership = Some("Claude Pro/Max");
        claude.version = Some("2.0.14");
        claude.login_hint = "Sign in with your Claude account, or save an Anthropic API key. On the host: `claude auth login`.";
        claude.auth_methods = vec![
            method(
                "claude-ai",
                "Sign in with Claude",
                Some("Use your Claude Pro or Max plan."),
                MethodKind::OAuth,
            ),
            method(
                "anthropic-api-key",
                "Anthropic API key",
                None,
                MethodKind::ApiKey,
            ),
        ];

        let mut antigravity = Agent::new("antigravity", "Antigravity", vec!["acp-antigravity"]);
        antigravity.installed = false;
        antigravity.installable = false;
        antigravity.membership = Some("Google AI Pro/Ultra");
        antigravity.login_hint = "Install the standalone Antigravity CLI (`agy`) on the gateway host, preferably in ~/.local/bin. Then sign in with Google, or run `agy acp --login` on the host.";
        antigravity.auth_methods = vec![method(
            "google",
            "Sign in with Google",
            None,
            MethodKind::OAuth,
        )];

        let mut copilot = Agent::new("copilot", "GitHub Copilot", vec!["acp-copilot"]);
        copilot.membership = Some("GitHub Copilot");
        copilot.version = Some("0.0.339");
        copilot.login_hint = "Sign in with GitHub using a device code, or save a GitHub token with Copilot access. On the host: `copilot login`.";
        copilot.auth_methods = vec![
            method(
                "github",
                "Sign in with GitHub",
                Some("Enter a one-time code on github.com."),
                MethodKind::DeviceCode,
            ),
            method("github-token", "GitHub token", None, MethodKind::ApiKey),
        ];

        let mut gemini = Agent::new("gemini", "Gemini CLI", vec!["acp-gemini"]);
        gemini.installed = false;
        gemini.release = "0.9.0";
        gemini.login_hint =
            "Save a Gemini API key, or sign in with Google on the host: run `gemini` once.";
        gemini.auth_methods = vec![method(
            "gemini-api-key",
            "Gemini API key",
            None,
            MethodKind::ApiKey,
        )];

        let mut opencode = Agent::new("opencode", "OpenCode", vec!["acp-opencode", "opencode"]);
        opencode.installed = false;
        opencode.release = "1.0.3";
        opencode.login_hint =
            "Save a provider API key, or run `opencode auth login` on the gateway host.";
        opencode.install = Install {
            state: InstallPhase::Failed,
            detail: Some(
                "Download failed: connection reset while fetching opencode-darwin-arm64.zip".into(),
            ),
        };
        opencode.auth_methods = vec![method(
            "provider-api-key",
            "Provider API key",
            None,
            MethodKind::ApiKey,
        )];

        Self {
            agents: vec![codex, claude, antigravity, copilot, gemini, opencode],
            bindings: HashMap::new(),
        }
    }

    fn agent_mut(&mut self, params: &Value) -> Result<&mut Agent, String> {
        let id = param(params, &["id"])?;
        self.agents
            .iter_mut()
            .find(|agent| agent.id == id)
            .ok_or_else(|| format!("unknown agent: {id}"))
    }

    fn json(agent: &Agent) -> Result<Value, String> {
        serde_json::to_value(agent).map_err(|error| error.to_string())
    }

    /// Handles `external_agents.*` as the gateway would at `now`.
    pub fn handle(&mut self, method: &str, params: &Value, now: Instant) -> Result<Value, String> {
        for agent in &mut self.agents {
            agent.advance(now);
        }
        match method {
            "external_agents.catalog" => {
                let agents = serde_json::to_value(&self.agents).map_err(|e| e.to_string())?;
                Ok(json!({ "agents": agents }))
            },
            "external_agents.list" => Ok(Value::Array(self.list())),
            "external_agents.install" => {
                let agent = self.agent_mut(params)?;
                if agent.installed || !agent.installable {
                    return Err(format!("{} cannot be installed from here", agent.name));
                }
                if agent.install.state != InstallPhase::Running {
                    agent.install = Install {
                        state: InstallPhase::Running,
                        detail: Some(INSTALL_STEPS[0].to_owned()),
                    };
                    agent.install_started = Some(now);
                }
                Ok(json!({ "ok": true }))
            },
            "external_agents.auth.start" => {
                let method_id = param(params, &["methodId", "method_id"])?.to_owned();
                let agent = self.agent_mut(params)?;
                start_auth(agent, &method_id, now)?;
                Self::json(agent)
            },
            "external_agents.auth.submit" => {
                let code = param(params, &["code"])?.trim().to_owned();
                let agent = self.agent_mut(params)?;
                if !matches!(
                    agent.auth,
                    Some(Auth::InProgress {
                        expects_code: true,
                        ..
                    })
                ) {
                    return Err(format!("{} is not waiting for a code", agent.name));
                }
                if code.len() > MAX_CODE_BYTES || code.chars().any(char::is_whitespace) {
                    return Err("Enter a valid code or API key.".into());
                }
                agent.authenticated = true;
                agent.auth = Some(Auth::Succeeded);
                Self::json(agent)
            },
            "external_agents.auth.cancel" => {
                let agent = self.agent_mut(params)?;
                agent.auth = None;
                agent.device_started = None;
                Ok(json!({ "ok": true }))
            },
            "external_agents.status" => {
                let key = param(params, &["sessionKey", "session_key"])?;
                let kind = self.bindings.get(key);
                Ok(json!({ "bound": kind.is_some(), "sessionKey": key, "kind": kind }))
            },
            "external_agents.bind" => {
                let key = param(params, &["sessionKey", "session_key"])?.to_owned();
                let kind = param(params, &["kind"])?;
                let installed = self
                    .agents
                    .iter()
                    .any(|agent| agent.installed && agent.kinds.contains(&kind));
                if !installed {
                    return Err(format!("external agent kind is not registered: {kind}"));
                }
                self.bindings.insert(key.clone(), kind.to_owned());
                Ok(json!({ "ok": true, "sessionKey": key, "kind": kind }))
            },
            "external_agents.unbind" => {
                let key = param(params, &["sessionKey", "session_key"])?;
                self.bindings.remove(key);
                Ok(json!({ "ok": true, "sessionKey": key }))
            },
            _ => Err(format!("unknown method: {method}")),
        }
    }

    /// `external_agents.list`: one entry per ACP transport kind.
    fn list(&self) -> Vec<Value> {
        self.agents
            .iter()
            .flat_map(|agent| {
                agent
                    .kinds
                    .iter()
                    .filter(|kind| kind.starts_with("acp-"))
                    .map(move |kind| {
                        json!({
                            "kind": kind,
                            "name": agent.name,
                            "installed": agent.installed,
                            "isAcp": true,
                            "version": agent.version,
                            "membership": agent.membership,
                        })
                    })
            })
            .collect()
    }
}

fn start_auth(agent: &mut Agent, method_id: &str, now: Instant) -> Result<(), String> {
    if !agent.installed {
        return Err(format!("{} is not installed on the gateway", agent.name));
    }
    let kind = agent
        .auth_methods
        .iter()
        .find(|method| method.id == method_id)
        .map(|method| method.kind)
        .ok_or_else(|| format!("unknown sign-in method: {method_id}"))?;
    agent.device_started = None;
    agent.auth = Some(match kind {
        MethodKind::DeviceCode => {
            agent.device_started = Some(now);
            let url = if agent.id == "copilot" {
                "https://github.com/login/device"
            } else {
                "https://auth.openai.com/codex/device"
            };
            Auth::InProgress {
                method_id: method_id.to_owned(),
                url: Some(url.into()),
                user_code: Some("WDJB-MJHT".into()),
                instructions: "Open the sign-in page and enter this one-time code.".into(),
                expects_code: false,
                code_label: None,
            }
        },
        MethodKind::OAuth => Auth::InProgress {
            method_id: method_id.to_owned(),
            url: Some("https://claude.ai/oauth/authorize?code=true&client_id=demo".into()),
            user_code: None,
            instructions:
                "Approve access in your browser, then paste the authorization code it shows.".into(),
            expects_code: true,
            code_label: Some("Authorization code".into()),
        },
        MethodKind::ApiKey => Auth::InProgress {
            method_id: method_id.to_owned(),
            url: None,
            user_code: None,
            instructions: format!(
                "Paste the key {} should use. Moltis stores it privately on the gateway.",
                agent.name
            ),
            expects_code: true,
            code_label: Some("API key".into()),
        },
    });
    Ok(())
}

#[allow(clippy::unwrap_used)]
#[cfg(test)]
mod tests {
    use {
        super::{DEVICE_APPROVAL, DemoExternalAgents, INSTALL_STEP},
        serde_json::{Value, json},
        std::time::{Duration, Instant},
    };

    fn agent(catalog: &Value, id: &str) -> Value {
        catalog["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|agent| agent["id"] == id)
            .cloned()
            .unwrap()
    }

    #[test]
    fn catalog_lists_memberships_first_with_every_demo_state() {
        let mut demo = DemoExternalAgents::new();
        let catalog = demo
            .handle("external_agents.catalog", &json!({}), Instant::now())
            .unwrap();
        let ids: Vec<_> = catalog["agents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|agent| agent["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(ids, [
            "codex",
            "claude",
            "antigravity",
            "copilot",
            "gemini",
            "opencode"
        ]);
        let codex = agent(&catalog, "codex");
        assert_eq!(codex["authenticated"], true);
        assert_eq!(codex["membership"], "ChatGPT Plus/Pro");
        assert_eq!(codex["authMethods"][0]["kind"], "device_code");
        assert_eq!(codex["install"]["state"], "idle");
        assert!(codex.get("auth").is_none());
        let claude = agent(&catalog, "claude");
        assert_eq!(claude["authenticated"], false);
        assert_eq!(claude["authMethods"][0]["kind"], "oauth");
        let antigravity = agent(&catalog, "antigravity");
        assert_eq!(antigravity["installable"], false);
        assert!(antigravity["loginHint"].as_str().unwrap().contains("agy"));
        let gemini = agent(&catalog, "gemini");
        assert_eq!(gemini["membership"], Value::Null);
        let opencode = agent(&catalog, "opencode");
        assert_eq!(opencode["install"]["state"], "failed");
        assert!(opencode["install"]["detail"].is_string());
    }

    #[test]
    fn install_steps_through_progress_then_succeeds() {
        let mut demo = DemoExternalAgents::new();
        let start = Instant::now();
        let id = json!({"id": "opencode"});
        demo.handle("external_agents.install", &id, start).unwrap();
        let running = demo
            .handle("external_agents.catalog", &json!({}), start + INSTALL_STEP)
            .unwrap();
        let opencode = agent(&running, "opencode");
        assert_eq!(opencode["install"]["state"], "running");
        assert_eq!(
            opencode["install"]["detail"],
            "Verifying the SHA-256 checksum…"
        );
        assert_eq!(opencode["installed"], false);
        let done = demo
            .handle(
                "external_agents.catalog",
                &json!({}),
                start + INSTALL_STEP * 3 + Duration::from_millis(1),
            )
            .unwrap();
        let opencode = agent(&done, "opencode");
        assert_eq!(opencode["install"]["state"], "succeeded");
        assert_eq!(opencode["installed"], true);
        assert_eq!(opencode["version"], "1.0.3");
        assert!(demo.handle("external_agents.install", &id, start).is_err());
        assert!(
            demo.handle(
                "external_agents.install",
                &json!({"id": "antigravity"}),
                start
            )
            .is_err()
        );
    }

    #[test]
    fn device_code_sign_in_completes_after_approval() {
        let mut demo = DemoExternalAgents::new();
        let start = Instant::now();
        let started = demo
            .handle(
                "external_agents.auth.start",
                &json!({"id": "copilot", "methodId": "github"}),
                start,
            )
            .unwrap();
        assert_eq!(started["auth"]["phase"], "in_progress");
        assert_eq!(started["auth"]["userCode"], "WDJB-MJHT");
        assert_eq!(started["auth"]["url"], "https://github.com/login/device");
        assert_eq!(started["auth"]["expectsCode"], false);
        let later = demo
            .handle(
                "external_agents.catalog",
                &json!({}),
                start + DEVICE_APPROVAL,
            )
            .unwrap();
        let copilot = agent(&later, "copilot");
        assert_eq!(copilot["authenticated"], true);
        assert_eq!(copilot["auth"]["phase"], "succeeded");
    }

    #[test]
    fn code_and_api_key_sign_ins_validate_and_cancel() {
        let mut demo = DemoExternalAgents::new();
        let now = Instant::now();
        let claude = json!({"id": "claude"});
        assert!(
            demo.handle(
                "external_agents.auth.submit",
                &json!({"id": "claude", "code": "x"}),
                now
            )
            .is_err()
        );
        let started = demo
            .handle(
                "external_agents.auth.start",
                &json!({"id": "claude", "methodId": "claude-ai"}),
                now,
            )
            .unwrap();
        assert_eq!(started["auth"]["expectsCode"], true);
        assert_eq!(started["auth"]["codeLabel"], "Authorization code");
        assert!(
            demo.handle(
                "external_agents.auth.submit",
                &json!({"id": "claude", "code": "has space"}),
                now
            )
            .is_err()
        );
        demo.handle("external_agents.auth.cancel", &claude, now)
            .unwrap();
        let catalog = demo
            .handle("external_agents.catalog", &json!({}), now)
            .unwrap();
        assert!(agent(&catalog, "claude").get("auth").is_none());

        let key = demo
            .handle(
                "external_agents.auth.start",
                &json!({"id": "claude", "methodId": "anthropic-api-key"}),
                now,
            )
            .unwrap();
        assert_eq!(key["auth"]["codeLabel"], "API key");
        assert!(key["auth"].get("url").is_none());
        let done = demo
            .handle(
                "external_agents.auth.submit",
                &json!({"id": "claude", "code": "sk-ant-demo"}),
                now,
            )
            .unwrap();
        assert_eq!(done["authenticated"], true);
        assert_eq!(done["auth"]["phase"], "succeeded");
        assert!(
            demo.handle(
                "external_agents.auth.start",
                &json!({"id": "antigravity", "methodId": "google"}),
                now
            )
            .is_err()
        );
        assert!(
            demo.handle(
                "external_agents.auth.start",
                &json!({"id": "claude", "methodId": "nope"}),
                now
            )
            .is_err()
        );
    }

    #[test]
    fn list_and_session_binding() {
        let mut demo = DemoExternalAgents::new();
        let now = Instant::now();
        let list = demo
            .handle("external_agents.list", &json!({}), now)
            .unwrap();
        let kinds: Vec<_> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["kind"].as_str().unwrap())
            .collect();
        assert!(kinds.contains(&"acp-claude"));
        assert!(!kinds.contains(&"claude-code"));
        let session = json!({"sessionKey": "main"});
        let status = demo
            .handle("external_agents.status", &session, now)
            .unwrap();
        assert_eq!(status["bound"], false);
        demo.handle(
            "external_agents.bind",
            &json!({"sessionKey": "main", "kind": "acp-claude"}),
            now,
        )
        .unwrap();
        let status = demo
            .handle("external_agents.status", &session, now)
            .unwrap();
        assert_eq!(status["kind"], "acp-claude");
        assert!(
            demo.handle(
                "external_agents.bind",
                &json!({"sessionKey": "main", "kind": "acp-antigravity"}),
                now
            )
            .is_err()
        );
        demo.handle("external_agents.unbind", &session, now)
            .unwrap();
        let status = demo
            .handle("external_agents.status", &session, now)
            .unwrap();
        assert_eq!(status["bound"], false);
        assert!(
            demo.handle("external_agents.nope", &json!({}), now)
                .unwrap_err()
                .contains("unknown method")
        );
    }
}
