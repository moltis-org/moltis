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

// Serde also accepts positional arrays for structs. Only object replies
// belong to this protocol.
fn response<'a, T: Deserialize<'a>>(value: &'a Value) -> Option<T> {
    T::deserialize(value.as_object()?).ok()
}

#[derive(Deserialize)]
struct SessionKey<'a> {
    key: &'a str,
}

#[derive(Deserialize)]
struct SwitchReply<'a> {
    #[serde(borrow)]
    entry: SwitchedSession<'a>,
}

#[derive(Deserialize)]
struct SwitchedSession<'a> {
    id: &'a str,
    // Flatten requires an object even for this nested entry.
    #[serde(flatten, borrow)]
    session: SessionKey<'a>,
}

// Only the selected sessions.list row needs to be private. Other rows may
// legitimately be channel sessions. Unit fields require an explicit JSON
// null, unlike Option which would also accept missing privacy metadata.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PrivateSession<'a> {
    id: &'a str,
    archived: bool,
    active_channel: bool,
    replying: bool,
    #[serde(rename = "channelBinding")]
    _channel_binding: (),
    #[serde(rename = "externalAgentKind")]
    _external_agent_kind: (),
    #[serde(rename = "externalSessionId")]
    _external_session_id: (),
}

fn private_id<'a>(sessions: &'a Value, key: &str) -> Option<&'a str> {
    let mut selected = None;
    for row in sessions.as_array()? {
        if response::<SessionKey>(row)?.key != key {
            continue;
        }
        let entry = response::<PrivateSession>(row)?;
        if selected.is_some()
            || entry.id.trim().is_empty()
            || entry.archived
            || entry.active_channel
            || entry.replying
        {
            return None;
        }
        selected = Some(entry.id);
    }
    selected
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
        let switched = response::<SwitchReply>(switch)
            .ok_or_else(|| anyhow::anyhow!("Invalid session switch reply"))?;
        ensure!(
            switched.entry.session.key == key
                && switched.entry.id == self.session_id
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

#[derive(Deserialize)]
struct PermissionReply {
    ok: bool,
    version: u32,
    screen_recording: bool,
    accessibility: bool,
}

pub(super) fn ready(reply: &Value) -> bool {
    response::<PermissionReply>(reply).is_some_and(|permissions| {
        permissions.ok
            && permissions.version == 1
            && permissions.screen_recording
            && permissions.accessibility
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendReply<'a> {
    ok: bool,
    run_id: &'a str,
    #[serde(default)]
    queued: bool,
    #[serde(default)]
    rejected: bool,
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
                && response::<SendReply>(reply).is_some_and(|ack| {
                    ack.ok && !ack.run_id.trim().is_empty() && !ack.queued && !ack.rejected
                }),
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
    fn switch_requires_a_named_entry_and_list_checks_only_the_selected_chat() -> anyhow::Result<()>
    {
        let other = json!({"key":"other","channelBinding":{"channel":"teams"}});
        let list = json!([other, private()]);
        let target = Target::new(&list, "a").context("private chat alongside channel")?;
        target.validate_session(
            &list,
            &json!({"entry":{"key":"a","id":"original","version":3},"history":[]}),
            "a",
        )?;
        for invalid in [
            json!({}),
            json!({"entry":{"id":"original"}}),
            json!({"entry":{"key":"a"}}),
            json!({"entry":{"id":"original","key":"other"}}),
            json!({"entry":["original","a"]}),
            json!([{"id":"original","key":"a"}]),
        ] {
            assert!(target.validate_session(&list, &invalid, "a").is_err());
        }
        let mut malformed = private();
        malformed["id"] = json!(" ");
        assert!(Target::new(&json!([malformed]), "a").is_none());
        assert!(Target::new(&json!([private(), {"key":"a"}]), "a").is_none());
        for value in [json!({}), json!([]), json!(""), json!(false)] {
            let mut bound = private();
            bound["channelBinding"] = value;
            assert!(Target::new(&json!([bound]), "a").is_none());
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
    fn require_guest_permissions_and_unambiguous_run_acknowledgement() -> anyhow::Result<()> {
        let hello = json!({"ok":true,"version":1,"screen_recording":true,"accessibility":true});
        assert!(ready(&hello));
        assert!(ready(
            &json!({"ok":true,"version":1,"screen_recording":true,
            "accessibility":true,"width":1280,"height":800,"scale":2})
        ));
        assert!(!ready(&json!([true, 1, true, true])));
        let mut unknown = hello.clone();
        unknown["version"] = json!(2);
        assert!(!ready(&unknown));
        for key in ["ok", "version", "screen_recording", "accessibility"] {
            let mut denied = hello.clone();
            denied.as_object_mut().context("guest hello")?.remove(key);
            assert!(!ready(&denied));
            for invalid in [Value::Null, json!(false), json!("true")] {
                denied[key] = invalid;
                assert!(!ready(&denied));
            }
        }
        let ack = json!({"ok":true,"runId":"test"});

        for (key, val) in [
            ("queued", json!(true)),
            ("rejected", json!(true)),
            ("queued", Value::Null),
            ("rejected", Value::Null),
            ("runId", json!(1)),
            ("runId", json!("  ")),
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
        let mut pending = Delivery::AwaitingAck;
        for invalid in [
            json!({"ok":true}),
            json!({"runId":"test"}),
            json!([true, "test", false, false]),
        ] {
            assert!(pending.acknowledge(&invalid).is_err());
            assert_eq!(pending, Delivery::AwaitingAck);
        }
        pending.acknowledge(&json!({"ok":true,"runId":"test","queued":false,"rejected":false}))?;
        assert_eq!(pending, Delivery::Accepted);
        Ok(())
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
