//! Bind guest controls to the WebSocket that selected this conversation.
//! A reconnect can replace the socket without switching server profiles.
use std::{sync::Arc, time::Duration};

use {
    anyhow::{Result, ensure},
    moltis_client::{Connection, protocol::HelloOk},
    moltis_protocol::guest as machine,
    serde_json::{Value, json},
    tokio::sync::Semaphore,
};

use crate::provider::{
    connection::RuntimeCtx,
    guest_media::{self, Frame},
    guest_policy::{Action, Binding, Capabilities, Command, Phase, Status, admin_connection},
    guest_turn::{self, Delivery, Target},
    state::ProviderState,
};

#[cfg(all(target_os = "macos", feature = "local-daemon"))]
use super::guest_video::{self, Video};

enum Capture {
    Still(Frame),
    #[cfg(all(target_os = "macos", feature = "local-daemon"))]
    Preview(image::RgbaImage),
}

struct Panel {
    binding: Binding,
    pending: bool,
    cancelling: bool,
    target: Option<Target>,
    delivery: Delivery,
    status: Option<Status>,
    frame: Option<Frame>,
    #[cfg(all(target_os = "macos", feature = "local-daemon"))]
    video: Option<Video>,
    error: Option<String>,
}

impl Panel {
    fn opening(binding: Binding) -> Self {
        Self {
            binding,
            pending: true,
            cancelling: false,
            target: None,
            delivery: Delivery::WatchOnly,
            status: None,
            frame: None,
            #[cfg(all(target_os = "macos", feature = "local-daemon"))]
            video: None,
            error: None,
        }
    }

    fn video_name(&self) -> Option<&str> {
        #[cfg(all(target_os = "macos", feature = "local-daemon"))]
        return self.video.as_ref().map(Video::name);
        #[cfg(not(all(target_os = "macos", feature = "local-daemon")))]
        None
    }

    fn clear_screen(&mut self) {
        self.frame = None;
        #[cfg(all(target_os = "macos", feature = "local-daemon"))]
        {
            self.video = None;
        }
    }

    fn display(&mut self, capture: Option<Capture>, status: &Status) -> Result<()> {
        if !status.running() {
            self.clear_screen();
            return Ok(());
        }
        if !self
            .status
            .as_ref()
            .is_some_and(|old| old.same_control(status))
        {
            self.clear_screen();
        }
        match capture {
            None => self.clear_screen(),
            Some(Capture::Still(frame)) => {
                self.clear_screen();
                self.frame = Some(frame);
            },
            #[cfg(all(target_os = "macos", feature = "local-daemon"))]
            Some(Capture::Preview(image)) => {
                self.frame = None;
                if let Some(video) = &mut self.video {
                    video.publish(&image)?;
                } else {
                    let mut video = Video::new()?;
                    video.publish(&image)?;
                    self.video = Some(video);
                }
            },
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Guest {
    connection: Option<String>,
    capabilities: Capabilities,
    panel: Option<Panel>,
    revision: u64,
}

impl Guest {
    pub fn connected(hello: &HelloOk) -> Self {
        Self {
            connection: admin_connection(hello),
            capabilities: Capabilities::advertised(hello),
            ..Self::default()
        }
    }
}

fn binding(state: &ProviderState) -> Option<Binding> {
    if state.demo || !state.is_connected() {
        return None;
    }
    Some(Binding {
        epoch: state.data_epoch,
        server: state.generation,
        profile: state.active.as_ref()?.id.clone(),
        connection: state.guest.connection.clone()?,
        session: state.sessions.selected()?.to_owned(),
        selection: state.sessions.revision(),
    })
}

fn local_setup(state: &ProviderState) -> bool {
    cfg!(all(target_os = "macos", feature = "local-daemon"))
        && state.mode.allows_local_daemon()
        && state.active.as_ref().is_some_and(|s| s.is_local())
}

pub fn snapshot(state: &mut ProviderState) -> Option<Value> {
    let key = binding(state);
    if state
        .guest
        .panel
        .as_ref()
        .is_some_and(|p| Some(&p.binding) != key.as_ref())
    {
        // Drop the previous session's screenshot immediately, even on A → B → A.
        state.guest.panel = None;
        state.guest.revision += 1;
    }
    let key = key?;
    let panel = state.guest.panel.as_ref();
    let status = panel.and_then(|p| p.status.as_ref());
    Some(json!({
        "binding": key, "local_setup": local_setup(state),
        "open": panel.is_some(), "pending": panel.is_some_and(|p|p.pending),
        "status": status,
        "revision": state.guest.revision,
        "lifecycle": status.map(|s|s.lifecycle(&state.guest.capabilities)),
        "cancelling": panel.is_some_and(|p|p.cancelling),
        "control": status.is_some_and(Status::controllable),
        "turn_token": panel.and_then(|p|p.target.as_ref()).map(|target| &target.token),
        "turn_checking": panel.is_some_and(|p| p.delivery == Delivery::Checking),
        "turn_blocked": panel.is_some_and(|p| p.delivery == Delivery::PermissionDenied),
        "turn_sent": panel.is_some_and(|p|p.delivery == Delivery::Accepted),
        "error": panel.and_then(|p|p.error.as_ref()),
        "video": panel.and_then(Panel::video_name),
        "frame": panel.and_then(|p|p.frame.as_ref()).map(Frame::path),
    }))
}

// Only one switch + guest request sequence may run at once. Never call
// ManagedClient::call here: it can silently use a newly connected socket.
pub fn receive(ctx: RuntimeCtx, value: Value, serial: Arc<Semaphore>) {
    let Ok(cmd) = serde_json::from_value::<Command>(value) else {
        return;
    };
    let Some(socket) = ctx.live_client().and_then(|c| c.connection()) else {
        return;
    };
    if admin_connection(socket.hello()).as_ref() != Some(&cmd.binding.connection)
        || socket.is_closed()
    {
        return;
    }
    let op = {
        let mut state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        if binding(&state).as_ref() != Some(&cmd.binding) || cmd.revision != state.guest.revision {
            return;
        }
        let local = local_setup(&state);
        let guest = &mut state.guest;
        let panel = guest.panel.as_ref().filter(|p| p.binding == cmd.binding);
        let before = panel.and_then(|p| p.status.clone());
        let target = if matches!(cmd.action, Action::Send | Action::CheckPermissions) {
            let Some(panel) = panel else {
                return;
            };
            let Some(target) = panel.target.as_ref() else {
                return;
            };
            let allowed = match cmd.action {
                Action::Send => {
                    panel.delivery == Delivery::WatchOnly
                        && cmd.turn.as_ref().is_some_and(|turn| target.accepts(turn))
                },
                Action::CheckPermissions => {
                    panel.delivery == Delivery::PermissionDenied && cmd.turn.is_none()
                },
                _ => false,
            };
            if !guest_turn::supported(socket.hello()) || !allowed {
                return;
            }
            Some(target.clone())
        } else {
            if cmd.turn.is_some() {
                return;
            }
            None
        };
        match cmd.action {
            Action::Close => guest.panel = None,
            Action::Watch if panel.is_none() || panel.is_some_and(|p| !p.pending) => {
                guest.panel = Some(Panel::opening(cmd.binding.clone()));
            },
            _ if panel.is_some_and(|p| !p.pending && !p.cancelling)
                && before
                    .as_ref()
                    .is_some_and(|s| s.allows(&cmd, local, &guest.capabilities)) =>
            {
                if let Some(p) = &mut guest.panel {
                    p.pending = true;
                    p.delivery = if target.is_some() {
                        Delivery::Checking
                    } else {
                        p.target = None;
                        Delivery::WatchOnly
                    };
                    p.clear_screen();
                    p.error = None;
                }
            },
            _ => return,
        }
        guest.revision += 1;
        Operation {
            cmd,
            socket,
            revision: guest.revision,
            target,
            before,
            local,
        }
    };
    ctx.publish();
    if op.cmd.action != Action::Close {
        tokio::spawn(op.run(ctx, serial));
    }
}

struct Operation {
    cmd: Command,
    socket: Connection,
    revision: u64,
    before: Option<Status>,
    target: Option<Target>,
    local: bool,
}

impl Operation {
    fn current(&self, state: &ProviderState) -> bool {
        !self.socket.is_closed()
            && self.cmd.binding.current(
                binding(state).as_ref(),
                self.revision,
                state.guest.revision,
            )
    }

    fn check(&self, ctx: &RuntimeCtx) -> Result<()> {
        let state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(self.current(&state), "Guest selection changed");
        Ok(())
    }

    async fn call(&self, ctx: &RuntimeCtx, method: &str, params: Value) -> Result<Value> {
        self.check(ctx)?;
        let params = self.cmd.binding.params(params);
        let response = self.socket.call(method, params).await?;
        self.check(ctx)?;
        Ok(response)
    }

    async fn status(&self, ctx: &RuntimeCtx) -> Result<Status> {
        Ok(serde_json::from_value(
            self.call(ctx, "guest.status", json!({})).await?,
        )?)
    }

    async fn sessions(&self, ctx: &RuntimeCtx) -> Result<Value> {
        self.check(ctx)?;
        let sessions = self.socket.call("sessions.list", json!({})).await?;
        self.check(ctx)?;
        Ok(sessions)
    }

    async fn permissions(&self, ctx: &RuntimeCtx) -> bool {
        self.call(ctx, "guest.observe", machine::hello_request())
            .await
            .is_ok_and(machine::ready)
    }

    fn record_delivery(&self, ctx: &RuntimeCtx, delivery: Delivery) -> Result<()> {
        let mut state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(self.current(&state), "Guest selection changed");
        let panel = state
            .guest
            .panel
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Watch closed"))?;
        if delivery == Delivery::AwaitingAck {
            panel.target = None;
        }
        panel.delivery = delivery;
        Ok(())
    }

    async fn prepare_turn(&mut self, ctx: &RuntimeCtx, switched: &Value) -> Result<()> {
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Missing guest target"))?;
        let sessions = self.sessions(ctx).await?;
        target.validate_session(&sessions, switched, &self.cmd.binding.session)?;
        let ready = self.permissions(ctx).await;
        let live = self.status(ctx).await?;
        ensure!(
            self.before
                .as_ref()
                .is_some_and(|old| old.same_control(&live))
                && live.permits(Action::Send, self.cmd.generation.as_deref(), self.local),
            "Guest changed"
        );
        if !ready {
            self.record_delivery(ctx, Delivery::PermissionDenied)?;
            anyhow::bail!("Guest agent permissions missing");
        }
        if self.cmd.action == Action::CheckPermissions {
            // This command holds no message. Only a new user action can send.
            return Ok(());
        }
        let turn = self
            .cmd
            .turn
            .take()
            .ok_or_else(|| anyhow::anyhow!("Missing guest turn"))?;
        let params = turn.params(&live, &self.cmd.binding)?;
        self.record_delivery(ctx, Delivery::AwaitingAck)?;
        ctx.publish();
        self.check(ctx)?;
        let result = self.socket.call("guest.send", params).await?;
        {
            let mut state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
            ensure!(self.current(&state), "Guest selection changed");
            let panel = state
                .guest
                .panel
                .as_mut()
                .ok_or_else(|| anyhow::anyhow!("Watch closed"))?;
            panel.delivery.acknowledge(&result)?;
        }
        ctx.publish();
        Ok(())
    }

    async fn start(&mut self, ctx: &RuntimeCtx) -> Result<Option<Status>> {
        self.check(ctx)?;
        let switched = self
            .socket
            .call("sessions.switch", self.cmd.binding.switch_params())
            .await?;
        if self.cmd.action == Action::Watch {
            return Ok(None);
        }
        if matches!(self.cmd.action, Action::Send | Action::CheckPermissions) {
            self.prepare_turn(ctx, &switched).await?;
            return Ok(None);
        }
        let live = self.status(ctx).await?;
        ensure!(
            self.before
                .as_ref()
                .is_some_and(|old| old.same_control(&live)),
            "Guest changed. Refresh Watch."
        );
        let capabilities = Capabilities::advertised(self.socket.hello());
        if !live.allows(&self.cmd, self.local, &capabilities) {
            // A fresh check may now report insufficient space or a missing image.
            return Ok(Some(live));
        }
        if let Some(method) = self.cmd.action.lifecycle_method() {
            let response = self
                .call(ctx, method, json!({"generation":live.generation}))
                .await?;
            // Admission failures are structured replies. A new status request
            // would erase their wait reason before the user could read it.
            return Ok(Some(serde_json::from_value(response)?));
        }
        match self.cmd.action {
            Action::Take | Action::Return => {
                let method = if self.cmd.action == Action::Take {
                    "guest.takeControl"
                } else {
                    "guest.returnControl"
                };
                let changed: Status = serde_json::from_value(
                    self.call(ctx, method, json!({"generation":live.generation}))
                        .await?,
                )?;
                ensure!(
                    changed.controllable()
                        && changed.boot_id == live.boot_id
                        && changed.owner != live.owner
                        && changed.generation != live.generation,
                    "Control transfer refused. Refresh Watch."
                );
            },
            Action::Setup | Action::Console => {
                self.check(ctx)?;
                let ctx = ctx.clone();
                let expected = self.cmd.binding.clone();
                let revision = self.revision;
                let socket = self.socket.clone();
                guest_media::setup(
                    self.cmd.action,
                    &self.cmd.binding.session,
                    live.generation
                        .as_deref()
                        .ok_or_else(|| anyhow::anyhow!("Missing owner generation"))?,
                    move || {
                        let state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                        !socket.is_closed()
                            && local_setup(&state)
                            && expected.current(
                                binding(&state).as_ref(),
                                revision,
                                state.guest.revision,
                            )
                    },
                )
                .await?;
            },
            _ => anyhow::bail!("Invalid guest action"),
        }
        Ok(None)
    }

    async fn capture(
        &self,
        ctx: &RuntimeCtx,
        status: &Status,
        mode: &mut Option<(Status, bool)>,
    ) -> Result<Capture> {
        #[cfg(all(target_os = "macos", feature = "local-daemon"))]
        if self.local
            && status.watch_frames
            && status.setup_open == Some(false)
            && self
                .socket
                .hello()
                .features
                .methods
                .iter()
                .any(|m| m == "guest.preview")
        {
            let supported = match mode {
                Some((prior, supported)) if prior.same_control(status) => *supported,
                _ => {
                    let hello = self
                        .call(ctx, "guest.observe", machine::hello_request())
                        .await?;
                    let supported = machine::preview_supported(hello)?;
                    *mode = Some((status.clone(), supported));
                    supported
                },
            };
            if supported {
                let reply = self
                    .call(
                        ctx,
                        "guest.preview",
                        json!({"generation":status.generation}),
                    )
                    .await?;
                let image =
                    tokio::task::spawn_blocking(move || guest_video::decode(reply)).await??;
                return Ok(Capture::Preview(image));
            }
        }
        #[cfg(not(all(target_os = "macos", feature = "local-daemon")))]
        let _ = (status, mode);
        let data = self
            .call(ctx, "guest.observe", machine::screenshot_request())
            .await?;
        Ok(Capture::Still(guest_media::frame(data).await?))
    }

    async fn run(mut self, ctx: RuntimeCtx, serial: Arc<Semaphore>) {
        let mut mode = None;
        let mut first = true;
        let mut checked_session = false;
        let mut missing_permissions = false;
        loop {
            let Ok(permit) = serial.acquire().await else {
                return;
            };
            if self.check(&ctx).is_err() {
                return;
            }
            let result = async {
                let response = if first {
                    self.start(&ctx).await?
                } else {
                    None
                };
                let status = match response {
                    Some(status) => status,
                    None => self.status(&ctx).await?,
                };
                if !status.running() {
                    return Ok((status, None, None));
                }
                let frame = self.capture(&ctx, &status, &mut mode).await.ok();
                // A transfer, console or reboot may have intervened during capture.
                let fresh = self.status(&ctx).await?;
                if !status.same_control(&fresh) || !fresh.running() {
                    return Ok((fresh, None, None));
                }
                let error = frame.is_none().then(|| {
                    "Screen unavailable. Check the guest agent and Screen Recording permission."
                        .to_owned()
                });
                Ok::<_, anyhow::Error>((fresh, frame, error))
            }
            .await;
            // A boot may take several polls. Check privacy once when a frame
            // becomes available, then always check it again at submission.
            let eligible = self.cmd.action != Action::Send
                && result
                    .as_ref()
                    .is_ok_and(|(s, frame, _)| s.agent_turn() && frame.is_some())
                && guest_turn::supported(self.socket.hello());
            let offer = eligible && !checked_session;
            checked_session = eligible;
            if !eligible {
                missing_permissions = false;
            }
            let target = if offer && self.cmd.action == Action::CheckPermissions {
                self.target.take().filter(|_| {
                    result.as_ref().is_ok_and(|(status, ..)| {
                        self.before
                            .as_ref()
                            .is_some_and(|old| old.same_control(status))
                    })
                })
            } else if offer {
                let candidate = self
                    .sessions(&ctx)
                    .await
                    .ok()
                    .and_then(|sessions| Target::new(&sessions, &self.cmd.binding.session));
                missing_permissions = candidate.is_some() && !self.permissions(&ctx).await;
                candidate.filter(|_| !missing_permissions)
            } else {
                None
            };
            drop(permit);
            let mut interval = Duration::from_secs(2);
            let again = {
                let mut state = ctx.state.lock().unwrap_or_else(|e| e.into_inner());
                if !self.current(&state) {
                    return;
                }
                let guest = &mut state.guest;
                let Some(panel) = &mut guest.panel else {
                    return;
                };
                panel.pending = false;
                match result {
                    Ok((status, frame, error)) => {
                        let again = status.polling() && error.is_none();
                        panel.cancelling = self.cmd.action == Action::CancelInstall
                            && status.phase == Phase::Installing
                            && self
                                .before
                                .as_ref()
                                .is_some_and(|old| old.same_control(&status))
                            && status.lifecycle(&guest.capabilities).action
                                == Some(Action::CancelInstall);
                        if self.cmd.action == Action::CheckPermissions {
                            panel.delivery = Delivery::WatchOnly;
                        }
                        if first || offer {
                            panel.target = target;
                        } else if frame.is_none()
                            || !status.agent_turn()
                            || !panel
                                .status
                                .as_ref()
                                .is_some_and(|old| old.same_control(&status))
                        {
                            panel.target = None;
                        }
                        let displayed = panel.display(frame, &status).is_ok();
                        panel.status = Some(status);
                        panel.error = if !displayed {
                            panel.clear_screen();
                            panel.target = None;
                            Some("Cannot display the guest preview. Refresh Watch.".to_owned())
                        } else if missing_permissions {
                            Some("To send a guest turn, enable Screen Recording and Accessibility in the guest and refresh Watch.".to_owned())
                        } else {
                            error
                        };
                        if panel.video_name().is_some() {
                            interval = Duration::from_millis(250);
                        }
                        again && displayed
                    },
                    Err(_) => {
                        panel.cancelling = false;
                        if panel.delivery != Delivery::PermissionDenied {
                            panel.target = None;
                            panel.status = None;
                        }
                        panel.clear_screen();
                        panel.error = Some(panel.delivery.failure().to_owned());
                        false
                    },
                }
            };
            ctx.publish();
            if !again {
                return;
            }
            first = false;
            tokio::time::sleep(interval).await;
        }
    }
}

#[cfg(all(test, target_os = "macos", feature = "local-daemon"))]
mod tests {
    use {super::*, moonframe_frames::Reader};

    #[test]
    fn guest_video_ring_is_reused_only_within_one_generation() -> Result<()> {
        let mut panel = Panel::opening(Binding {
            epoch: 1,
            server: 1,
            profile: "local".into(),
            connection: "conn".into(),
            session: "private".into(),
            selection: 1,
        });
        let mut status: Status = serde_json::from_value(json!({
            "phase":"running","installed":true,"owner":"agent","bootID":"boot",
            "generation":"first","setupOpen":false
        }))?;
        let capture = || Some(Capture::Preview(image::RgbaImage::new(4, 4)));
        panel.display(capture(), &status)?;
        panel.status = Some(status.clone());
        let old = panel
            .video_name()
            .ok_or_else(|| anyhow::anyhow!("missing video"))?
            .to_owned();
        let reader = Reader::open(&old)?;
        panel.display(capture(), &status)?;
        assert_eq!(reader.latest(), 2);
        status.generation = Some("second".into());
        panel.display(capture(), &status)?;
        assert!(Reader::open(&old).is_err());
        assert_ne!(panel.video_name(), Some(old.as_str()));
        panel.status = Some(status.clone());
        status.setup_open = Some(true);
        panel.display(capture(), &status)?;
        assert!(panel.video_name().is_none());
        Ok(())
    }
}
