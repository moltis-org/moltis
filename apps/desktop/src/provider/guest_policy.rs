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

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Action {
    Watch,
    Close,
    Take,
    Return,
    Setup,
    Console,
    Install,
    Start,
    Stop,
    CancelInstall,
    Send,
    CheckPermissions,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Command {
    pub(super) action: Action,
    pub(super) turn: Option<crate::provider::guest_turn::Turn>,
    pub(super) revision: u64,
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

#[derive(Clone, Debug, Deserialize, Serialize)]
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
    private_console: bool,
    #[serde(default, skip_serializing)]
    pub(super) watch_frames: bool,
    #[serde(default, skip_serializing)]
    input_uncertain: bool,
    pub(super) setup_open: Option<bool>,
    #[serde(skip_serializing)]
    request_error: Option<String>,
    #[serde(skip_serializing)]
    wait_reason: Option<WaitReason>,
    #[serde(skip_serializing)]
    restore_ready: Option<bool>,
    #[serde(skip_serializing)]
    disk_readiness: Option<DiskReadiness>,
    #[serde(rename = "supervisorID", skip_serializing)]
    supervisor_id: Option<String>,
    #[serde(rename = "leaseID", skip_serializing)]
    lease_id: Option<String>,
    installation_progress: Option<f64>,
}

impl Status {
    pub(super) fn running(&self) -> bool {
        self.phase == Phase::Running
            && !self.refused()
            && self.owner.is_some()
            && self.boot_id.as_deref().is_some_and(|id| !id.is_empty())
            && self.generation.as_deref().is_some_and(|id| !id.is_empty())
            && self.setup_open != Some(true)
    }

    pub(super) fn agent_turn(&self) -> bool {
        self.controllable()
            && self.installed
            && self.owner == Some(Owner::Agent)
            && self.setup_open == Some(false)
            && [
                &self.supervisor_id,
                &self.lease_id,
                &self.boot_id,
                &self.generation,
            ]
            .into_iter()
            .all(|field| {
                field
                    .as_deref()
                    .is_some_and(|id| uuid::Uuid::try_parse(id).is_ok_and(|uuid| !uuid.is_nil()))
            })
    }

    pub(super) fn controllable(&self) -> bool {
        self.running() && !self.input_uncertain
    }

    pub(super) fn permits(&self, action: Action, generation: Option<&str>, local: bool) -> bool {
        self.controllable()
            && self.generation.as_deref() == generation
            && match action {
                Action::Send | Action::CheckPermissions => self.agent_turn(),
                Action::Take => self.owner == Some(Owner::Agent),
                Action::Return => self.owner == Some(Owner::Human),
                Action::Console => {
                    local
                        && self.private_console
                        && self.setup_open == Some(false)
                        && self.owner == Some(Owner::Human)
                },
                Action::Setup => {
                    local && self.installer_attached && self.owner == Some(Owner::Human)
                },
                _ => false,
            }
    }
}

impl Action {
    pub(super) fn lifecycle_method(self) -> Option<&'static str> {
        match self {
            Self::Install => Some("guest.install"),
            Self::Start => Some("guest.boot"),
            Self::Stop => Some("guest.shutdown"),
            Self::CancelInstall => Some("guest.cancelInstall"),
            _ => None,
        }
    }
}

/// Never infer support from a gateway version or attempt a fallback method.
#[derive(Default)]
pub(super) struct Capabilities(Vec<Action>);

impl Capabilities {
    pub(super) fn advertised(hello: &HelloOk) -> Self {
        Self(
            [
                Action::Install,
                Action::Start,
                Action::Stop,
                Action::CancelInstall,
            ]
            .into_iter()
            .filter(|a| {
                a.lifecycle_method()
                    .is_some_and(|method| hello.features.methods.iter().any(|m| m == method))
            })
            .collect(),
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DiskReadiness {
    ready: bool,
    required_bytes: u64,
    available_bytes: u64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum WaitReason {
    Disk,
    DiskCapacityUnknown,
    HelperUnavailable,
    Memory,
    MacSlotsFull,
    MacCapacityUnknown,
    SessionBusy,
    GuestBusy,
    NoCompatibleGuest,
    #[serde(other)]
    Other,
}

impl WaitReason {
    fn guidance(self) -> &'static str {
        match self {
            Self::Disk => "Free disk space on the guest host, then refresh.",
            Self::HelperUnavailable => {
                "Install or update the virtual Mac helper on the guest host, then refresh."
            },
            Self::DiskCapacityUnknown => {
                "The host could not check disk space. Check storage access, then refresh."
            },
            Self::Memory => "Free memory on the guest host, then refresh.",
            Self::MacSlotsFull => "Wait for another virtual Mac to stop, then refresh.",
            Self::MacCapacityUnknown => {
                "The host could not check virtual Mac capacity. Refresh to check again."
            },
            Self::SessionBusy | Self::GuestBusy => {
                "This guest is busy. Refresh when its current operation finishes."
            },
            Self::NoCompatibleGuest => {
                "Check that this host supports the selected virtual Mac, then refresh."
            },
            Self::Other => "The host is not ready. Refresh to check again.",
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct Lifecycle {
    pub(super) action: Option<Action>,
    pub(super) hint: Option<&'static str>,
}

impl Lifecycle {
    fn blocked(hint: &'static str) -> Self {
        Self {
            action: None,
            hint: Some(hint),
        }
    }
}

impl Status {
    // Capacity and restore progress can change on every poll. Only identity,
    // phase and ownership changes invalidate a capture or queued operation.
    pub(super) fn same_control(&self, other: &Self) -> bool {
        self.phase == other.phase
            && self.installed == other.installed
            && self.supervisor_id == other.supervisor_id
            && self.lease_id == other.lease_id
            && self.boot_id == other.boot_id
            && self.owner == other.owner
            && self.generation == other.generation
            && self.input_uncertain == other.input_uncertain
            && self.setup_open == other.setup_open
            && self.installer_attached == other.installer_attached
            && self.private_console == other.private_console
            && self.watch_frames == other.watch_frames
    }

    pub(super) fn refused(&self) -> bool {
        self.wait_reason.is_some() || self.request_error.is_some()
    }

    pub(super) fn polling(&self) -> bool {
        !self.refused()
            && matches!(
                self.phase,
                Phase::Running | Phase::Starting | Phase::Installing | Phase::Stopping
            )
    }

    pub(super) fn lifecycle(&self, capabilities: &Capabilities) -> Lifecycle {
        if let Some(reason) = self.wait_reason {
            return Lifecycle::blocked(reason.guidance());
        }
        if self.request_error.is_some() {
            return Lifecycle::blocked(
                "The host refused the request. Refresh to check the guest before trying again.",
            );
        }
        let action = match self.phase {
            Phase::Stopped | Phase::Failed | Phase::WaitingForMacSlot => {
                if self.setup_open == Some(true)
                    || self.owner.is_some()
                    || self.generation.is_some()
                    || self.lease_id.is_some()
                    || self.boot_id.is_some()
                {
                    return Lifecycle::blocked(
                        "Guest shutdown is incomplete. Refresh to check again.",
                    );
                }
                if !self.installed {
                    match self.restore_ready {
                        Some(true) => {},
                        Some(false) => {
                            return Lifecycle::blocked(
                                "A compatible macOS restore image (IPSW) is required on the guest host. Supply it there, then refresh.",
                            );
                        },
                        None => {
                            return Lifecycle::blocked(
                                "The host has not verified a macOS restore image. Check the gateway and refresh.",
                            );
                        },
                    }
                }
                let Some(disk) = self.disk_readiness else {
                    return Lifecycle::blocked(WaitReason::DiskCapacityUnknown.guidance());
                };
                if !disk.ready || disk.required_bytes > disk.available_bytes {
                    return Lifecycle::blocked(WaitReason::Disk.guidance());
                }
                if self.installed {
                    Action::Start
                } else {
                    Action::Install
                }
            },
            Phase::Installing => {
                // The helper creates its installer after opening the restore image.
                if self.installation_progress.is_none() {
                    return Lifecycle::blocked(
                        "Preparing the restore image. Cancellation becomes available when installation begins.",
                    );
                }
                if self.generation.as_deref().is_none_or(str::is_empty)
                    || self.lease_id.as_deref().is_none_or(str::is_empty)
                {
                    return Lifecycle::blocked("Waiting for the current installation identity.");
                }
                Action::CancelInstall
            },
            Phase::Running if self.running() => Action::Stop,
            Phase::Stopping => {
                return Lifecycle::blocked(
                    "Waiting for macOS to shut down. You can keep chatting.",
                );
            },
            Phase::Starting | Phase::Running => {
                return Lifecycle {
                    action: None,
                    hint: None,
                };
            },
        };
        if !capabilities.0.contains(&action) {
            return Lifecycle::blocked(
                "This gateway does not advertise the required guest action. Check its version and refresh.",
            );
        }
        let hint = match self.phase {
            Phase::Running if self.input_uncertain => Some(
                "The guest did not confirm the last input. Stop and start the virtual Mac before resuming control.",
            ),
            Phase::Failed if self.installed => {
                Some("Choose Start to try again with the existing installation.")
            },
            Phase::Failed => Some("Choose Install to retry with the verified restore image."),
            Phase::WaitingForMacSlot => Some("Retry when a virtual Mac slot is free."),
            Phase::Stopped if !self.installed => {
                Some("Install macOS from the verified restore image on the guest host.")
            },
            _ => None,
        };
        Lifecycle {
            action: Some(action),
            hint,
        }
    }

    pub(super) fn allows(&self, cmd: &Command, local: bool, capabilities: &Capabilities) -> bool {
        if cmd.action.lifecycle_method().is_some() {
            self.generation == cmd.generation
                && self.lifecycle(capabilities).action == Some(cmd.action)
        } else {
            self.permits(cmd.action, cmd.generation.as_deref(), local)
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
            Action, Binding, Capabilities, Command, Owner, Status, admin_connection,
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
        let cmd: Command = serde_json::from_value(
            json!({"binding":binding,"revision":1,"generation":"g","action":"return"}),
        )?;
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
            json!({"action":"humanInput","binding":binding,"revision":1}),
            json!({"action":"setup","binding":binding,"revision":1,"session":"other"}),
            json!({"action":"watch"}),
        ] {
            assert!(serde_json::from_value::<Command>(value).is_err());
        }
        Ok(())
    }

    fn all_actions() -> Capabilities {
        Capabilities(vec![
            Action::Install,
            Action::Start,
            Action::Stop,
            Action::CancelInstall,
        ])
    }

    #[test]
    fn install_and_boot_require_current_host_preflight() -> anyhow::Result<()> {
        let caps = all_actions();
        let mut raw = json!({"phase":"stopped","installed":false});
        let check = |raw: &serde_json::Value, action, reason: &str| -> anyhow::Result<()> {
            let status: Status = serde_json::from_value(raw.clone())?;
            let view = status.lifecycle(&caps);
            assert_eq!(view.action, action);
            assert!(view.hint.unwrap_or_default().contains(reason));
            assert!(status.lifecycle(&Capabilities::default()).action.is_none());
            Ok(())
        };
        check(&raw, None, "not verified")?;
        raw["restoreReady"] = json!(false);
        check(&raw, None, "IPSW")?;
        raw["restoreReady"] = json!(true);
        check(&raw, None, "disk space")?;
        raw["diskReadiness"] = json!({"ready":false,"requiredBytes":5,"availableBytes":10});
        check(&raw, None, "Free disk")?;
        raw["diskReadiness"]["ready"] = json!(true);
        check(&raw, Some(Action::Install), "")?;
        raw["phase"] = json!("failed");
        check(&raw, Some(Action::Install), "retry")?;
        raw["installed"] = json!(true);
        raw["restoreReady"] = json!(false);
        check(&raw, Some(Action::Start), "existing installation")?;
        raw["diskReadiness"]["availableBytes"] = json!(4);
        check(&raw, None, "Free disk")?;
        raw["diskReadiness"] = json!(null);
        check(&raw, None, "disk space")?;
        raw["diskReadiness"] = json!({"ready":true});
        assert!(serde_json::from_value::<Status>(raw).is_err());
        Ok(())
    }

    #[test]
    fn lifecycle_uses_advertised_guarded_methods_and_stable_identity() -> anyhow::Result<()> {
        let methods = [
            (Action::Install, "guest.install"),
            (Action::Start, "guest.boot"),
            (Action::Stop, "guest.shutdown"),
            (Action::CancelInstall, "guest.cancelInstall"),
        ];
        let hello: HelloOk = serde_json::from_value(json!({
            "type":"hello-ok","protocol":4,"server":{"connId":"one","version":"test"},
            "features":{"methods":methods.map(|(_,name)|name),"events":[]},
            "snapshot":{},"policy":Policy::default()
        }))?;
        let caps = Capabilities::advertised(&hello);
        for (action, name) in methods {
            assert_eq!(action.lifecycle_method(), Some(name));
            assert!(caps.0.contains(&action));
        }
        let raw = json!({"phase":"installing","installed":false,"generation":"g","supervisorID":"super","leaseID":"lease"});
        let preparing: Status = serde_json::from_value(raw.clone())?;
        assert!(preparing.polling());
        assert!(preparing.lifecycle(&caps).action.is_none());
        let mut next = raw;
        next["installationProgress"] = json!(0.5);
        let current: Status = serde_json::from_value(next.clone())?;
        assert_eq!(current.lifecycle(&caps).action, Some(Action::CancelInstall));
        let mut command: Command = serde_json::from_value(json!({
            "action":"cancelInstall","generation":"g","revision":4,
            "binding":{"session":"a","selection":1,"connection":"one","profile":"local","epoch":1,"server":2}
        }))?;
        assert!(current.allows(&command, true, &caps));
        command.generation = Some("old".into());
        assert!(!current.allows(&command, true, &caps));
        next["installationProgress"] = json!(0.86);
        next["diskReadiness"] = json!({"ready":true,"availableBytes":99,"requiredBytes":1,"freeBytes":200,"reservedBytes":101});
        assert!(current.same_control(&serde_json::from_value(next.clone())?));
        for field in ["leaseID", "supervisorID", "generation", "bootID"] {
            let mut changed = next.clone();
            changed[field] = json!("different");
            assert!(!current.same_control(&serde_json::from_value(changed)?));
        }
        let mut running: Status = serde_json::from_value(
            json!({"phase":"running","installed":true,"generation":"g","owner":"human","bootID":"one"}),
        )?;
        assert_eq!(running.lifecycle(&caps).action, Some(Action::Stop));
        running.setup_open = Some(true);
        assert!(running.lifecycle(&caps).action.is_none());
        for phase in ["starting", "stopping"] {
            let transient: Status =
                serde_json::from_value(json!({"phase":phase,"installed":true}))?;
            assert!(transient.polling());
            assert!(transient.lifecycle(&caps).action.is_none());
        }
        Ok(())
    }

    #[test]
    fn fresh_preflight_can_revoke_an_action_without_changing_guest_identity() -> anyhow::Result<()>
    {
        let caps = all_actions();
        let mut raw = json!({"phase":"stopped","installed":false,"restoreReady":true,
            "diskReadiness":{"ready":true,"requiredBytes":80,"availableBytes":100}});
        let original: Status = serde_json::from_value(raw.clone())?;
        let command: Command = serde_json::from_value(json!({
            "action":"install","revision":2,
            "binding":{"session":"a","selection":1,"connection":"one","profile":"local","epoch":1,"server":2}
        }))?;
        assert!(original.allows(&command, true, &caps));
        raw["diskReadiness"]["availableBytes"] = json!(90);
        let refresh: Status = serde_json::from_value(raw.clone())?;
        assert!(original.same_control(&refresh) && refresh.allows(&command, true, &caps));
        for field in ["restoreReady", "diskReadiness"] {
            let mut missing = raw.clone();
            missing[field] = json!(null);
            let changed: Status = serde_json::from_value(missing)?;
            assert!(original.same_control(&changed));
            assert!(!changed.allows(&command, true, &caps));
        }
        raw["diskReadiness"]["availableBytes"] = json!(70);
        raw["diskReadiness"]["ready"] = json!(false);
        let insufficient: Status = serde_json::from_value(raw)?;
        assert!(original.same_control(&insufficient));
        assert!(!insufficient.allows(&command, true, &caps));
        Ok(())
    }

    #[test]
    fn refusal_requires_refresh_and_does_not_publish_raw_errors() -> anyhow::Result<()> {
        for (reason, hint) in [
            ("disk", "Free disk"),
            ("diskCapacityUnknown", "disk space"),
            ("memory", "memory"),
            ("macSlotsFull", "stop"),
            ("other", "not ready"),
        ] {
            let status: Status = serde_json::from_value(json!({
                "phase":"installing","installed":false,"waitReason":reason,
                "requestError":"dummy host detail","generation":"g","installationProgress":0.4,"leaseID":"lease"
            }))?;
            assert!(!status.polling());
            let view = status.lifecycle(&all_actions());
            assert!(view.action.is_none());
            assert!(view.hint.unwrap_or_default().contains(hint));
            assert!(!serde_json::to_string(&status)?.contains("dummy"));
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
        status.setup_open = Some(false);
        assert!(!status.permits(Action::Console, Some("g"), true));
        status.private_console = true;
        assert!(status.permits(Action::Console, Some("g"), true));
        assert!(!status.permits(Action::Console, Some("old"), true));
        assert!(!status.permits(Action::Console, Some("g"), false));
        status.installer_attached = true;
        assert!(!status.permits(Action::Setup, Some("g"), false));
        assert!(!status.permits(Action::Setup, Some("old"), true));
        assert!(status.permits(Action::Setup, Some("g"), true));
        assert!(status.permits(Action::Return, Some("g"), false));
        status.setup_open = Some(true);
        assert!(!status.running());
        assert!(!status.permits(Action::Return, Some("g"), true));
        assert!(!status.permits(Action::Setup, Some("g"), true));
        Ok(())
    }

    #[test]
    fn helper_unavailable_is_distinct_from_unknown_disk_space() -> anyhow::Result<()> {
        for (reason, guidance) in [
            ("helperUnavailable", "helper"),
            ("diskCapacityUnknown", "storage access"),
        ] {
            let status: Status = serde_json::from_value(json!({
                "phase":"stopped","installed":true,"waitReason":reason,"requestError":"private detail"
            }))?;
            let view = status.lifecycle(&all_actions());
            assert_eq!(view.action, None);
            assert!(view.hint.is_some_and(|hint| hint.contains(guidance)));
            assert!(!serde_json::to_string(&view)?.contains("private detail"));
        }
        Ok(())
    }

    #[test]
    fn lost_input_ack_keeps_passive_watch_and_stop_only() -> anyhow::Result<()> {
        for (owner, action) in [
            ("agent", Action::Take),
            ("human", Action::Return),
            ("human", Action::Setup),
            ("human", Action::Console),
        ] {
            let mut wire = json!({"phase":"running","installed":true,"owner":owner,"bootID":"b",
                "generation":"g","installerAttached":true,"privateConsole":true,"setupOpen":false});
            let legacy: Status = serde_json::from_value(wire.clone())?;
            assert!(legacy.permits(action, Some("g"), true));
            wire["inputUncertain"] = json!(true);
            let blocked: Status = serde_json::from_value(wire)?;
            assert!(blocked.running() && blocked.polling());
            assert!(!blocked.same_control(&legacy));
            assert!(!blocked.controllable());
            assert!(!blocked.permits(action, Some("g"), true));
            let view = blocked.lifecycle(&all_actions());
            assert_eq!(view.action, Some(Action::Stop));
            assert!(view.hint.is_some_and(|s| s.contains("Stop and start")));
            assert!(blocked.lifecycle(&Capabilities::default()).action.is_none());
        }
        Ok(())
    }
}
