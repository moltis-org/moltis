//! Match deferred UI actions against the profile that rendered them.
use serde_json::{Map, Value};

#[derive(Clone, Copy)]
pub(super) struct Target<'a> {
    pub(super) server: Option<&'a str>,
    pub(super) generation: u64,
    pub(super) demo: bool,
}

impl Target<'_> {
    pub(super) fn matches(&self, message: &Map<String, Value>) -> bool {
        !self.demo
            && message.get("generation").and_then(Value::as_u64) == Some(self.generation)
            && match self.server {
                Some(id) => message.get("server_id").and_then(Value::as_str) == Some(id),
                None => !message.contains_key("server_id"),
            }
    }

    pub(super) fn provider(&self, message: &Map<String, Value>, epoch: u64) -> bool {
        self.server.is_some_and(|id| {
            !id.is_empty() && message.get("server_id").and_then(Value::as_str) == Some(id)
        }) && message.get("expected_generation").and_then(Value::as_u64) == Some(self.generation)
            && message.get("expected_epoch").and_then(Value::as_u64) == Some(epoch)
    }

    pub(super) fn login(&self, message: &Map<String, Value>) -> bool {
        self.server.is_some() && self.matches(message)
    }

    #[cfg(feature = "local-daemon")]
    pub(super) fn service(
        &self,
        message: &Map<String, Value>,
        active_local: bool,
        onboarding: bool,
    ) -> Option<Service> {
        if !self.matches(message) {
            return None;
        }
        let mut actions = [
            ("install_local_daemon", Service::Install),
            ("start_local_daemon", Service::Start),
            ("restart_local_daemon", Service::Restart),
            ("stop_local_daemon", Service::Stop),
        ]
        .into_iter()
        .filter_map(|(name, action)| {
            (message.get(name).and_then(Value::as_bool) == Some(true)).then_some(action)
        });
        let action = actions.next()?;
        if actions.next().is_some() {
            return None;
        }
        let first_install = onboarding && self.server.is_none() && action == Service::Install;
        (first_install || (self.server.is_some() && active_local)).then_some(action)
    }
}

#[cfg(feature = "local-daemon")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Service {
    Install,
    Start,
    Restart,
    Stop,
}

#[cfg(test)]
mod tests {
    use {crate::provider::action_target::Target, anyhow::Context, serde_json::json};

    #[test]
    fn provider_dispatch_requires_the_original_server_and_generation() -> anyhow::Result<()> {
        for method in [
            "providers.save_key",
            "providers.add_custom",
            "providers.available",
            "models.list_all",
            "providers.local.status",
            "providers.local.models",
        ] {
            let msg =
                json!({"rpc":method,"expected_generation":2,"expected_epoch":7,"server_id":"a"});
            let msg = msg.as_object().context("provider request")?;
            let target = Target {
                server: Some("a"),
                generation: 2,
                demo: false,
            };
            assert!(target.provider(msg, 7));
            assert!(!target.provider(msg, 8));
            assert!(
                !Target {
                    server: Some("b"),
                    ..target
                }
                .provider(msg, 7)
            );
            assert!(
                !Target {
                    generation: 4,
                    ..target
                }
                .provider(msg, 7)
            );
            assert!(
                !Target {
                    server: None,
                    ..target
                }
                .provider(msg, 7)
            );
            for field in ["server_id", "expected_generation", "expected_epoch"] {
                let mut unbound = msg.clone();
                unbound.remove(field);
                assert!(!target.provider(&unbound, 7));
            }
        }
        Ok(())
    }

    #[test]
    fn queued_login_cannot_follow_a_different_profile() -> anyhow::Result<()> {
        let target = Target {
            server: Some("a"),
            generation: 2,
            demo: false,
        };
        let msg = json!({"generation":2,"server_id":"a","login_password":"dummy"});
        let msg = msg.as_object().context("expected login object")?;
        assert!(target.login(msg));
        assert!(
            !Target {
                server: Some("b"),
                ..target
            }
            .login(msg)
        );
        assert!(
            !Target {
                generation: 3,
                ..target
            }
            .login(msg)
        );
        assert!(
            !Target {
                demo: true,
                ..target
            }
            .login(msg)
        );
        assert!(!target.login(&Default::default()));
        Ok(())
    }

    #[cfg(feature = "local-daemon")]
    #[test]
    fn queued_daemon_commands_require_the_original_local_profile() -> anyhow::Result<()> {
        use crate::provider::action_target::Service;
        let local = Target {
            server: Some("local"),
            generation: 7,
            demo: false,
        };
        for (key, action) in [
            ("install", Service::Install),
            ("start", Service::Start),
            ("restart", Service::Restart),
            ("stop", Service::Stop),
        ] {
            let mut message =
                json!({"generation":7,"server_id":"local",format!("{key}_local_daemon"):true});
            let msg = message.as_object_mut().context("expected service object")?;
            assert_eq!(local.service(msg, true, false), Some(action));
            assert_eq!(local.service(msg, false, false), None);
            assert_eq!(
                Target {
                    demo: true,
                    ..local
                }
                .service(msg, true, false),
                None
            );
            assert_eq!(
                Target {
                    generation: 8,
                    ..local
                }
                .service(msg, true, false),
                None
            );
            let remote = Target {
                server: Some("ssh"),
                ..local
            };
            assert_eq!(remote.service(msg, false, false), None);
            msg.insert("server_id".into(), "ssh".into());
            assert_eq!(remote.service(msg, false, false), None);
            msg.remove("server_id");
            let first = Target {
                server: None,
                ..local
            };
            assert_eq!(
                first.service(msg, false, true),
                (action == Service::Install).then_some(action)
            );
            assert_eq!(first.service(msg, false, false), None);
            msg.remove("generation");
            assert_eq!(first.service(msg, false, true), None);
        }
        Ok(())
    }
}
