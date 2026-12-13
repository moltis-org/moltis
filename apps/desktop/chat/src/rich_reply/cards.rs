//! Sheprd's Luau VM stays on a single worker because a Mod is not Send.
//! No host topics or command dispatch. Only a user interaction can offer a draft.
use {
    anyhow::{Context, Result, ensure},
    moonframe::{Data, Handle, Native},
    sheprd_mods::{Component, Data as Message, Effect, Mod, State, changed},
    std::{
        collections::VecDeque,
        sync::mpsc,
        thread,
        time::{Duration, SystemTime},
    },
};

use crate::{
    data_conv::json_to_data,
    rich_reply::bridge::{Controls, value},
};

const MAX_RUNNING: usize = 16;
struct Running {
    owner: String,
    token: String,
    module: Mod,
    controls: Controls,
}

struct Job {
    owner: String,
    request: Data,
    respond: mpsc::SyncSender<Data>,
}

#[derive(Default)]
pub struct Cards {
    worker: Option<mpsc::SyncSender<Job>>,
}

impl Native for Cards {
    fn start(&mut self, _: &Handle) -> Result<(), String> {
        Ok(())
    }

    fn tick(&mut self, _: &Handle) {}

    fn receive(&mut self, host: &Handle, from: &str, message: Data) {
        host.send(from, self.reply(from, message));
    }
}

fn failed() -> Data {
    Data::map([("failed", true.into())])
}

impl Cards {
    /// Called on Moonframe's provider thread, never the renderer.
    pub fn reply(&mut self, owner: &str, request: Data) -> Data {
        if self.worker.is_none() {
            let (send, receive) = mpsc::sync_channel::<Job>(1);
            let worker = thread::Builder::new()
                .name("reply-cards".into())
                .spawn(move || {
                    let mut cards = VecDeque::new();
                    for job in receive {
                        let result = render(&mut cards, &job.owner, job.request);
                        let _ = job.respond.send(result.unwrap_or_else(|_| failed()));
                    }
                });
            if worker.is_err() {
                return failed();
            }
            self.worker = Some(send);
        }
        let (respond, answer) = mpsc::sync_channel(1);
        let job = Job {
            owner: owner.into(),
            request,
            respond,
        };
        if let Some(worker) = &self.worker
            && worker.try_send(job).is_ok()
            && let Ok(data) = answer.recv_timeout(Duration::from_secs(2))
        {
            return data;
        }
        failed()
    }
}

fn event(request: &Data, controls: &Controls) -> Option<Message> {
    if let Some(index) = request.as_i64() {
        return controls
            .messages
            .get(usize::try_from(index).ok()?.checked_sub(1)?)
            .cloned();
    }
    let id = request.get("id")?.as_str()?;
    let value = match request.get("value")? {
        Data::String(s) if s.len() <= 4096 => Message::String(s.clone()),
        Data::Integer(n) => Message::Integer(*n),
        Data::Number(n) if n.is_finite() => Message::Number(*n),
        _ => return None,
    };
    Some(changed(id, value))
}

fn render(cards: &mut VecDeque<Running>, owner: &str, request: Data) -> Result<Data> {
    let now = SystemTime::now();
    let mut draft = None;
    let (mut running, tree) = if let Some(source) = request.get("source").and_then(Data::as_str) {
        ensure!(
            source.len() <= sheprd_mods::MAX_COMPONENT_SOURCE,
            "card too large"
        );
        let component = Component::load(source, now)?;
        let token = uuid::Uuid::new_v4().to_string();
        (
            Running {
                owner: owner.into(),
                token,
                module: component.module,
                controls: Controls::default(),
            },
            component.tree,
        )
    } else {
        let token = request
            .get("token")
            .and_then(Data::as_str)
            .context("no card")?;
        let i = cards
            .iter()
            .position(|r| r.owner == owner && r.token == token)
            .context("card expired")?;
        let mut running = cards.remove(i).context("card expired")?;
        let msg = request
            .get("event")
            .and_then(|e| event(e, &running.controls))
            .context("invalid control")?;
        for effect in running.module.update(&msg, now)? {
            if let Effect::Send { summary, data } = effect {
                let text = if data == Message::Nil {
                    summary.clone()
                } else {
                    format!("{summary}\n\n{}", value(&data))
                };
                if text.len() <= 4096 && !text.trim_start().starts_with('/') {
                    draft = Some((summary, text));
                }
            }
        }
        let tree = running.module.view(&State::default(), now)?;
        (running, tree)
    };
    running.controls.messages.clear();
    let tree = running.controls.draw(&tree.context("empty card")?);
    ensure!(
        serde_json::to_vec(&tree)?.len() <= 64 * 1024,
        "card too large"
    );
    let mut rendered = Data::map([
        ("tree", json_to_data(&tree)),
        ("token", running.token.clone().into()),
    ]);
    if let Some((summary, text)) = draft
        && let Data::Map(fields) = &mut rendered
    {
        fields.insert("summary".into(), summary.into());
        fields.insert("draft".into(), text.into());
    }
    cards.push_front(running);
    cards.truncate(MAX_RUNNING);
    Ok(Data::map([("rendered", rendered)]))
}

#[cfg(test)]
mod tests {
    use {crate::rich_reply::Cards, anyhow::Context, moonframe::Data};
    #[test]
    fn rich_reply_isolates_components_and_offers_results() -> anyhow::Result<()> {
        let mut cards = Cards::default();
        let source = r#"local ui = require("@sheprd/ui")
        return sheprd.mod {
          init = function() return { n=1 } end,
          update = function(state, msg)
            state.n += msg
            return state, { sheprd.send("Selected", {count=state.n}) }
          end,
          view = function(state, app)
            assert(app.agents==nil and io==nil and loadstring==nil)
            return ui.card {title="Test",ui.button { label=tostring(state.n), msg=2 }}
          end,
        }"#;
        let first = cards.reply("a", Data::map([("source", source.into())]));
        let rendered = first.get("rendered").context("no tree")?;
        assert!(rendered.get("draft").is_none());
        let event = Data::map([
            (
                "token",
                rendered.get("token").cloned().context("missing token")?,
            ),
            ("event", Data::Integer(1)),
        ]);
        assert!(cards.reply("b", event.clone()).get("failed").is_some());
        let second = cards.reply("a", event);
        assert_eq!(
            second
                .get("rendered")
                .and_then(|r| r.get("draft"))
                .and_then(Data::as_str),
            Some("Selected\n\n{\"count\":3}")
        );
        for refused in [
            "return require('os')",
            "return sheprd.mod { view=function() return io.read() end }",
            "this is invalid",
            "while true do end",
        ] {
            assert!(
                cards
                    .reply("a", Data::map([("source", refused.into())]))
                    .get("failed")
                    .is_some()
            );
        }
        Ok(())
    }
}
