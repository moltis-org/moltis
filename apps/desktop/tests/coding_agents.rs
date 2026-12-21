//! Drive the Coding Agents views (Agents tab, AI Providers memberships, chat
//! sign-in) through the real Luau mods with the bundled toolbox, answered by
//! the Demo Mode coding agents.
#![allow(clippy::unwrap_used)]

#[allow(dead_code)]
#[path = "../src/provider/demo_external_agents.rs"]
mod demo_external_agents;

use {
    anyhow::{Context, Result},
    demo_external_agents::DemoExternalAgents,
    moltis_desktop_chat::data_conv::{data_to_json, json_to_data},
    moonframe::moonframe_core::{Acting, AppLayer, Input, Request, Roots, ViewAct, Workspace},
    serde_json::{Value, json},
    std::{collections::HashMap, path::Path, process::Command, time::Instant},
};

fn bundled_roots() -> Result<Roots> {
    // The same toolbox the executable resolves for this checkout.
    let check = Command::new(env!("CARGO_BIN_EXE_moltis-desktop"))
        .args(["--no-user", "--check"])
        .output()?;
    anyhow::ensure!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let output = String::from_utf8(check.stdout)?;
    let (toolbox, _) = output
        .lines()
        .find_map(|line| line.strip_prefix("ok: "))
        .and_then(|paths| paths.split_once(" + "))
        .context("missing bundled toolbox")?;
    Ok(Roots::bundled(toolbox.into(), vec![], AppLayer {
        path: Path::new(env!("CARGO_MANIFEST_DIR")).join("app"),
        keep: vec![],
    }))
}

struct Harness {
    ws: Workspace,
    agents: DemoExternalAgents,
    /// Answers for other RPCs; `{}` when missing.
    fixtures: HashMap<&'static str, Value>,
    /// Every message the mods sent, as `(to, from, msg)`.
    sent: Vec<(String, String, Value)>,
    opened: Vec<String>,
}

fn moltis(changed: Value) -> Value {
    json!({
        "generation": 1, "connected": true, "data_epoch": 7,
        "active_server": {"id": "a", "name": "Example"},
        "phase": {"kind": "connected"},
        "selected_session": "main",
        "external_agents_changed": changed,
        "models": [],
        "active_chat": {
            "id": "main", "status": "live",
            "view": {
                "agent": "Moltis", "status": "idle", "accepts": true, "rows": [], "hidden": 0,
                "model": {"id": "model", "name": "Model", "send": "setting", "kind": "select",
                    "current": "m1", "current_name": "Model One",
                    "choices": [{"id": "m1", "name": "Model One"}]},
                "permissions": [], "queue": [], "activities": [], "commands": [],
                "auto_accept": false, "can_steer": false
            }
        }
    })
}

impl Harness {
    fn new() -> Result<Self> {
        let mut ws = Workspace::open(bundled_roots()?, false);
        ws.take_requests();
        Ok(Self {
            ws,
            agents: DemoExternalAgents::new(),
            fixtures: HashMap::new(),
            sent: Vec::new(),
            opened: Vec::new(),
        })
    }

    fn connect(&mut self, changed: Value) {
        self.ws.set_host("moltis", json_to_data(&moltis(changed)));
    }

    /// Answers every RPC the mods sent with the demo backend until none are
    /// left; returns the RPCs answered, as `(from, method, params)`.
    fn pump(&mut self) -> Vec<(String, String, Value)> {
        let mut answered = Vec::new();
        for _ in 0..12 {
            self.collect_requests();
            let outbox = self.ws.take_outbox();
            if outbox.is_empty() {
                break;
            }
            for (to, from, msg) in outbox {
                let msg = data_to_json(&msg);
                self.sent.push((to.clone(), from.clone(), msg.clone()));
                let Some(method) = msg.get("rpc").and_then(Value::as_str) else {
                    continue;
                };
                let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
                let result = if method.starts_with("external_agents.") {
                    self.agents.handle(method, &params, Instant::now())
                } else {
                    Ok(self
                        .fixtures
                        .get(method)
                        .cloned()
                        .unwrap_or_else(|| json!({})))
                };
                let reply = match result {
                    Ok(data) => json!({"reply": msg["id"], "ok": true, "data": data}),
                    Err(error) => json!({"reply": msg["id"], "ok": false, "error": error}),
                };
                answered.push((from.clone(), method.to_owned(), params));
                self.ws.send("moltis", &from, json_to_data(&reply));
            }
        }
        answered
    }

    fn text(&self, root: &str) -> Result<String> {
        let tree = self
            .ws
            .view_tree(root, &|_| true, &|_, _| None)
            .map_err(anyhow::Error::msg)?;
        Ok(tree
            .nodes
            .iter()
            .map(|node| node.name.as_str())
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn act(&mut self, root: &str, label: &str, act: &ViewAct) -> Result<Acting> {
        let tree = self
            .ws
            .view_tree(root, &|_| true, &|_, _| None)
            .map_err(anyhow::Error::msg)?;
        let node = tree
            .nodes
            .iter()
            .find(|n| n.name == label && !n.disabled)
            .with_context(|| format!("no enabled `{label}` in {root}"))?;
        self.ws
            .view_act(root, &|_| true, &node.reference, act)
            .map_err(anyhow::Error::msg)
    }

    fn click(&mut self, root: &str, label: &str) -> Result<()> {
        match self.act(root, label, &ViewAct::Click)? {
            Acting::Send { owner, action } => {
                self.ws.dispatch(&owner, &action);
                Ok(())
            },
            other => anyhow::bail!("`{label}` did not send: {other:?}"),
        }
    }

    /// Clicks the `nth` enabled control named `label` that `owner` drew.
    fn click_nth(
        &mut self,
        root: &str,
        label: &str,
        owner: Option<&str>,
        nth: usize,
    ) -> Result<()> {
        let tree = self
            .ws
            .view_tree(root, &|_| true, &|_, _| None)
            .map_err(anyhow::Error::msg)?;
        let mut found = Vec::new();
        for node in tree.nodes.iter().filter(|n| n.name == label && !n.disabled) {
            let acting = self
                .ws
                .view_act(root, &|_| true, &node.reference, &ViewAct::Click)
                .map_err(anyhow::Error::msg)?;
            if let Acting::Send {
                owner: drawn,
                action,
            } = acting
                && owner.is_none_or(|owner| drawn == owner)
            {
                found.push((drawn, action));
            }
        }
        let (drawn, action) = found
            .into_iter()
            .nth(nth)
            .with_context(|| format!("no `{label}` #{nth} in {root}:\n{}", tree.lines()))?;
        self.ws.dispatch(&drawn, &action);
        Ok(())
    }

    fn copied(&mut self, root: &str, label: &str) -> Result<String> {
        match self.act(root, label, &ViewAct::Click)? {
            Acting::Copy { text, .. } => Ok(text),
            other => anyhow::bail!("`{label}` did not copy: {other:?}"),
        }
    }

    /// Types `text` into the first text field of `root`.
    fn fill(&mut self, root: &str, text: &str) -> Result<()> {
        let tree = self
            .ws
            .view_tree(root, &|_| true, &|_, _| None)
            .map_err(anyhow::Error::msg)?;
        let node = tree
            .nodes
            .iter()
            .find(|n| n.role == "textbox")
            .context("no text field")?;
        let Acting::Fill {
            owner,
            to,
            change: Some(change),
            text,
            ..
        } = self
            .ws
            .view_act(
                root,
                &|_| true,
                &node.reference,
                &ViewAct::Fill(text.into()),
            )
            .map_err(anyhow::Error::msg)?
        else {
            anyhow::bail!("field has no change message");
        };
        let target = to.unwrap_or_else(|| owner.clone());
        self.ws.send(
            &owner,
            &target,
            Input::message_at(&change, &text, text.len()),
        );
        Ok(())
    }

    fn timers(&self) -> Vec<&Value> {
        self.sent
            .iter()
            .filter(|(_, _, msg)| msg.get("timer").is_some())
            .map(|(_, _, msg)| msg)
            .collect()
    }

    fn collect_requests(&mut self) {
        for (_, request) in self.ws.take_requests() {
            if let Request::Open(url) = request {
                self.opened.push(url);
            }
        }
    }
}

fn open_coding_tab(h: &mut Harness) -> Result<String> {
    h.ws.send("agents", "agents", json_to_data(&json!({"tab": "coding"})));
    h.connect(json!({"revision": 0, "agents": []}));
    let answered = h.pump();
    let (from, ..) = answered
        .iter()
        .find(|(_, method, _)| method == "external_agents.catalog")
        .context("the Coding Agents tab loads the catalog")?;
    assert!(
        from.contains("coding-agents"),
        "sent by the instance: {from}"
    );
    Ok(from.clone())
}

#[test]
fn coding_tab_lists_memberships_first_with_live_states() -> Result<()> {
    let mut h = Harness::new()?;
    open_coding_tab(&mut h)?;
    let text = h.text("agents")?;
    for expected in [
        "Memberships",
        "Other agents",
        "Codex",
        "Claude",
        "Antigravity",
        "ChatGPT Plus/Pro · v0.46.0",
        "Signed in",
        "Needs sign-in",
        "Not installed",
        "Install failed",
        "Download failed: connection reset while fetching opencode-darwin-arm64.zip",
    ] {
        assert!(text.contains(expected), "missing `{expected}` in:\n{text}");
    }
    assert!(text.find("Codex") < text.find("OpenCode"));
    // Antigravity cannot be installed from here: its hint shows instead.
    assert!(text.contains("agy acp --login"));
    Ok(())
}

#[test]
fn retrying_a_failed_install_polls_until_it_finishes() -> Result<()> {
    let mut h = Harness::new()?;
    let instance = open_coding_tab(&mut h)?;
    h.click("agents", "Retry")?;
    let answered = h.pump();
    assert!(
        answered
            .iter()
            .any(|(_, m, p)| m == "external_agents.install" && p["id"] == "opencode")
    );
    assert!(h.text("agents")?.contains("Installing…"));
    let timers = h.timers();
    assert_eq!(timers.len(), 1, "one poll at a time");
    assert_eq!(timers[0]["timer"], "ca-poll");
    // The timer fires: the view reloads the catalog and keeps polling while
    // the install runs.
    h.ws.send(
        "moltis",
        &instance,
        json_to_data(&json!({"timer": "ca-poll"})),
    );
    let answered = h.pump();
    assert!(
        answered
            .iter()
            .any(|(_, m, _)| m == "external_agents.catalog")
    );
    assert_eq!(h.timers().len(), 2);
    Ok(())
}

#[test]
fn api_key_sign_in_sends_the_key_once_and_never_shows_it() -> Result<()> {
    let mut h = Harness::new()?;
    open_coding_tab(&mut h)?;
    h.click("agents", "Sign in")?;
    let text = h.text("agents")?;
    assert!(text.contains("Choose how Claude signs in on your gateway."));
    assert!(text.contains("Sign in with Claude"));
    h.click("agents", "Anthropic API key")?;
    h.pump();
    assert!(h.text("agents")?.contains("Sign in to Claude"));
    h.fill("agents", "sk-ant-dummy")?;
    h.click("agents", "Submit")?;
    let answered = h.pump();
    let submit = answered
        .iter()
        .find(|(_, m, _)| m == "external_agents.auth.submit")
        .context("submitted")?;
    assert_eq!(submit.2, json!({"id": "claude", "code": "sk-ant-dummy"}));
    let tree =
        h.ws.view_tree("agents", &|_| true, &|_, _| None)
            .map_err(anyhow::Error::msg)?;
    assert!(!format!("{tree:?}").contains("sk-ant-dummy"));
    let text = h.text("agents")?;
    assert!(text.contains("Signed in to Claude."), "{text}");
    h.click("agents", "Done")?;
    assert!(!h.text("agents")?.contains("Signed in to Claude."));
    Ok(())
}

#[test]
fn device_code_sign_in_opens_the_page_and_offers_the_code() -> Result<()> {
    let mut h = Harness::new()?;
    open_coding_tab(&mut h)?;
    // Claude comes first; GitHub Copilot is the second "Sign in".
    h.click("agents", "Sign in")?;
    h.click("agents", "Cancel")?;
    h.click_nth("agents", "Sign in", None, 1)?;
    h.click(
        "agents",
        "Sign in with GitHub Enter a one-time code on github.com.",
    )?;
    h.pump();
    let text = h.text("agents")?;
    assert!(text.contains("WDJB-MJHT"), "{text}");
    assert!(text.contains("Waiting for you to finish in the browser…"));
    assert_eq!(h.copied("agents", "Copy code")?, "WDJB-MJHT");
    h.collect_requests();
    assert_eq!(h.opened, ["https://github.com/login/device"]);
    h.click("agents", "Cancel")?;
    let answered = h.pump();
    assert!(
        answered
            .iter()
            .any(|(_, m, p)| m == "external_agents.auth.cancel" && p["id"] == "copilot")
    );
    assert!(!h.text("agents")?.contains("WDJB-MJHT"));
    Ok(())
}

#[test]
fn changed_events_update_rows_without_reloading() -> Result<()> {
    let mut h = Harness::new()?;
    open_coding_tab(&mut h)?;
    let mut claude = h
        .agents
        .handle("external_agents.catalog", &json!({}), Instant::now())
        .map_err(anyhow::Error::msg)?["agents"][1]
        .clone();
    assert_eq!(claude["id"], "claude");
    claude["authenticated"] = json!(true);
    h.connect(json!({"revision": 1, "agents": [{"seq": 1, "agent": claude}]}));
    assert!(
        h.pump()
            .iter()
            .all(|(from, m, _)| !(from.contains("coding-agents") && m == "external_agents.catalog")),
        "events apply in place"
    );
    let text = h.text("agents")?;
    assert_eq!(text.matches("Sign in again").count(), 2, "{text}");
    Ok(())
}

#[test]
fn older_gateways_get_an_update_hint_and_the_read_only_list() -> Result<()> {
    let mut h = Harness::new()?;
    h.ws.send("agents", "agents", json_to_data(&json!({"tab": "coding"})));
    h.connect(json!({"revision": 0, "agents": []}));
    let outbox = h.ws.take_outbox();
    let (_, from, msg) = outbox
        .iter()
        .find(|(_, from, _)| from.contains("coding-agents"))
        .context("catalog request")?;
    let msg = data_to_json(msg);
    h.ws.send(
        "moltis",
        from,
        json_to_data(&json!({"reply": msg["id"], "ok": false,
            "error": "RPC error [INVALID_REQUEST]: unknown method: external_agents.catalog"})),
    );
    let answered = h.pump();
    assert!(answered.iter().any(|(_, m, _)| m == "external_agents.list"));
    let text = h.text("agents")?;
    assert!(text.contains("Update Moltis on your gateway"));
    assert!(text.contains("Agents on this gateway"));
    Ok(())
}

#[test]
fn providers_show_memberships_and_finish_oauth_by_paste() -> Result<()> {
    let mut h = Harness::new()?;
    h.fixtures.insert(
        "providers.available",
        json!({"providers": [
            {"name": "openai-codex", "displayName": "OpenAI Codex", "authType": "oauth"}
        ]}),
    );
    h.connect(json!({"revision": 0, "agents": []}));
    let answered = h.pump();
    assert!(
        answered
            .iter()
            .any(|(from, m, _)| from.contains("coding-agents") && m == "external_agents.catalog"),
        "the memberships section loads the catalog"
    );
    let text = h.text("providers")?;
    assert!(text.contains("Memberships"));
    assert!(text.contains("ChatGPT Plus/Pro · v0.46.0"));
    assert!(!text.contains("Other agents"));

    assert!(
        h.text("providers")?
            .contains("Use a membership as a model provider")
    );
    h.click_nth("providers", "Sign in", Some("providers"), 0)?;
    let start =
        h.ws.take_outbox()
            .into_iter()
            .map(|(_, _, msg)| data_to_json(&msg))
            .find(|msg| msg["rpc"] == "providers.oauth.start")
            .context("oauth start")?;
    assert_eq!(start["params"]["provider"], "openai-codex");
    h.ws.send(
        "moltis",
        "providers",
        json_to_data(&json!({"reply": start["id"], "ok": true,
            "data": {"authUrl": "https://auth.openai.com/oauth/authorize?state=x"}})),
    );
    let after = h.ws.take_outbox();
    assert!(
        after
            .iter()
            .any(|(_, _, msg)| data_to_json(msg)["timer"] == "pr-oauth-poll")
    );
    assert!(h.text("providers")?.contains("Finish signing in"));
    h.fill(
        "providers",
        "http://localhost:1455/auth/callback?code=dummy&state=x",
    )?;
    h.click("providers", "Finish")?;
    let complete =
        h.ws.take_outbox()
            .into_iter()
            .map(|(_, _, msg)| data_to_json(&msg))
            .find(|msg| msg["rpc"] == "providers.oauth.complete")
            .context("oauth complete")?;
    assert_eq!(
        complete["params"],
        json!({"provider": "openai-codex",
            "callback": "http://localhost:1455/auth/callback?code=dummy&state=x"})
    );
    h.ws.send(
        "moltis",
        "providers",
        json_to_data(&json!({"reply": complete["id"], "ok": true, "data": {"ok": true}})),
    );
    assert!(!h.text("providers")?.contains("Finish signing in"));
    Ok(())
}

#[test]
fn chat_binds_an_acp_agent_and_offers_sign_in() -> Result<()> {
    let mut h = Harness::new()?;
    h.connect(json!({"revision": 0, "agents": []}));
    let answered = h.pump();
    for method in ["external_agents.list", "external_agents.status"] {
        assert!(
            answered
                .iter()
                .any(|(from, m, _)| from == "chat" && m == method),
            "chat asks for {method}"
        );
    }
    // The provider routes `acp-agent:` picker choices to the chat mod.
    h.ws.send(
        "moltis",
        "chat",
        json_to_data(&json!({"acp_select": "acp-claude"})),
    );
    let answered = h.pump();
    let bind = answered
        .iter()
        .find(|(_, m, _)| m == "external_agents.bind")
        .context("bind")?;
    assert_eq!(bind.2, json!({"sessionKey": "main", "kind": "acp-claude"}));
    assert!(
        answered
            .iter()
            .any(|(from, m, _)| from.contains("coding-agents") && m == "external_agents.catalog"),
        "the sign-in card loads the catalog"
    );
    let text = h.text("chat")?;
    assert!(
        text.contains("Sign in to Claude to keep chatting"),
        "{text}"
    );
    assert!(text.contains("Sign in with Claude"));

    h.ws.send(
        "moltis",
        "chat",
        json_to_data(&json!({"model_selected": "m1"})),
    );
    let answered = h.pump();
    assert!(
        answered
            .iter()
            .any(|(_, m, p)| m == "external_agents.unbind" && p["sessionKey"] == "main")
    );
    assert!(
        !h.text("chat")?
            .contains("Sign in to Claude to keep chatting")
    );
    Ok(())
}

#[test]
fn chat_ignores_model_choices_while_unbound() -> Result<()> {
    let mut h = Harness::new()?;
    h.connect(json!({"revision": 0, "agents": []}));
    h.pump();
    h.ws.send(
        "moltis",
        "chat",
        json_to_data(&json!({"model_selected": "m1"})),
    );
    assert!(
        h.pump()
            .iter()
            .all(|(_, m, _)| m != "external_agents.unbind")
    );
    Ok(())
}

#[test]
fn chat_applies_the_last_backend_choice_while_a_bind_is_pending() -> Result<()> {
    let mut h = Harness::new()?;
    h.connect(json!({"revision": 0, "agents": []}));
    h.pump();
    // Pick an agent, then a normal model before the gateway answers the bind.
    h.ws.send(
        "moltis",
        "chat",
        json_to_data(&json!({"acp_select": "acp-claude"})),
    );
    h.ws.send(
        "moltis",
        "chat",
        json_to_data(&json!({"model_selected": "m1"})),
    );
    let order: Vec<String> = h
        .pump()
        .into_iter()
        .map(|(_, m, _)| m)
        .filter(|m| m == "external_agents.bind" || m == "external_agents.unbind")
        .collect();
    assert_eq!(order, ["external_agents.bind", "external_agents.unbind"]);
    assert!(
        !h.text("chat")?
            .contains("Sign in to Claude to keep chatting"),
        "the last choice (a normal model) wins"
    );
    Ok(())
}
