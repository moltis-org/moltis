//! Desktop-only DigitalOcean reads. Tokens never go to a Moltis daemon.
use {
    anyhow::{Context as _, ensure},
    moltis_desktop_cloud::{
        digitalocean,
        review::{self, Owner, Quote, Review, Saved, Snapshot},
    },
    secrecy::SecretString,
    serde::{Deserialize, Serialize},
    std::{
        collections::VecDeque,
        num::NonZeroU64,
        path::{Path, PathBuf},
        sync::{Arc, Mutex},
    },
    tokio::task::spawn_blocking,
    uuid::Uuid,
};

use crate::provider::{demo, state::ProviderState};

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Action {
    Open,
    Cancel,
    Quote {
        token: SecretString,
        region: String,
        size: String,
        revision: Uuid,
    },
    Recover {
        token: SecretString,
        deployment_id: Uuid,
    },
    Discard {
        deployment_id: Uuid,
    },
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
struct Context {
    generation: u64,
    data_epoch: u64,
    server_id: Option<String>,
    connected: bool,
}

impl Context {
    fn matches(&self, state: &ProviderState) -> bool {
        let id = if state.demo {
            Some(demo::DEMO_SERVER_ID)
        } else {
            state.active.as_ref().map(|p| p.id.as_str())
        };
        self.generation == state.generation
            && self.data_epoch == state.data_epoch
            && self.server_id.as_deref() == id
            && self.connected == state.is_connected()
    }
}

#[derive(Deserialize)]
struct Request {
    context: Context,
    serial: u64,
    ticket: Option<Uuid>,
    #[serde(flatten)]
    action: Action,
}

// A ticket is issued to one window on open, claimed once before network I/O,
// and consumed under the file lock. Bound abandoned windows without retaining tokens.
#[derive(Default)]
pub(crate) struct Tickets(VecDeque<(Uuid, bool)>);

impl Tickets {
    fn issue(&mut self) -> Uuid {
        let id = Uuid::new_v4();
        if self.0.len() >= 64 {
            self.0.pop_front();
        }
        self.0.push_back((id, false));
        id
    }

    fn claim(&mut self, id: Uuid) -> bool {
        let Some((_, pending)) = self.0.iter_mut().find(|(key, _)| *key == id) else {
            return false;
        };
        !std::mem::replace(pending, true)
    }

    fn pending(&self, id: Uuid) -> bool {
        self.0.contains(&(id, true))
    }

    fn consume(&mut self, id: Uuid) -> bool {
        self.0
            .iter()
            .position(|(key, _)| *key == id)
            .and_then(|index| self.0.remove(index))
            .is_some_and(|(_, pending)| pending)
    }
}

#[derive(Serialize)]
struct View {
    deployment_id: Uuid,
    quote: Quote,
    submitted: bool,
    droplet_id: Option<String>,
}

impl From<Saved> for View {
    fn from(saved: Saved) -> Self {
        let (review, submitted, droplet_id) = match saved {
            Saved::Estimate(review)
            | Saved::Quoted {
                estimate: review, ..
            } => (review, false, None),
            Saved::Submitted {
                review, droplet_id, ..
            } => (review, true, droplet_id),
        };
        Self {
            deployment_id: review.deployment_id,
            quote: review.quote,
            submitted,
            droplet_id: droplet_id.map(|id| id.to_string()),
        }
    }
}

enum Change {
    Quote {
        revision: Uuid,
        owner: Owner,
        price: Quote,
    },
    Discard(Uuid),
    Recover {
        review: Review,
        owner: Owner,
        id: NonZeroU64,
    },
}

impl Change {
    fn commit(self, dir: &Path, authorize: impl FnOnce() -> bool) -> anyhow::Result<Snapshot> {
        let locked = review::lock(dir)?;
        ensure!(authorize(), "Review expired. Open it again.");
        let saved = match self {
            Self::Quote {
                revision,
                owner,
                price,
            } => locked.save(revision, owner, price)?,
            Self::Discard(id) => return Ok(locked.discard(id)?),
            Self::Recover { review, owner, id } => locked.bind(&review, &owner, id)?,
        };
        Ok(Snapshot {
            revision: saved.review().deployment_id,
            saved: Some(saved),
        })
    }
}

type State = Arc<Mutex<ProviderState>>;

enum Check {
    BeforeLookup,
    Commit,
}

fn authorized(
    state: &mut ProviderState,
    context: &Context,
    ticket: Option<Uuid>,
    check: Check,
) -> bool {
    context.matches(state)
        && ticket.is_some_and(|id| match check {
            Check::BeforeLookup => state.cloud_tickets.pending(id),
            Check::Commit => state.cloud_tickets.consume(id),
        })
}

#[cfg_attr(feature = "tracing", tracing::instrument(skip_all))]
async fn handle(
    dir: PathBuf,
    action: Action,
    authorize: impl Fn(Check) -> bool + Send + 'static,
) -> anyhow::Result<Snapshot> {
    let change = match action {
        Action::Open => return Ok(spawn_blocking(move || review::load(&dir)).await??),
        Action::Cancel => anyhow::bail!("Review cancelled."),
        Action::Quote {
            token,
            size,
            region,
            revision,
        } => {
            ensure!(
                authorize(Check::BeforeLookup),
                "Review expired. Open it again."
            );
            let (owner, price) = digitalocean::quote(&token, size.trim(), region.trim()).await?;
            Change::Quote {
                revision,
                owner,
                price,
            }
        },
        Action::Discard { deployment_id } => Change::Discard(deployment_id),
        Action::Recover {
            token,
            deployment_id,
        } => {
            let path = dir.clone();
            let saved = spawn_blocking(move || review::load(&path)).await??;
            let Some(Saved::Submitted {
                review,
                owner,
                droplet_id,
            }) = saved.saved
            else {
                anyhow::bail!("Open the pending deployment again.");
            };
            ensure!(
                review.deployment_id == deployment_id,
                "The deployment changed. Open it again."
            );
            ensure!(
                authorize(Check::BeforeLookup),
                "Review expired. Open it again."
            );
            let (owner, id) = digitalocean::lookup(&token, &review, &owner, droplet_id).await?;
            Change::Recover { review, owner, id }
        },
    };
    spawn_blocking(move || change.commit(&dir, || authorize(Check::Commit))).await?
}

fn reply(
    serial: u64,
    context: &Context,
    result: anyhow::Result<(Snapshot, Uuid)>,
) -> moonframe::Data {
    let message = match result {
        Ok((snapshot, ticket)) => serde_json::json!({
            "reply": "cloud-review",
            "serial": serial,
            "context": context,
            "ok": true,
            "ticket": ticket,
            "revision": snapshot.revision,
            "data": snapshot.saved.map(View::from),
        }),
        Err(error) => serde_json::json!({
            "reply": "cloud-review",
            "serial": serial,
            "context": context,
            "ok": false,
            "error": error.to_string(),
        }),
    };
    crate::data_conv::json_to_data(&message)
}

fn admit(state: &mut ProviderState, request: &Request) -> bool {
    if !request.context.matches(state) {
        return false;
    }
    match request.action {
        Action::Open => request.ticket.is_none(),
        Action::Cancel => {
            if let Some(id) = request.ticket {
                state.cloud_tickets.consume(id);
            }
            false
        },
        _ => request
            .ticket
            .is_some_and(|id| state.cloud_tickets.claim(id)),
    }
}

pub fn dispatch(host: &moonframe::Handle, from: &str, value: serde_json::Value, state: State) {
    if from != "servers" {
        return;
    }
    let Ok(request) = serde_json::from_value::<Request>(value) else {
        return;
    };
    if !admit(
        &mut state.lock().unwrap_or_else(|e| e.into_inner()),
        &request,
    ) {
        if !matches!(request.action, Action::Cancel) {
            host.send(
                from,
                reply(
                    request.serial,
                    &request.context,
                    Err(anyhow::anyhow!("Review expired. Open it again.")),
                ),
            );
        }
        return;
    }
    let origin = host.origin();
    let host = host.clone();
    tokio::spawn(async move {
        let Request {
            context,
            serial,
            ticket,
            action,
        } = request;
        let active = Arc::clone(&state);
        let original = context.clone();
        let result = async {
            let dir = moltis_config::config_dir()
                .context("Desktop config directory unavailable")?
                .join("desktop/digitalocean");
            handle(dir, action, move |check| {
                let mut guard = active.lock().unwrap_or_else(|e| e.into_inner());
                authorized(&mut guard, &original, ticket, check)
            })
            .await
        }
        .await;
        let result = {
            let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
            if !context.matches(&guard) {
                return;
            }
            if let Some(id) = ticket {
                guard.cloud_tickets.consume(id);
            }
            result.map(|snapshot| (snapshot, guard.cloud_tickets.issue()))
        };
        host.send_to_origin(origin, "servers", reply(serial, &context, result));
    });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use {
        crate::{
            data_conv::data_to_json,
            mode::AppMode,
            provider::{
                cloud::{Action, Change, Check, Request, admit, authorized, handle, reply},
                state::{ConnectionPhase, ProviderState},
            },
            servers::ServerProfile,
        },
        anyhow::{Context as _, Result},
        moltis_client::{Endpoint, TlsTrust},
        moltis_desktop_cloud::review::{self, Owner, Quote},
        moonframe::moonframe_core::{
            Acting, Action as UiAction, Data, Input, Roots, ViewAct, Workspace,
        },
        std::{num::NonZeroU64, path::Path},
        uuid::Uuid,
    };

    fn owner() -> Owner {
        Owner::Team("original-team".into())
    }

    fn price() -> Quote {
        Quote {
            size: "s-1vcpu-1gb".into(),
            region: "nyc3".into(),
            hourly_usd: 0.00893,
            monthly_usd: 6.0,
        }
    }

    fn workspace(state: &mut ProviderState) -> Workspace {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
        let mut ws = Workspace::open(Roots::new([app]), false);
        ws.set_host("moltis", crate::data_conv::json_to_data(&state.snapshot()));
        ws.take_outbox();
        ws
    }

    fn click(ws: &Workspace, label: &str) -> Result<Data> {
        let view = ws
            .view_tree("servers", &|_| true, &|_, _| None)
            .map_err(anyhow::Error::msg)?;
        let button = view
            .nodes
            .iter()
            .find(|n| n.name == label && !n.disabled)
            .with_context(|| format!("Missing {label}"))?;
        let Acting::Send {
            action: UiAction::Send { msg, .. },
            ..
        } = ws
            .view_act("servers", &|_| true, &button.reference, &ViewAct::Click)
            .map_err(anyhow::Error::msg)?
        else {
            anyhow::bail!("Missing action");
        };
        Ok(msg)
    }

    fn token(ws: &mut Workspace) -> Result<()> {
        let dummy = Uuid::new_v4().to_string();
        let view = ws
            .view_tree("servers", &|_| true, &|_, _| None)
            .map_err(anyhow::Error::msg)?;
        let node = view
            .nodes
            .iter()
            .find(|n| n.name == "DigitalOcean read token")
            .context("Missing token input")?;
        let Acting::Fill {
            change: Some(change),
            id,
            text,
            ..
        } = ws
            .view_act(
                "servers",
                &|_| true,
                &node.reference,
                &ViewAct::Fill(dummy.clone()),
            )
            .map_err(anyhow::Error::msg)?
        else {
            anyhow::bail!("Missing token change");
        };
        assert!(id.is_none());
        ws.send(
            "servers",
            "servers",
            Input::message_at(&change, &text, text.len()),
        );
        for live in [false, true] {
            let view = ws
                .view_tree("servers", &|_| true, &|_, id| {
                    (live && matches!(id, "cloud-token" | "cloud-recovery-token"))
                        .then(|| dummy.clone())
                })
                .map_err(anyhow::Error::msg)?;
            assert!(!view.lines().contains(&dummy));
        }
        Ok(())
    }

    fn send(ws: &mut Workspace, label: &str) -> Result<Request> {
        ws.send("servers", "servers", click(ws, label)?);
        take_request(ws, label)
    }

    fn take_request(ws: &mut Workspace, label: &str) -> Result<Request> {
        let outbox: Vec<_> = ws
            .take_outbox()
            .into_iter()
            .filter(|(_, from, _)| from == "servers")
            .collect();
        let [(to, _, message)] = outbox.as_slice() else {
            anyhow::bail!(
                "Expected one Servers request for {label}, got {}",
                outbox.len()
            )
        };
        assert_eq!(to, "moltis");
        Ok(serde_json::from_value(data_to_json(
            message.get("cloud_review").context("missing request")?,
        ))?)
    }

    async fn open(ws: &mut Workspace, state: &mut ProviderState, dir: &Path) -> Result<()> {
        let req = send(ws, "Open saved review")?;
        assert!(admit(state, &req));
        let result = handle(dir.to_owned(), req.action, |_| true).await?;
        let response = reply(
            req.serial,
            &req.context,
            Ok((result, state.cloud_tickets.issue())),
        );
        assert!(!format!("{response:?}").contains("original-team"));
        ws.send("provider:moltis", "servers", response);
        Ok(())
    }

    async fn reopen(dir: &Path) -> Result<String> {
        let mut state = ProviderState::new(AppMode::RemoteAssistant);
        let mut ws = workspace(&mut state);
        open(&mut ws, &mut state, dir).await?;
        let view = ws
            .view_tree("servers", &|_| true, &|_, _| None)
            .map_err(anyhow::Error::msg)?;
        if view
            .nodes
            .iter()
            .any(|n| n.name == "DigitalOcean read token")
        {
            token(&mut ws)?;
            assert!(
                click(&ws, "Look up and save price").is_ok()
                    || click(&ws, "Check for existing Droplet").is_ok()
            );
        }
        Ok(view.lines())
    }

    #[tokio::test]
    async fn delayed_quote_and_error_cannot_follow_cancel_reconnect_or_switch() -> Result<()> {
        for event in ["cancel", "reconnect", "switch", "return"] {
            let temp = tempfile::tempdir()?;
            let dir = temp.path();
            let mut state = ProviderState::new(AppMode::RemoteAssistant);
            let endpoint = Endpoint::parse("https://example.invalid", TlsTrust::System)?;
            let a = ServerProfile::direct("Remote", endpoint.clone());
            let b = ServerProfile::direct("Remote", endpoint);
            state.active = Some(a.clone());
            state.phase = ConnectionPhase::Connected;
            let mut ws = workspace(&mut state);
            open(&mut ws, &mut state, dir).await?;
            token(&mut ws)?;
            let old = click(&ws, "Look up and save price")?;
            let req = send(&mut ws, "Look up and save price")?;
            assert!(admit(&mut state, &req));
            assert!(!admit(&mut state, &req));
            assert!(authorized(
                &mut state,
                &req.context,
                req.ticket,
                Check::BeforeLookup
            ));
            match event {
                "cancel" => {
                    let cancel = send(&mut ws, "Cancel lookup")?;
                    assert!(!admit(&mut state, &cancel));
                },
                "reconnect" => {
                    state.invalidate_data();
                    ws.set_host("moltis", crate::data_conv::json_to_data(&state.snapshot()));
                },
                _ => {
                    state.reset_for_server_switch();
                    state.active = Some(b);
                    state.phase = ConnectionPhase::Connected;
                    ws.set_host("moltis", crate::data_conv::json_to_data(&state.snapshot()));
                    if event == "return" {
                        state.reset_for_server_switch();
                        state.active = Some(a);
                        state.phase = ConnectionPhase::Connected;
                        ws.set_host("moltis", crate::data_conv::json_to_data(&state.snapshot()));
                    }
                },
            }
            assert!(!admit(&mut state, &req));
            assert!(!authorized(
                &mut state,
                &req.context,
                req.ticket,
                Check::BeforeLookup
            ));
            let Action::Quote { revision, .. } = req.action else {
                anyhow::bail!("expected quote")
            };
            let change = Change::Quote {
                revision,
                owner: owner(),
                price: price(),
            };
            assert!(
                change
                    .commit(dir, || authorized(
                        &mut state,
                        &req.context,
                        req.ticket,
                        Check::Commit
                    ))
                    .is_err()
            );
            assert!(review::load(dir)?.saved.is_none());
            let current = send(&mut ws, "Open saved review")?;
            ws.send("servers", "servers", old);
            assert!(ws.take_outbox().is_empty());
            for late in [
                Err(anyhow::anyhow!("late failure")),
                Ok((review::load(dir)?, Uuid::new_v4())),
            ] {
                ws.send(
                    "provider:moltis",
                    "servers",
                    reply(req.serial, &req.context, late),
                );
                assert!(click(&ws, "Cancel lookup").is_ok());
            }
            ws.send(
                "provider:moltis",
                "servers",
                reply(
                    current.serial,
                    &current.context,
                    Ok((review::load(dir)?, state.cloud_tickets.issue())),
                ),
            );
            token(&mut ws)?;
            assert!(click(&ws, "Look up and save price").is_ok());
        }
        Ok(())
    }

    #[tokio::test]
    async fn other_window_discard_supersedes_an_in_flight_empty_quote() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let mut state = ProviderState::new(AppMode::RemoteAssistant);
        let mut one = workspace(&mut state);
        open(&mut one, &mut state, dir).await?;
        token(&mut one)?;
        let request = send(&mut one, "Look up and save price")?;
        assert!(admit(&mut state, &request));
        let Action::Quote { revision, .. } = request.action else {
            anyhow::bail!("expected quote")
        };
        review::lock(dir)?.save(revision, owner(), price())?;
        let mut two = workspace(&mut state);
        open(&mut two, &mut state, dir).await?;
        let discard = send(&mut two, "Discard estimate")?;
        assert!(admit(&mut state, &discard));
        let next = handle(dir.to_owned(), discard.action, |_| true).await?;
        assert!(next.saved.is_none());
        let late = Change::Quote {
            revision,
            owner: owner(),
            price: price(),
        }
        .commit(dir, || state.cloud_tickets.consume(request.ticket.unwrap()));
        assert!(late.is_err());
        assert_eq!(review::load(dir)?.revision, next.revision);
        assert!(review::load(dir)?.saved.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn another_window_binding_during_recovery_wins_even_after_restart() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let saved = review::lock(dir)?.save(Uuid::nil(), owner(), price())?;
        let review = saved.review();
        review::reserve_submission(dir, review, owner(), &review.quote)?;
        let mut state = ProviderState::new(AppMode::RemoteAssistant);
        let mut ws = workspace(&mut state);
        open(&mut ws, &mut state, dir).await?;
        token(&mut ws)?;
        let request = send(&mut ws, "Check for existing Droplet")?;
        assert!(admit(&mut state, &request));
        assert!(authorized(
            &mut state,
            &request.context,
            request.ticket,
            Check::BeforeLookup
        ));
        let first = NonZeroU64::new(123).unwrap();
        review::lock(dir)?.bind(review, &owner(), first)?;
        let before = std::fs::read(dir.join("review.json"))?;
        let late = Change::Recover {
            review: review.clone(),
            owner: owner(),
            id: NonZeroU64::MAX,
        };
        let err = late
            .commit(dir, || {
                authorized(&mut state, &request.context, request.ticket, Check::Commit)
            })
            .err()
            .context("unexpected rebind")?;
        assert!(matches!(
            err.downcast_ref::<moltis_desktop_cloud::error::Error>(),
            Some(moltis_desktop_cloud::error::Error::Conflict)
        ));
        assert_eq!(before, std::fs::read(dir.join("review.json"))?);
        assert!(reopen(dir).await?.contains("Droplet ID: 123"));
        let mut reopened = workspace(&mut state);
        open(&mut reopened, &mut state, dir).await?;
        token(&mut reopened)?;
        let check = send(&mut reopened, "Check for existing Droplet")?;
        assert!(
            matches!(check.action,Action::Recover{deployment_id,..} if deployment_id==review.deployment_id)
        );
        assert!(admit(&mut state, &check));
        let cancelled = handle(dir.to_owned(), check.action, |_| false).await;
        assert!(
            cancelled
                .err()
                .context("cached binding bypassed verification")?
                .to_string()
                .contains("expired")
        );
        Ok(())
    }

    #[tokio::test]
    async fn historical_reviews_never_offer_submission_or_skip_bound_verification() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        assert!(reopen(dir).await?.contains("DigitalOcean read token"));
        let saved = review::lock(dir)?.save(Uuid::nil(), owner(), price())?;
        let review = saved.review();
        let estimate = reopen(dir).await?;
        assert!(estimate.contains("Discard estimate"));
        assert!(estimate.contains("$0.00893/hour, $6/month"));
        review::reserve_submission(dir, review, owner(), &review.quote)?;
        let pending = reopen(dir).await?;
        assert!(pending.contains(&review.deployment_id.to_string()));
        assert!(pending.contains("Check for existing Droplet"));
        assert!(!pending.contains("Discard estimate"));
        assert!(!pending.contains("No Droplet has been ordered"));
        review::lock(dir)?.bind(review, &owner(), NonZeroU64::MAX)?;
        let bound = reopen(dir).await?;
        assert!(bound.contains(&format!("Droplet ID: {}", NonZeroU64::MAX)));
        assert!(bound.contains("Check for existing Droplet"));
        assert!(!bound.contains("Discard estimate"));
        Ok(())
    }

    #[tokio::test]
    async fn droplet_verification_only_lasts_for_the_current_review() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let saved = review::lock(dir)?.save(Uuid::nil(), owner(), price())?;
        let review = saved.review();
        review::reserve_submission(dir, review, owner(), &review.quote)?;
        let mut state = ProviderState::new(AppMode::RemoteAssistant);
        let endpoint = Endpoint::parse("https://example.invalid", TlsTrust::System)?;
        let a = ServerProfile::direct("Remote", endpoint.clone());
        let b = ServerProfile::direct("Remote", endpoint);
        state.active = Some(a.clone());
        state.phase = ConnectionPhase::Connected;
        let mut ws = workspace(&mut state);
        let lines = |ws: &Workspace| -> Result<String> {
            Ok(ws
                .view_tree("servers", &|_| true, &|_, _| None)
                .map_err(anyhow::Error::msg)?
                .lines())
        };
        let success = "Verified this Droplet in the original DigitalOcean account.";
        for (index, event) in ["close", "reconnect", "switch", "cancel", "error"]
            .into_iter()
            .enumerate()
        {
            open(&mut ws, &mut state, dir).await?;
            assert!(!lines(&ws)?.contains(success));
            if index > 0 {
                assert!(lines(&ws)?.contains("Saved ID only"));
            }
            token(&mut ws)?;
            let check = send(&mut ws, "Check for existing Droplet")?;
            assert!(admit(&mut state, &check));
            let result = Change::Recover {
                review: review.clone(),
                owner: owner(),
                id: NonZeroU64::MAX,
            }
            .commit(dir, || {
                authorized(&mut state, &check.context, check.ticket, Check::Commit)
            })?;
            let verified = reply(
                check.serial,
                &check.context,
                Ok((result, state.cloud_tickets.issue())),
            );
            ws.send("provider:moltis", "servers", verified.clone());
            let view = lines(&ws)?;
            assert!(view.contains(success));
            assert!(!view.contains("Saved ID only"));
            match event {
                "close" => {
                    let close = send(&mut ws, "Close review")?;
                    assert!(!admit(&mut state, &close));
                },
                "reconnect" => {
                    state.invalidate_data();
                    ws.set_host("moltis", crate::data_conv::json_to_data(&state.snapshot()));
                },
                "switch" => {
                    for profile in [&b, &a] {
                        state.reset_for_server_switch();
                        state.active = Some(profile.clone());
                        state.phase = ConnectionPhase::Connected;
                        ws.set_host("moltis", crate::data_conv::json_to_data(&state.snapshot()));
                        assert!(!lines(&ws)?.contains(success));
                    }
                },
                "cancel" => {
                    token(&mut ws)?;
                    let retry = send(&mut ws, "Check for existing Droplet")?;
                    assert!(admit(&mut state, &retry));
                    let cancel = send(&mut ws, "Cancel lookup")?;
                    assert!(!admit(&mut state, &cancel));
                    open(&mut ws, &mut state, dir).await?;
                    ws.send(
                        "provider:moltis",
                        "servers",
                        reply(
                            retry.serial,
                            &retry.context,
                            Ok((review::load(dir)?, Uuid::new_v4())),
                        ),
                    );
                    assert!(lines(&ws)?.contains("Saved ID only"));
                    let close = send(&mut ws, "Close review")?;
                    assert!(!admit(&mut state, &close));
                },
                _ => {
                    token(&mut ws)?;
                    let retry = send(&mut ws, "Check for existing Droplet")?;
                    assert!(admit(&mut state, &retry));
                    ws.send("provider:moltis", "servers", verified.clone());
                    assert!(click(&ws, "Cancel lookup").is_ok());
                    assert!(!lines(&ws)?.contains(success));
                    ws.send(
                        "provider:moltis",
                        "servers",
                        reply(
                            retry.serial,
                            &retry.context,
                            Err(anyhow::anyhow!("Lookup failed")),
                        ),
                    );
                    assert!(lines(&ws)?.contains("Lookup failed"));
                },
            }
            ws.send("provider:moltis", "servers", verified);
            assert!(!lines(&ws)?.contains(success));
        }
        Ok(())
    }

    #[tokio::test]
    async fn mismatched_recovery_reply_cannot_verify_or_replace_a_bound_id() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let saved = review::lock(dir)?.save(Uuid::nil(), owner(), price())?;
        let original = saved.review();
        review::reserve_submission(dir, original, owner(), &original.quote)?;
        review::lock(dir)?.bind(original, &owner(), NonZeroU64::MAX)?;
        let mut state = ProviderState::new(AppMode::RemoteAssistant);
        let mut ws = workspace(&mut state);
        for wrong_id in [true, false] {
            open(&mut ws, &mut state, dir).await?;
            token(&mut ws)?;
            let check = send(&mut ws, "Check for existing Droplet")?;
            assert!(admit(&mut state, &check));
            let mut other = review::load(dir)?;
            let Some(review::Saved::Submitted {
                review, droplet_id, ..
            }) = &mut other.saved
            else {
                anyhow::bail!("missing submission")
            };
            if wrong_id {
                *droplet_id = NonZeroU64::new(123);
            } else {
                other.revision = Uuid::new_v4();
                review.deployment_id = other.revision;
            }
            ws.send(
                "provider:moltis",
                "servers",
                reply(
                    check.serial,
                    &check.context,
                    Ok((other, state.cloud_tickets.issue())),
                ),
            );
            let view = ws
                .view_tree("servers", &|_| true, &|_, _| None)
                .map_err(anyhow::Error::msg)?
                .lines();
            assert!(view.contains("Deployment changed"));
            assert!(!view.contains("Verified this Droplet"));
            assert!(!view.contains("Droplet ID:"));
        }
        Ok(())
    }

    #[tokio::test]
    async fn leaving_servers_clears_the_draft_and_cancels_the_ticket() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let mut state = ProviderState::new(AppMode::RemoteAssistant);
        let mut ws = workspace(&mut state);
        for pending in [false, true] {
            open(&mut ws, &mut state, dir).await?;
            token(&mut ws)?;
            let lookup = if pending {
                let lookup = send(&mut ws, "Look up and save price")?;
                assert!(admit(&mut state, &lookup));
                Some(lookup)
            } else {
                None
            };
            ws.send("settings-window", "servers", "leave-workspace".into());
            let draft = ws
                .slot("servers")
                .and_then(|slot| slot.state())
                .context("missing Servers")??;
            assert!(draft.get("cloud_token").and_then(Data::as_str) == Some(""));
            let cancel = take_request(&mut ws, "leave-workspace")?;
            assert!(matches!(cancel.action, Action::Cancel));
            assert!(!admit(&mut state, &cancel));
            if let Some(lookup) = lookup {
                let change = Change::Quote {
                    revision: Uuid::nil(),
                    owner: owner(),
                    price: price(),
                };
                assert!(
                    change
                        .commit(dir, || authorized(
                            &mut state,
                            &lookup.context,
                            lookup.ticket,
                            Check::Commit
                        ))
                        .is_err()
                );
                assert!(review::load(dir)?.saved.is_none());
            }
            assert!(click(&ws, "Open saved review").is_ok());
        }
        Ok(())
    }
}
