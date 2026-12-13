use {
    crate::{Acting, Data, ViewAct, Workspace, desktop},
    moltis_desktop_chat::{
        data_conv::json_to_data,
        rich_reply::{Cards, Reply},
    },
    serde_json::json,
    std::error::Error,
};

fn display(ws: &mut Workspace, text: &str, complete: bool) {
    let answer = Reply::new("main", 1, "Moltis", text, complete, true);
    let chat = json!({
        "connected": true,
        "phase": { "kind": "connected" },
        "chat_instance_id": "test",
        "selected_session": "main",
        "active_chat": {
            "id": "main", "status": "live",
            "view": {
                "agent": "Moltis", "status": "idle", "accepts": true,
                "rows": [{"type":"answer", "key":"a-1", "text":answer, "streaming":!complete}]
            }
        }
    });
    ws.set_host("moltis", json_to_data(&chat));
    ws.flush();
}

fn press(ws: &mut Workspace, name: &str) -> Result<(), Box<dyn Error>> {
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    let button = tree
        .nodes
        .iter()
        .find(|n| n.name == name && !n.disabled)
        .ok_or_else(|| format!("missing {name} in {} {:?}", tree.lines(), ws.problems()))?;
    let Acting::Send { owner, action } =
        ws.view_act("chat", &|_| true, &button.reference, &ViewAct::Click)?
    else {
        return Err("not clickable".into());
    };
    ws.dispatch(&owner, &action);
    ws.flush();
    Ok(())
}

#[test]
fn rich_reply_actions_and_drafts() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    let brief = include_str!("../../src/provider/morning_brief.md");
    display(&mut ws, brief, false);
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    assert!(!tree.nodes.iter().any(|n| n.name == "Read the docs"));
    display(&mut ws, brief, true);
    ws.take_outbox();
    press(&mut ws, "Read the docs")?;
    let outbox = ws.take_outbox();
    assert!(
        outbox.iter().any(|(_, _, msg)| msg
            .get("action_link")
            .and_then(|l| l.get("url"))
            .and_then(Data::as_str)
            == Some("https://docs.moltis.org")),
        "{outbox:?}"
    );
    press(&mut ws, "Review pending senders")?;
    assert!(ws.take_outbox().is_empty());
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    assert!(
        tree.lines().matches("Review pending senders").count() >= 2,
        "{}",
        tree.lines()
    );
    Ok(())
}

#[test]
fn rich_reply_luau_in_the_composer() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    display(
        &mut ws,
        include_str!("../../src/provider/morning_brief.md"),
        true,
    );
    ws.take_outbox();
    let mut cards = Cards::default();
    for label in ["Open card", "Discord", "Review Discord"] {
        press(&mut ws, label)?;
        let outbox = ws.take_outbox();
        let [(provider, owner, message)] = outbox.as_slice() else {
            return Err(format!("unexpected sends {outbox:?}").into());
        };
        assert_eq!(provider, "reply-cards");
        ws.send(
            "provider:reply-cards",
            owner,
            cards.reply(owner, message.clone()),
        );
        ws.flush();
    }
    press(&mut ws, "Add to draft")?;
    assert!(ws.take_outbox().is_empty());
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    assert!(
        tree.lines().matches("Review Discord requests").count() >= 2,
        "{}",
        tree.lines()
    );
    Ok(())
}

#[test]
fn rich_reply_mixed_cards_use_native_controls() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    let reply = r#":::runbook Review
- [x] Build
- [ ] Test
:::
:::diff Changes
file: sample.txt
-old
+new
:::
:::modal Choose
Which channel?
choices: Local | Remote
:::
```sheprd-luau
local ui = require("@sheprd/ui")
return sheprd.mod {
    view = function()
        return ui.card {
            title="Report",
            ui.row {ui.metric {label="Rate",value="95%"},ui.badge {text="Passed",tone="success"}},
            ui.table {columns={"Suite","Tests"},rows={{"Desktop","27"},{"Gateway","40"}}},
            ui.chart {kind="bar",points={{label="A",value=2},{label="B",value=3}}},
            ui.chart {kind="line",points={{label="A",value=2},{label="B",value=3}}},
            ui.slider {id="range",label="Range",min=1,max=10,value=5},
            ui.input {id="query",label="Filter",value="ok"},
            ui.button {label="Forbidden",msg="no",disabled=true},
        }
    end,
}
```"#;
    display(&mut ws, reply, true);
    ws.take_outbox();
    press(&mut ws, "Open card")?;
    let outbox = ws.take_outbox();
    let [(provider, owner, request)] = outbox.as_slice() else {
        return Err("expected one card request".into());
    };
    assert_eq!(provider, "reply-cards");
    ws.send(
        "provider:reply-cards",
        owner,
        Cards::default().reply(owner, request.clone()),
    );
    ws.flush();
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    for label in [
        "Build",
        "Which channel?",
        "Passed",
        "Gateway",
        "Range",
        "Filter",
    ] {
        assert!(
            tree.lines().contains(label),
            "missing {label} in {} {:?}",
            tree.lines(),
            ws.problems()
        );
    }
    assert!(ws.problems().is_empty(), "{:?}", ws.problems());
    assert!(
        tree.nodes
            .iter()
            .any(|n| n.name == "Forbidden" && n.disabled),
        "{}",
        tree.lines()
    );
    press(&mut ws, "Local")?;
    assert!(ws.take_outbox().is_empty());
    Ok(())
}

#[test]
fn composer_switches_agents_for_the_displayed_chat_without_sending_the_draft()
-> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    let mut data = json!({
        "connected": true, "phase": {"kind": "connected"},
        "selected_session": "agent:work", "chat_instance_id": "session-123",
        "selected_session_info": {"agent_id": "main"},
        "active_chat": {
            "id": "agent:work", "status": "live",
            "view": {"agent":"Moltis", "status":"idle", "accepts":true, "rows":[]}
        }
    });
    ws.set_host("moltis", json_to_data(&data));
    ws.send(
        "provider:moltis",
        "chat",
        json_to_data(&json!({
            "reply":"chat-agents", "ok":true, "data":{"agents":[
                {"id":"main","name":"Assistant"}, {"id":"writer","name":"Writer"}
            ]}
        })),
    );
    ws.flush();
    ws.take_outbox();
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    let field = tree
        .nodes
        .iter()
        .find(|node| node.role == "textbox")
        .ok_or("missing composer")?;
    let draft = "Review this\nbefore sending";
    let Acting::Fill {
        owner,
        change: Some(change),
        ..
    } = ws.view_act(
        "chat",
        &|_| true,
        &field.reference,
        &ViewAct::Fill(draft.into()),
    )?
    else {
        return Err("composer is not editable".into());
    };
    ws.send(
        "chat",
        &owner,
        crate::Input::message_at(&change, draft, draft.len()),
    );
    ws.flush();
    press(&mut ws, "Assistant")?;
    press(&mut ws, "Writer")?;
    let outbox = ws.take_outbox();
    let [(provider, _, msg)] = outbox.as_slice() else {
        return Err(format!("unexpected messages {outbox:?}").into());
    };
    assert_eq!(provider, "moltis");
    assert_eq!(msg.get("agent").and_then(Data::as_str), Some("writer"));
    assert_eq!(msg.get("chat").and_then(Data::as_str), Some("agent:work"));
    data["selected_session_info"]["agent_id"] = json!("writer");
    ws.set_host("moltis", json_to_data(&data));
    ws.flush();
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    assert!(tree.lines().contains("before sending"), "{}", tree.lines());
    assert!(tree.nodes.iter().any(|node| node.name == "Writer"));
    ws.send("chat", &owner, "send-draft".into());
    ws.flush();
    let outbox = ws.take_outbox();
    let prompts: Vec<_> = outbox
        .iter()
        .filter_map(|(_, _, msg)| msg.get("prompt").and_then(Data::as_str))
        .collect();
    assert_eq!(prompts, [draft]);
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    assert!(tree.lines().contains("Message Writer"), "{}", tree.lines());
    Ok(())
}
