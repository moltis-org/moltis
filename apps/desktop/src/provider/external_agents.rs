//! Coding agents (ACP) plumbing for the Luau views: live
//! `external_agents.changed` updates published on the provider topic, the
//! delayed `timer` replies the views poll with while an install or sign-in
//! runs, and routing ACP choices from the chat model picker to the chat mod.

use std::{collections::BTreeMap, time::Duration};

use {
    moonframe::Handle,
    serde_json::{Map, Value, json},
};

use crate::data_conv::json_to_data;

/// Gateway event sent whenever a managed agent's install or sign-in changes.
pub(crate) const CHANGED_EVENT: &str = "external_agents.changed";

/// Model picker choice ids that stand for an ACP agent, not a model:
/// `acp-agent:<transport kind>`. The chat mod adds them to the picker.
pub(crate) const ACP_CHOICE_PREFIX: &str = "acp-agent:";

/// Agents kept from events; the gateway catalog has about twenty.
const MAX_TRACKED: usize = 64;

/// Bounds of a view's delayed `timer` reply.
const MIN_TIMER: Duration = Duration::from_millis(200);
const MAX_TIMER: Duration = Duration::from_secs(60);

/// The latest `external_agents.changed` payload per agent, each tagged with
/// the revision it arrived at, so a view applies only what it has not seen.
#[derive(Debug, Default)]
pub struct AgentUpdates {
    revision: u64,
    agents: BTreeMap<String, (u64, Value)>,
}

impl AgentUpdates {
    /// Records the `{ agent }` payload of an `external_agents.changed` event.
    /// Returns whether it was a well-formed agent.
    pub fn record(&mut self, payload: &Value) -> bool {
        let Some(agent) = payload.get("agent").filter(|agent| agent.is_object()) else {
            return false;
        };
        let Some(id) = agent
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            return false;
        };
        if !self.agents.contains_key(id) && self.agents.len() >= MAX_TRACKED {
            return false;
        }
        self.revision += 1;
        self.agents
            .insert(id.to_owned(), (self.revision, agent.clone()));
        true
    }

    /// Forgets the agents of the previous server. The revision keeps rising
    /// so a view never mistakes a new server's update for one it applied.
    pub fn clear(&mut self) {
        self.agents.clear();
    }

    /// `{ revision, agents: [{ seq, agent }] }`, oldest first.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut agents: Vec<_> = self.agents.values().collect();
        agents.sort_by_key(|(seq, _)| *seq);
        json!({
            "revision": self.revision,
            "agents": agents
                .into_iter()
                .map(|(seq, agent)| json!({ "seq": seq, "agent": agent }))
                .collect::<Vec<_>>(),
        })
    }
}

/// The ACP transport kind a model picker choice stands for, if any.
#[must_use]
pub(crate) fn acp_choice(value: &str) -> Option<&str> {
    value
        .strip_prefix(ACP_CHOICE_PREFIX)
        .filter(|kind| !kind.is_empty())
}

/// How long a `{ timer, after_ms }` request waits, clamped.
#[must_use]
fn timer_delay(after_ms: u64) -> Duration {
    Duration::from_millis(after_ms).clamp(MIN_TIMER, MAX_TIMER)
}

/// Handles the messages this module owns. Returns `true` when the message
/// was fully handled; a plain model choice also continues to the provider's
/// own `setting` handler, after the chat mod hears about it.
pub(super) fn route(host: &Handle, from: &str, obj: &Map<String, Value>) -> bool {
    if let Some(name) = obj.get("timer").and_then(Value::as_str)
        && let Some(after_ms) = obj.get("after_ms").and_then(Value::as_u64)
    {
        let (host, origin) = (host.clone(), host.origin());
        let (to, reply) = (from.to_owned(), json!({ "timer": name }));
        let delay = timer_delay(after_ms);
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            host.send_to_origin(origin, &to, json_to_data(&reply));
        });
        return true;
    }
    if obj.get("setting").and_then(Value::as_str) != Some("model") {
        return false;
    }
    let Some(value) = obj.get("value").and_then(Value::as_str) else {
        return false;
    };
    if let Some(kind) = acp_choice(value) {
        host.send("chat", json_to_data(&json!({ "acp_select": kind })));
        return true;
    }
    host.send("chat", json_to_data(&json!({ "model_selected": value })));
    false
}

#[cfg(test)]
mod tests {
    use {
        super::{AgentUpdates, MAX_TRACKED, acp_choice, timer_delay},
        serde_json::json,
        std::time::Duration,
    };

    #[test]
    fn records_latest_agent_per_id_in_arrival_order() {
        let mut updates = AgentUpdates::default();
        assert!(updates.record(&json!({"agent": {"id": "codex", "authenticated": false}})));
        assert!(updates.record(&json!({"agent": {"id": "claude", "installed": true}})));
        assert!(updates.record(&json!({"agent": {"id": "codex", "authenticated": true}})));
        let published = updates.to_json();
        assert_eq!(published["revision"], 3);
        let agents = published["agents"].as_array().cloned().unwrap_or_default();
        assert_eq!(agents.len(), 2);
        assert_eq!(agents[0]["agent"]["id"], "claude");
        assert_eq!(agents[0]["seq"], 2);
        assert_eq!(agents[1]["agent"]["id"], "codex");
        assert_eq!(agents[1]["agent"]["authenticated"], true);
        assert_eq!(agents[1]["seq"], 3);
    }

    #[test]
    fn rejects_malformed_payloads_and_bounds_the_map() {
        let mut updates = AgentUpdates::default();
        for bad in [
            json!(null),
            json!({}),
            json!({"agent": "codex"}),
            json!({"agent": {"name": "Codex"}}),
            json!({"agent": {"id": ""}}),
        ] {
            assert!(!updates.record(&bad));
        }
        assert_eq!(updates.to_json()["revision"], 0);
        for index in 0..MAX_TRACKED {
            assert!(updates.record(&json!({"agent": {"id": format!("a{index}")}})));
        }
        assert!(!updates.record(&json!({"agent": {"id": "one-too-many"}})));
        assert!(updates.record(&json!({"agent": {"id": "a0", "installed": true}})));
    }

    #[test]
    fn clearing_keeps_the_revision_rising() {
        let mut updates = AgentUpdates::default();
        updates.record(&json!({"agent": {"id": "codex"}}));
        updates.clear();
        assert_eq!(updates.to_json()["agents"], json!([]));
        updates.record(&json!({"agent": {"id": "claude"}}));
        assert_eq!(updates.to_json()["revision"], 2);
    }

    #[test]
    fn acp_choices_and_timer_bounds() {
        assert_eq!(acp_choice("acp-agent:acp-codex"), Some("acp-codex"));
        assert_eq!(acp_choice("acp-agent:"), None);
        assert_eq!(acp_choice("anthropic::claude-sonnet"), None);
        assert_eq!(timer_delay(0), Duration::from_millis(200));
        assert_eq!(timer_delay(1500), Duration::from_millis(1500));
        assert_eq!(timer_delay(u64::MAX), Duration::from_secs(60));
    }
}
