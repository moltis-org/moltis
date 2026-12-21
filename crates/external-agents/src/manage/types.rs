//! Wire types for `external_agents.catalog` / `install` / `auth.*` RPCs and
//! the `external_agents.changed` event. All payloads are camelCase JSON.

use serde::{Deserialize, Serialize};

use crate::{manage::catalog::AgentId, types::AgentTransportKind};

/// Maximum byte length of a status, failure, or instruction string sent to
/// clients. Subprocess output is untrusted and can be arbitrarily long.
pub const MAX_DETAIL_BYTES: usize = 512;

/// Maximum byte length of a pasted authorization code or API key.
pub const MAX_AUTH_CODE_BYTES: usize = 2048;

/// Interaction shape of a sign-in method, so clients know which UI to show.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum AuthMethodKind {
    /// Opens an OAuth URL in the user's browser; may also accept a pasted code.
    #[serde(rename = "oauth")]
    OAuth,
    /// Device authorization flow: a short one-time code entered on a URL.
    #[serde(rename = "device_code")]
    DeviceCode,
    /// Prompts the user for a provider API key.
    #[serde(rename = "api_key")]
    ApiKey,
}

/// One way the user can sign an agent in.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthOption {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub kind: AuthMethodKind,
}

/// Stage of an install job.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallPhase {
    #[default]
    Idle,
    Running,
    Failed,
    Succeeded,
}

/// Current install state for one agent.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallStatus {
    pub state: InstallPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl InstallStatus {
    #[must_use]
    pub fn running(detail: impl Into<String>) -> Self {
        Self {
            state: InstallPhase::Running,
            detail: Some(truncate_detail(detail.into())),
        }
    }

    #[must_use]
    pub fn failed(detail: impl Into<String>) -> Self {
        Self {
            state: InstallPhase::Failed,
            detail: Some(truncate_detail(detail.into())),
        }
    }

    #[must_use]
    pub fn succeeded() -> Self {
        Self {
            state: InstallPhase::Succeeded,
            detail: None,
        }
    }
}

/// Current phase of a host-level headless sign-in.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "phase",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AuthState {
    /// Sign-in started and awaits user action.
    InProgress {
        method_id: String,
        /// Allowlisted sign-in or verification URL to open on the phone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        /// One-time device code (e.g. `ABCD-1234`) to enter at `url`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user_code: Option<String>,
        instructions: String,
        /// When true the client shows an input to send via `auth.submit`.
        expects_code: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code_label: Option<String>,
    },
    /// The attempt failed and can be retried.
    Failed { message: String },
    /// The agent is signed in.
    Succeeded,
}

impl AuthState {
    #[must_use]
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            message: truncate_detail(message.into()),
        }
    }

    #[must_use]
    pub fn is_in_progress(&self) -> bool {
        matches!(self, Self::InProgress { .. })
    }

    /// Whether the active sign-in has asked the user for a code or key.
    #[must_use]
    pub fn expects_code(&self) -> bool {
        matches!(self, Self::InProgress {
            expects_code: true,
            ..
        })
    }
}

/// Status and controls for one login-identity agent on the gateway host.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedAgent {
    pub id: AgentId,
    pub name: String,
    /// Moltis external agent kinds this login identity covers.
    pub kinds: Vec<AgentTransportKind>,
    pub installed: bool,
    pub installable: bool,
    pub authenticated: bool,
    /// Subscription this agent signs in with (e.g. "Claude Pro/Max"), or
    /// `null` for agents only usable with API keys or manual host setup.
    pub membership: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub login_hint: String,
    pub auth_methods: Vec<AuthOption>,
    pub install: InstallStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<AuthState>,
}

/// Truncates `text` on a UTF-8 char boundary to [`MAX_DETAIL_BYTES`].
#[must_use]
pub fn truncate_detail(text: String) -> String {
    truncate_bytes(text, MAX_DETAIL_BYTES)
}

pub(crate) fn truncate_bytes(mut text: String, max: usize) -> String {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn auth_state_serializes_with_phase_tag_and_camel_case_fields() {
        let state = AuthState::InProgress {
            method_id: "api_key".into(),
            url: None,
            user_code: Some("ABCD-1234".into()),
            instructions: "Paste".into(),
            expects_code: true,
            code_label: Some("ANTHROPIC_API_KEY".into()),
        };
        let json = serde_json::to_value(&state).unwrap();
        assert_eq!(json["phase"], "in_progress");
        assert_eq!(json["methodId"], "api_key");
        assert_eq!(json["userCode"], "ABCD-1234");
        assert_eq!(json["expectsCode"], true);
        assert_eq!(json["codeLabel"], "ANTHROPIC_API_KEY");
        assert!(json.get("url").is_none());

        let json = serde_json::to_value(AuthState::failed("nope")).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"phase": "failed", "message": "nope"})
        );
        let json = serde_json::to_value(AuthState::Succeeded).unwrap();
        assert_eq!(json, serde_json::json!({"phase": "succeeded"}));
    }

    #[test]
    fn auth_method_kind_wire_names() {
        assert_eq!(
            serde_json::to_value(AuthMethodKind::OAuth).unwrap(),
            "oauth"
        );
        assert_eq!(
            serde_json::to_value(AuthMethodKind::DeviceCode).unwrap(),
            "device_code"
        );
        assert_eq!(
            serde_json::to_value(AuthMethodKind::ApiKey).unwrap(),
            "api_key"
        );
    }

    #[test]
    fn install_status_wire_shape() {
        let json = serde_json::to_value(InstallStatus::running("step")).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"state": "running", "detail": "step"})
        );
        let json = serde_json::to_value(InstallStatus::default()).unwrap();
        assert_eq!(json, serde_json::json!({"state": "idle"}));
    }

    #[test]
    fn truncate_detail_respects_char_boundaries() {
        let long = "é".repeat(MAX_DETAIL_BYTES);
        let out = truncate_detail(long);
        assert!(out.len() <= MAX_DETAIL_BYTES);
        assert!(out.chars().all(|c| c == 'é'));
    }
}
