//! A guest turn is authorized for one private session and one Watch panel.
//! The wire request has no way to choose a different route, agent or tool.
use {
    anyhow::{Result, ensure},
    moltis_client::protocol::HelloOk,
    secrecy::{ExposeSecret, SecretString},
    serde::Deserialize,
    serde_json::{Value, json},
};

use crate::provider::guest_policy::{Binding, Status, admin_connection};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Turn {
    token: String,
    message: SecretString,
}

#[derive(Clone)]
pub(super) struct Target {
    pub(super) token: String,
    session_id: String,
}

pub(super) fn supported(hello: &HelloOk) -> bool {
    admin_connection(hello).is_some()
        && ["sessions.list", "guest.send"]
            .iter()
            .all(|method| hello.features.methods.iter().any(|m| m == *method))
}

// The sessions.switch entry omits channelBinding. Require the full, explicit
// sessions.list shape instead of interpreting missing metadata as privacy.
fn private_id<'a>(sessions: &'a Value, key: &str) -> Option<&'a str> {
    let mut matches = sessions
        .as_array()?
        .iter()
        .filter(|e| e["key"].as_str() == Some(key));
    let entry = matches.next()?;
    if matches.next().is_some()
        || entry["archived"] != false
        || entry["activeChannel"] != false
        || entry["replying"] != false
        || !entry.get("channelBinding")?.is_null()
        || !entry.get("externalAgentKind")?.is_null()
        || !entry.get("externalSessionId")?.is_null()
    {
        return None;
    }
    entry["id"].as_str().filter(|id| !id.is_empty())
}

impl Target {
    pub(super) fn new(sessions: &Value, key: &str) -> Option<Self> {
        Some(Self {
            session_id: private_id(sessions, key)?.to_owned(),
            token: uuid::Uuid::new_v4().to_string(),
        })
    }

    pub(super) fn accepts(&self, turn: &Turn) -> bool {
        self.token == turn.token && !turn.message.expose_secret().trim().is_empty()
    }

    pub(super) fn validate_session(
        &self,
        sessions: &Value,
        switch: &Value,
        key: &str,
    ) -> Result<()> {
        let entry = &switch["entry"];
        ensure!(
            entry["key"] == key
                && entry["id"] == self.session_id
                && private_id(sessions, key) == Some(self.session_id.as_str()),
            "Private chat changed or busy"
        );
        Ok(())
    }
}

impl Turn {
    pub(super) fn params(self, status: &Status, binding: &Binding) -> Result<Value> {
        ensure!(
            status.agent_turn() && !self.message.expose_secret().trim().is_empty(),
            "Guest is unavailable"
        );
        Ok(binding
            .params(json!({"generation":status.generation,"message":self.message.expose_secret()})))
    }
}

pub(super) fn ready(reply: &Value) -> bool {
    reply["ok"] == true
        && reply["version"] == 1
        && reply["screen_recording"] == true
        && reply["accessibility"] == true
}

/// Delivery and screen refresh are independent. A failed status poll cannot
/// revoke a run ID already acknowledged by the gateway.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Delivery {
    WatchOnly,
    Checking,
    PermissionDenied,
    AwaitingAck,
    Accepted,
}

impl Delivery {
    pub(super) fn acknowledge(&mut self, reply: &Value) -> Result<()> {
        ensure!(
            *self == Self::AwaitingAck
                && reply["ok"] == true
                && reply["runId"]
                    .as_str()
                    .is_some_and(|id| !id.trim().is_empty())
                && ["queued", "rejected"]
                    .iter()
                    .all(|key| reply.get(*key).is_none_or(|flag| flag == false)),
            "Guest turn was not accepted"
        );
        *self = Self::Accepted;
        Ok(())
    }

    pub(super) fn failure(self) -> &'static str {
        match self {
            Self::Checking => {
                "Turn not sent. The guest or private chat could not be verified. Refresh Watch."
            },
            Self::PermissionDenied => {
                "Turn not sent. Enable Screen Recording and Accessibility in the guest, then check permissions again."
            },
            Self::AwaitingAck => {
                "Guest turn unconfirmed. Check this chat before sending again. Nothing was retried."
            },
            Self::Accepted => "Watch refresh failed. Check the connection and refresh Watch.",
            Self::WatchOnly => "Guest request failed. Check the connection and refresh Watch.",
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        crate::provider::{
            guest_policy::{Action, Binding, Status},
            guest_turn::{Delivery, Target, Turn, ready, supported},
        },
        anyhow::Context,
        moltis_client::protocol::{HelloOk, Policy},
        serde_json::{Value, json},
    };

    fn private() -> Value {
        json!({"key":"a","id":"original","archived":false,"activeChannel":false,
            "replying":false,"channelBinding":null,"externalAgentKind":null,"externalSessionId":null})
    }

    #[test]
    fn only_private_idle_native_chat_with_same_id_on_switch_and_list() -> anyhow::Result<()> {
        let list = json!([private()]);
        let switched = json!({"entry":{"key":"a","id":"original"}});
        let target = Target::new(&list, "a").context("private session")?;
        target.validate_session(&list, &switched, "a")?;
        assert!(Target::new(&json!([private(), private()]), "a").is_none());
        assert!(target.validate_session(&list, &switched, "b").is_err());
        let mut replaced = private();
        replaced["id"] = json!("recreated");
        assert!(
            target
                .validate_session(&list, &json!({"entry":replaced}), "a")
                .is_err()
        );
        assert!(
            target
                .validate_session(&json!([replaced]), &switched, "a")
                .is_err()
        );
        for field in private().as_object().context("session object")?.keys() {
            let mut invalid = private();
            invalid
                .as_object_mut()
                .context("session object")?
                .remove(field);
            assert!(Target::new(&json!([invalid]), "a").is_none(), "{field}");
            invalid[field] = json!(true);
            assert!(
                target
                    .validate_session(&json!([invalid]), &switched, "a")
                    .is_err(),
                "{field}"
            );
        }
        Ok(())
    }

    #[test]
    fn sending_requires_advertised_methods_and_admin() -> anyhow::Result<()> {
        let mut hello: HelloOk = serde_json::from_value(json!({
            "type":"hello-ok","protocol":4,"server":{"connId":"one","version":"test"},
            "features":{"methods":["guest.status","guest.observe","guest.takeControl","guest.returnControl","sessions.switch","sessions.list","guest.send"],"events":[]},
            "auth":{"role":"operator","deviceToken":"","scopes":["operator.admin"]},
            "snapshot":{},"policy":Policy::default()
        }))?;
        assert!(supported(&hello));
        for method in ["sessions.list", "guest.send", "sessions.switch"] {
            hello.features.methods.retain(|m| m != method);
            assert!(!supported(&hello));
            hello.features.methods.push(method.to_owned());
        }
        hello.auth = None;
        assert!(!supported(&hello));
        Ok(())
    }

    #[test]
    fn scoped_turn_only_transmits_message_session_and_live_generation() -> anyhow::Result<()> {
        let binding = Binding {
            epoch: 1,
            server: 2,
            profile: "server".into(),
            connection: "socket".into(),
            session: "a".into(),
            selection: 3,
        };
        let target = Target::new(&json!([private()]), "a").context("private session")?;
        let prompt = json!({"token":target.token,"message":"dummy task"});
        let turn: Turn = serde_json::from_value(prompt.clone())?;
        assert!(target.accepts(&turn));
        assert!(
            !Target::new(&json!([private()]), "a")
                .context("new private session")?
                .accepts(&turn)
        );
        let blank: Turn = serde_json::from_value(json!({"token":target.token,"message":"  "}))?;
        assert!(!target.accepts(&blank));
        let mut extra = prompt.clone();
        extra["expectedSession"] = json!("b");
        assert!(serde_json::from_value::<Turn>(extra).is_err());
        let generation = uuid::Uuid::new_v4().to_string();
        let live = json!({
            "installed":true,"phase":"running","owner":"agent","setupOpen":false,
            "bootID":uuid::Uuid::new_v4().to_string(),"generation":generation,
            "leaseID":uuid::Uuid::new_v4().to_string(),"supervisorID":uuid::Uuid::new_v4().to_string()
        });
        let status: Status = serde_json::from_value(live.clone())?;
        assert!(status.permits(Action::Send, Some(&generation), false));
        assert!(!status.permits(Action::Send, Some("old"), true));
        assert_eq!(
            turn.params(&status, &binding)?,
            json!({"message":"dummy task","expectedSession":"a","generation":generation})
        );
        for (key, value) in [
            ("owner", json!("human")),
            ("setupOpen", json!(true)),
            ("inputUncertain", json!(true)),
            ("setupOpen", Value::Null),
            ("bootID", json!("malformed")),
            ("phase", json!("stopped")),
            ("installed", json!(false)),
            ("generation", Value::Null),
            ("bootID", Value::Null),
            ("leaseID", json!("")),
            ("supervisorID", Value::Null),
        ] {
            let mut invalid = live.clone();
            invalid[key] = value;
            let changed: Status = serde_json::from_value(invalid)?;
            assert!(!status.same_control(&changed));
            assert!(!changed.permits(Action::Send, Some(&generation), true));
            let fresh: Turn = serde_json::from_value(prompt.clone())?;
            assert!(fresh.params(&changed, &binding).is_err());
        }
        Ok(())
    }

    #[test]
    fn require_guest_permissions_and_unambiguous_run_acknowledgement() {
        let hello = json!({"ok":true,"version":1,"screen_recording":true,"accessibility":true});
        assert!(ready(&hello));
        for key in ["ok", "version", "screen_recording", "accessibility"] {
            let mut denied = hello.clone();
            denied[key] = json!(false);
            assert!(!ready(&denied));
        }
        let ack = json!({"ok":true,"runId":"test"});

        for (key, val) in [
            ("queued", json!(true)),
            ("rejected", json!(true)),
            ("queued", json!("false")),
            ("runId", json!("")),
            ("ok", Value::Null),
        ] {
            let mut rejected = ack.clone();
            rejected[key] = val;
            let mut delivery = Delivery::AwaitingAck;
            assert!(delivery.acknowledge(&rejected).is_err());
            assert_eq!(delivery, Delivery::AwaitingAck);
        }
    }

    #[test]
    fn before_dispatch_refusal_is_never_ambiguous_or_accepted() {
        for mut state in [Delivery::Checking, Delivery::PermissionDenied] {
            assert!(state.failure().contains("not sent"));
            assert!(!state.failure().contains("unconfirmed"));
            assert!(
                state
                    .acknowledge(&json!({"ok":true,"runId":"old"}))
                    .is_err()
            );
        }
        assert!(
            Delivery::PermissionDenied
                .failure()
                .contains("Accessibility")
        );
    }

    #[test]
    fn accepted_turn_survives_failed_watch_refresh() -> anyhow::Result<()> {
        let mut delivery = Delivery::AwaitingAck;
        assert!(delivery.failure().contains("unconfirmed"));
        delivery.acknowledge(&json!({"ok":true,"runId":"test-run"}))?;
        assert_eq!(delivery, Delivery::Accepted);
        assert!(delivery.failure().contains("Watch refresh failed"));
        assert!(!delivery.failure().contains("unconfirmed"));
        assert!(!Delivery::WatchOnly.failure().contains("turn"));
        Ok(())
    }
}
