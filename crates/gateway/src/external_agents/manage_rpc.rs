//! RPC handlers for agent install and headless sign-in:
//! `external_agents.catalog`, `external_agents.install`, and
//! `external_agents.auth.{start,submit,cancel}`, plus the
//! `external_agents.changed` event forwarder.

use std::sync::{Arc, Weak};

use {
    moltis_external_agents::manage::{AgentId, AgentManager, ManageError},
    moltis_service_traits::{ServiceError, ServiceResult},
    secrecy::SecretString,
    serde::{Deserialize, de::DeserializeOwned},
    serde_json::Value,
    tokio::sync::{OnceCell, broadcast::error::RecvError},
};

use crate::{
    broadcast::{BroadcastOpts, broadcast},
    state::GatewayState,
};

/// Event pushed whenever an agent's install or sign-in state changes.
pub(crate) const CHANGED_EVENT: &str = "external_agents.changed";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IdParams {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AuthStartParams {
    id: String,
    method_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AuthSubmitParams {
    id: String,
    code: SecretString,
}

/// Parses params without echoing values (which may hold a secret) into the
/// error message.
fn parse<T: DeserializeOwned>(params: Value) -> Result<T, ServiceError> {
    serde_json::from_value(params).map_err(|_| ServiceError::from("invalid params"))
}

fn agent_id(id: &str) -> Result<AgentId, ServiceError> {
    id.parse().map_err(manage_error)
}

fn manage_error(error: ManageError) -> ServiceError {
    ServiceError::from(error.to_string())
}

fn to_value<T: serde::Serialize>(value: &T) -> ServiceResult {
    serde_json::to_value(value).map_err(|error| ServiceError::from(error.to_string()))
}

pub(super) async fn catalog(manager: &AgentManager) -> ServiceResult {
    Ok(serde_json::json!({ "agents": to_value(&manager.catalog().await)? }))
}

pub(super) fn install(manager: &AgentManager, params: Value) -> ServiceResult {
    let params: IdParams = parse(params)?;
    manager
        .start_install(agent_id(&params.id)?)
        .map_err(manage_error)?;
    Ok(serde_json::json!({ "ok": true }))
}

pub(super) async fn auth_start(manager: &AgentManager, params: Value) -> ServiceResult {
    let params: AuthStartParams = parse(params)?;
    let agent = manager
        .start_auth(agent_id(&params.id)?, &params.method_id)
        .await
        .map_err(manage_error)?;
    to_value(&agent)
}

pub(super) async fn auth_submit(manager: &AgentManager, params: Value) -> ServiceResult {
    let params: AuthSubmitParams = parse(params)?;
    let agent = manager
        .submit_auth(agent_id(&params.id)?, params.code)
        .await
        .map_err(manage_error)?;
    to_value(&agent)
}

pub(super) fn auth_cancel(manager: &AgentManager, params: Value) -> ServiceResult {
    let params: IdParams = parse(params)?;
    manager.cancel_auth(agent_id(&params.id)?);
    Ok(serde_json::json!({ "ok": true }))
}

/// Text shown instead of sign-in details to clients that cannot complete a
/// sign-in themselves.
pub(crate) const REDACTED_INSTRUCTIONS: &str = "Sign-in in progress on the gateway.";

/// Removes sign-in links, device codes, and any CLI-derived text from a
/// catalog or agent payload, for clients that cannot complete a sign-in
/// themselves (read-only scope). Anyone holding a device code could approve
/// it with their own account and capture the host agent.
pub(crate) fn redact_sign_in_secrets(value: &mut Value) {
    let redact_agent = |agent: &mut Value| {
        let Some(auth) = agent.get_mut("auth").and_then(Value::as_object_mut) else {
            return;
        };
        auth.remove("url");
        auth.remove("userCode");
        if auth.contains_key("instructions") {
            auth.insert(
                "instructions".to_owned(),
                Value::String(REDACTED_INSTRUCTIONS.to_owned()),
            );
        }
        if auth.contains_key("message") {
            auth.insert(
                "message".to_owned(),
                Value::String("Sign-in failed on the gateway.".to_owned()),
            );
        }
    };
    if let Some(agents) = value.get_mut("agents").and_then(Value::as_array_mut) {
        agents.iter_mut().for_each(redact_agent);
    } else if let Some(agent) = value.get_mut("agent") {
        redact_agent(agent);
    } else {
        redact_agent(value);
    }
}

/// Forwards manager change notifications as `external_agents.changed`
/// events once the gateway state exists.
pub(super) fn spawn_change_broadcaster(
    manager: AgentManager,
    gateway: &Arc<OnceCell<Arc<GatewayState>>>,
) {
    let gateway: Weak<OnceCell<Arc<GatewayState>>> = Arc::downgrade(gateway);
    let mut changes = manager.subscribe();
    tokio::spawn(async move {
        loop {
            let agent_id = match changes.recv().await {
                Ok(agent_id) => agent_id,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            let Some(gateway) = gateway.upgrade() else {
                break;
            };
            let Some(state) = gateway.get().cloned() else {
                continue;
            };
            let agent = manager.agent(agent_id).await;
            let Ok(agent) = serde_json::to_value(&agent) else {
                continue;
            };
            broadcast(
                &state,
                CHANGED_EVENT,
                serde_json::json!({ "agent": agent }),
                BroadcastOpts::default(),
            )
            .await;
        }
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::time::Duration;

    use {moltis_external_agents::manage::AgentHost, secrecy::ExposeSecret};

    use super::*;

    fn manager(data_dir: &std::path::Path) -> AgentManager {
        AgentManager::with_timeouts(
            AgentHost {
                home: None,
                data_dir: data_dir.to_path_buf(),
                search_path: std::ffi::OsString::from("/nonexistent"),
                inherit_env: false,
            },
            Duration::from_secs(5),
            Duration::from_secs(60),
        )
    }

    #[tokio::test]
    async fn catalog_wraps_agents() {
        let dir = tempfile::tempdir().unwrap();
        let value = catalog(&manager(dir.path())).await.unwrap();
        let agents = value["agents"].as_array().unwrap();
        assert_eq!(agents.len(), AgentId::ALL.len());
        assert_eq!(agents[0]["id"], "codex");
        assert_eq!(
            agents[0]["kinds"],
            serde_json::json!(["acp-codex", "codex"])
        );
        assert_eq!(agents[0]["membership"], "ChatGPT Plus/Pro");
        assert_eq!(agents[1]["id"], "claude");
        assert_eq!(agents[2]["id"], "antigravity");
        let pi = agents.iter().find(|a| a["id"] == "pi").unwrap();
        assert!(pi["membership"].is_null());
    }

    #[tokio::test]
    async fn rejects_unknown_ids_and_bad_params() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        for params in [
            serde_json::json!({ "id": "/bin/sh" }),
            serde_json::json!({ "id": "claude; rm -rf /" }),
        ] {
            let error = install(&manager, params).unwrap_err().to_string();
            assert!(error.contains("unknown external agent id"), "{error}");
        }
        let error = install(&manager, serde_json::json!({}))
            .unwrap_err()
            .to_string();
        assert_eq!(error, "invalid params");
        let error = install(
            &manager,
            serde_json::json!({ "id": "claude", "script": "x" }),
        )
        .unwrap_err()
        .to_string();
        assert_eq!(error, "invalid params");
    }

    #[tokio::test]
    async fn api_key_flow_over_rpc_shapes() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager(dir.path());
        let started = auth_start(
            &manager,
            serde_json::json!({ "id": "codex", "methodId": "api_key" }),
        )
        .await
        .unwrap();
        assert_eq!(started["auth"]["phase"], "in_progress");
        assert_eq!(started["auth"]["expectsCode"], true);
        assert_eq!(started["auth"]["codeLabel"], "OPENAI_API_KEY");

        // A malformed submit never echoes the secret.
        let error = auth_submit(
            &manager,
            serde_json::json!({ "id": "codex", "code": 12345, "extra": "sk-secret" }),
        )
        .await
        .unwrap_err()
        .to_string();
        assert_eq!(error, "invalid params");

        let done = auth_submit(
            &manager,
            serde_json::json!({ "id": "codex", "code": "sk-proj-abc" }),
        )
        .await
        .unwrap();
        assert_eq!(done["auth"]["phase"], "succeeded");
        assert_eq!(done["authenticated"], true);
        let saved = manager
            .saved_env_for_kind(moltis_external_agents::AgentTransportKind::Codex)
            .await
            .into_pairs();
        assert_eq!(saved[0].1.expose_secret(), "sk-proj-abc");

        assert_eq!(
            auth_cancel(&manager, serde_json::json!({ "id": "codex" })).unwrap(),
            serde_json::json!({ "ok": true })
        );
    }

    #[test]
    fn redacts_links_and_codes_in_every_payload_shape() {
        let code = "ABCD-1234";
        let in_progress = serde_json::json!({
            "phase": "in_progress", "methodId": "device_auth",
            "url": "https://github.com/login/device", "userCode": code,
            "instructions": format!("Open https://github.com/login/device and enter {code}"),
            "expectsCode": false, "codeLabel": "Authorization code"
        });
        let failed = serde_json::json!({
            "phase": "failed",
            "message": format!("code {code} expired at https://github.com/login/device"),
        });
        let assert_clean = |value: &Value| {
            let text = value.to_string();
            assert!(!text.contains(code), "{text}");
            assert!(!text.contains("://"), "{text}");
            assert!(!text.contains("github.com"), "{text}");
        };
        for auth in [in_progress, failed] {
            let mut list =
                serde_json::json!({ "agents": [{ "id": "copilot", "auth": auth.clone() }] });
            redact_sign_in_secrets(&mut list);
            assert_clean(&list);
            assert!(list["agents"][0]["auth"]["phase"].is_string());

            let mut event = serde_json::json!({ "agent": { "auth": auth.clone() } });
            redact_sign_in_secrets(&mut event);
            assert_clean(&event);

            let mut single = serde_json::json!({ "auth": auth });
            redact_sign_in_secrets(&mut single);
            assert_clean(&single);
        }
    }
}
