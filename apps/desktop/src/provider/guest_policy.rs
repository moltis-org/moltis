//! Wire types and fail-closed guest control checks shared by the desktop actions.
use {
    moltis_client::protocol::{HelloOk, scopes},
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
};

pub(super) fn admin_connection(hello: &HelloOk) -> Option<String> {
    let admin = hello
        .auth
        .as_ref()?
        .scopes
        .iter()
        .any(|s| s == scopes::ADMIN);
    let methods = &hello.features.methods;
    (admin
        && !hello.server.conn_id.is_empty()
        && [
            "sessions.switch",
            "guest.status",
            "guest.observe",
            "guest.takeControl",
            "guest.returnControl",
        ]
        .iter()
        .all(|name| methods.iter().any(|m| m == *name)))
    .then(|| hello.server.conn_id.clone())
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Binding {
    pub(super) epoch: u64,
    pub(super) server: u64,
    pub(super) profile: String,
    pub(super) connection: String,
    pub(super) session: String,
    pub(super) selection: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(super) enum Action {
    Watch,
    Close,
    Take,
    Return,
    Setup,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Command {
    pub(super) action: Action,
    pub(super) binding: Binding,
    pub(super) generation: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Owner {
    Agent,
    Human,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Phase {
    Stopped,
    Installing,
    Starting,
    Running,
    Stopping,
    Failed,
    WaitingForMacSlot,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Status {
    pub(super) phase: Phase,
    pub(super) installed: bool,
    pub(super) owner: Option<Owner>,
    pub(super) generation: Option<String>,
    #[serde(rename = "bootID")]
    pub(super) boot_id: Option<String>,
    #[serde(default)]
    pub(super) installer_attached: bool,
    #[serde(default)]
    pub(super) setup_open: bool,
    pub(super) request_error: Option<String>,
}

impl Status {
    pub(super) fn running(&self) -> bool {
        self.phase == Phase::Running
            && self.request_error.is_none()
            && self.owner.is_some()
            && self.boot_id.is_some()
            && self.generation.is_some()
            && !self.setup_open
    }

    pub(super) fn permits(&self, action: Action, generation: Option<&str>, local: bool) -> bool {
        self.running()
            && self.generation.as_deref() == generation
            && match action {
                Action::Take => self.owner == Some(Owner::Agent),
                Action::Return => self.owner == Some(Owner::Human),
                Action::Setup => {
                    local && self.installer_attached && self.owner == Some(Owner::Human)
                },
                _ => false,
            }
    }
}

impl Binding {
    pub(super) fn switch_params(&self) -> Value {
        json!({"key":self.session, "include_history":false})
    }

    pub(super) fn params(&self, mut params: Value) -> Value {
        params["expectedSession"] = json!(&self.session);
        params
    }

    pub(super) fn current(
        &self,
        selected: Option<&Self>,
        revision: u64,
        active_revision: u64,
    ) -> bool {
        revision == active_revision && selected == Some(self)
    }
}

#[cfg(test)]
mod tests {
    use {
        crate::provider::guest_policy::{
            Action, Binding, Command, Owner, Status, admin_connection,
        },
        moltis_client::protocol::{HelloOk, Policy},
        serde_json::json,
    };

    #[test]
    fn only_admin_websockets_with_guest_methods_are_offered() -> anyhow::Result<()> {
        let mut hello: HelloOk = serde_json::from_value(json!({
            "type":"hello-ok","protocol":4,"server":{"connId":"one","version":"test"},
            "features":{"methods":["guest.status","guest.observe","guest.takeControl","guest.returnControl","sessions.switch"],"events":[]},
            "auth":{"role":"operator","deviceToken":"","scopes":["operator.read","operator.write"]},
            "snapshot":{},"policy":Policy::default()
        }))?;
        assert!(admin_connection(&hello).is_none());
        if let Some(auth) = &mut hello.auth {
            auth.scopes.push("operator.admin".to_owned());
        }
        assert_eq!(admin_connection(&hello).as_deref(), Some("one"));
        hello.features.methods.pop();
        assert!(admin_connection(&hello).is_none());
        hello.auth = None;
        assert!(admin_connection(&hello).is_none());
        Ok(())
    }

    #[test]
    fn stale_binding_and_unknown_inputs_are_rejected() -> anyhow::Result<()> {
        let binding = Binding {
            session: "chat-a".into(),
            selection: 1,
            server: 7,
            profile: "local".into(),
            epoch: 1,
            connection: "socket".into(),
        };
        let cmd: Command =
            serde_json::from_value(json!({"binding":binding,"generation":"g","action":"return"}))?;
        assert_eq!(cmd.action, Action::Return);
        assert_eq!(cmd.generation.as_deref(), Some("g"));
        assert!(cmd.binding.current(Some(&binding), 2, 2));
        assert_eq!(
            binding.switch_params(),
            json!({"key":"chat-a","include_history":false})
        );
        assert_eq!(
            binding.params(json!({"generation":"g"})),
            json!({"expectedSession":"chat-a","generation":"g"})
        );
        assert!(!binding.current(None, 2, 2));
        assert!(!binding.current(Some(&binding), 2, 3));
        for stale in [
            Binding {
                session: "chat-b".into(),
                ..binding.clone()
            },
            Binding {
                selection: 3,
                ..binding.clone()
            },
            Binding {
                profile: "ssh".into(),
                ..binding.clone()
            },
            Binding {
                server: 8,
                ..binding.clone()
            },
            Binding {
                connection: "reconnected".into(),
                ..binding.clone()
            },
            Binding {
                epoch: 2,
                ..binding.clone()
            },
        ] {
            assert!(!binding.current(Some(&stale), 2, 2));
        }
        for value in [
            json!({"action":"humanInput","binding":binding}),
            json!({"action":"setup","binding":binding,"session":"other"}),
            json!({"action":"watch"}),
        ] {
            assert!(serde_json::from_value::<Command>(value).is_err());
        }
        Ok(())
    }

    #[test]
    fn setup_requires_human_control_media_and_current_generation() -> anyhow::Result<()> {
        let mut status: Status = serde_json::from_value(
            json!({"phase":"running","installed":true,"generation":"g","bootID":"boot","owner":"agent"}),
        )?;
        assert!(status.permits(Action::Take, Some("g"), false));
        assert!(!status.permits(Action::Return, Some("g"), true));
        assert!(!status.permits(Action::Setup, Some("g"), true));
        status.owner = Some(Owner::Human);
        assert!(!status.permits(Action::Setup, Some("g"), true));
        status.installer_attached = true;
        assert!(!status.permits(Action::Setup, Some("g"), false));
        assert!(!status.permits(Action::Setup, Some("old"), true));
        assert!(status.permits(Action::Setup, Some("g"), true));
        assert!(status.permits(Action::Return, Some("g"), false));
        status.setup_open = true;
        assert!(!status.running());
        assert!(!status.permits(Action::Return, Some("g"), true));
        assert!(!status.permits(Action::Setup, Some("g"), true));
        Ok(())
    }
}
