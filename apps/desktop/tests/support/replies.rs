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
    press_nth(ws, name, 0)
}

fn press_nth(ws: &mut Workspace, name: &str, index: usize) -> Result<(), Box<dyn Error>> {
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    let button = tree
        .nodes
        .iter()
        .filter(|n| n.name == name && !n.disabled)
        .nth(index)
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

fn action_chat() -> serde_json::Value {
    let mut answer = Reply::new("work", 2, "Moltis", "Hello **there**", true, false);
    answer.actions = Some(Box::new(moltis_desktop_chat::rich_reply::ReplyActions {
        id: "reply-9-4-2".into(),
        session: "work".into(),
        generation: 9,
        epoch: 4,
        voice: true,
        player_error: None,
        feedback: true,
        working: false,
        target: moltis_desktop_chat::rich_reply::ReplyTarget {
            run_id: Some("run7".into()),
            index: Some(7),
            audio: None,
        },
    }));
    json!({
        "connected":true, "phase":{"kind":"connected"}, "generation":9, "data_epoch":4,

        "chat_instance_id":"work", "selected_session":"work", "active_chat":{
            "id":"work", "status":"live","view":{"agent":"Moltis","status":"idle","accepts":true,
            "rows":[{"type":"answer","key":"a-2","text":answer,"streaming":false}]}
        }
    })
}

fn action(ws: &mut Workspace, label: &str) -> Result<(String, serde_json::Value), Box<dyn Error>> {
    ws.take_outbox();
    press(ws, label)?;
    let messages = ws.take_outbox();
    let [(provider, owner, msg)] = messages.as_slice() else {
        return Err(format!("unexpected {label} sends {messages:?}").into());
    };
    assert_eq!(provider, "moltis");
    let msg = moltis_desktop_chat::data_conv::data_to_json(msg);
    assert_eq!(msg["chat"], "work");
    assert_eq!(msg["expected_generation"], 9);
    assert_eq!(msg["reply_epoch"], 4);
    Ok((owner.clone(), msg))
}

#[test]
fn knowledge_save_reviews_before_write_and_returns_to_chat() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    ws.set_host("moltis", json_to_data(&action_chat()));
    ws.flush();
    let (_, request) = action(&mut ws, "Save to Knowledge")?;
    assert_eq!(request["knowledge_draft"], "Hello **there**");
    let draft = json!({"reply":"knowledge-draft", "draft":{
        "id":"draft1", "session":"work", "generation":9, "epoch":4,
        "source":"abc", "title":"../Design", "server":"Studio", "created":"2026-01-01",
        "full":"## You\n\nQuestion", "single":"Hello **there**", "mode":"summary"
    }});
    ws.send("provider:moltis", "chat", json_to_data(&draft));
    ws.flush();
    press(&mut ws, "This reply")?;
    assert!(ws.take_outbox().is_empty());
    press(&mut ws, "Save note")?;
    let outbox = ws.take_outbox();
    let [(provider, owner, create)] = outbox.as_slice() else {
        return Err(format!("unexpected sends {outbox:?}").into());
    };
    assert_eq!(
        (provider.as_str(), owner.as_str()),
        ("moonbase:app", "chat")
    );
    let msg = moltis_desktop_chat::data_conv::data_to_json(create);
    assert_eq!(msg["create"]["path"], "notes/-Design.md");
    assert_eq!(msg["create"]["unique"], true);
    assert!(msg["create"]["text"].as_str().is_some_and(
        |text| text.contains("moltis_source_id: abc") && text.ends_with("Hello **there**")
    ));
    ws.send(
        "provider:moonbase:app",
        "chat",
        json_to_data(&json!({"reply":"draft1","ok":true,"path":"notes/-Design.md"})),
    );
    ws.flush();
    assert!(
        ws.view_tree("chat", &|_| true, &|_, _| None)?
            .lines()
            .contains("Open note")
    );
    assert!(ws.problems().is_empty(), "{:?}", ws.problems());
    Ok(())
}

#[test]
fn knowledge_summary_is_opt_in_and_cancel_discards_draft() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    ws.set_host("moltis", json_to_data(&action_chat()));
    ws.flush();
    assert_eq!(
        action(&mut ws, "Save conversation to Knowledge")?.1["knowledge_draft"],
        true
    );
    let draft = json!({"reply":"knowledge-draft", "draft":{
        "id":"draft2", "session":"work", "generation":9, "epoch":4,
        "model":"ollama::qwen3:32b", "model_label":"Qwen 3 32B",
        "source":"abc", "title":"Design", "server":"Studio", "created":"2026-01-01",
        "full":"## You\n\nQuestion", "single":"Hello", "mode":"full"
    }});
    ws.send("provider:moltis", "chat", json_to_data(&draft));
    ws.flush();
    press(&mut ws, "Summary")?;
    assert!(ws.take_outbox().is_empty());
    assert!(
        ws.view_tree("chat", &|_| true, &|_, _| None)?
            .lines()
            .contains("Studio (Qwen 3 32B)")
    );
    press(&mut ws, "Generate summary")?;
    let outbox = ws.take_outbox();
    let [(provider, owner, request)] = outbox.as_slice() else {
        return Err(format!("unexpected sends {outbox:?}").into());
    };
    assert_eq!(provider, "moltis");
    let request = moltis_desktop_chat::data_conv::data_to_json(request);
    assert_eq!(request["model"], "ollama::qwen3:32b");
    assert!(
        request["knowledge_prompt"]
            .as_str()
            .is_some_and(|text| text.contains("Question"))
    );
    ws.send(
        "provider:moltis",
        owner,
        json_to_data(&json!({"reply":"draft2","ok":true,"data":{"text":"Generated text"}})),
    );
    ws.flush();
    assert!(
        ws.view_tree("chat", &|_| true, &|_, _| None)?
            .lines()
            .contains("Generated text")
    );
    press(&mut ws, "Cancel")?;
    assert!(ws.take_outbox().is_empty());
    assert!(
        !ws.view_tree("chat", &|_| true, &|_, _| None)?
            .lines()
            .contains("Generated text")
    );
    assert!(ws.problems().is_empty(), "{:?}", ws.problems());
    Ok(())
}

#[test]
fn rich_reply_toolbar_targets_the_selected_answer() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    ws.set_host("moltis", json_to_data(&action_chat()));
    ws.flush();
    let (_, fork) = action(&mut ws, "Fork into new session")?;
    assert_eq!(fork["rpc"], "sessions.fork");
    assert_eq!(fork["params"], json!({"key":"work","forkPoint":8}));
    let (_, play) = action(&mut ws, "Voice it")?;
    assert_eq!(play["voice"], "play");
    assert_eq!(play["target"]["run_id"], "run7");
    assert_eq!(play["target"]["index"], 7);
    assert_eq!(action(&mut ws, "Stop voice")?.1["voice"], "stop");
    for (label, signal) in [
        ("Good response", "positive"),
        ("Bad response", "negative"),
        ("Remove rating", "clear"),
    ] {
        let (owner, vote) = action(&mut ws, label)?;
        assert_eq!(vote["rpc"], "feedback.submit");
        assert_eq!(
            vote["params"],
            json!({"sessionKey":"work","messageId":"run7","signal":signal})
        );
        ws.send(
            "provider:moltis",
            &owner,
            json_to_data(&json!({"reply":"rate","ok":true,"data":{"ok":true}})),
        );
        ws.flush();
    }
    assert!(ws.problems().is_empty(), "{:?}", ws.problems());
    Ok(())
}

#[test]
fn rich_reply_retry_presets() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    ws.set_host("moltis", json_to_data(&action_chat()));
    ws.flush();
    for (name, text) in [
        ("Try again", "Please try again with a different response."),
        (
            "Add details",
            "Please provide more details and expand on your answer.",
        ),
        (
            "More concise",
            "Please be more concise and brief in your response.",
        ),
    ] {
        press(&mut ws, "Retry")?;
        let (owner, send) = action(&mut ws, name)?;
        assert_eq!(send["prompt"], text);
        ws.send(
            "provider:moltis",
            &owner,
            json_to_data(&json!({"reply":"retry","ok":true})),
        );
        ws.flush();
    }
    Ok(())
}

#[test]
fn rich_reply_toolbar_requires_final_and_supported_actions() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    let mut data = action_chat();
    let actions = &mut data["active_chat"]["view"]["rows"][0]["text"]["actions"];
    actions["voice"] = false.into();
    actions["feedback"] = false.into();
    for streaming in [true, false] {
        data["active_chat"]["view"]["rows"][0]["streaming"] = streaming.into();
        ws.set_host("moltis", json_to_data(&data));
        ws.flush();
        let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
        for name in ["Voice it", "Good response", "Bad response"] {
            assert!(!tree.nodes.iter().any(|n| n.name == name));
        }
        for name in ["Retry", "Fork into new session", "Copy reply as Markdown"] {
            assert_eq!(
                tree.nodes.iter().any(|n| n.name == name),
                !streaming,
                "{}",
                tree.lines()
            );
        }
    }
    Ok(())
}

#[test]
fn rich_reply_no_player_blocks_generation_and_saved_playback() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    let mut data = action_chat();
    let help = "Install FFmpeg with ffplay on PATH and restart Moltis to play voice clips.";
    for saved in [false, true] {
        let actions = &mut data["active_chat"]["view"]["rows"][0]["text"]["actions"];
        actions["player_error"] = help.into();
        if saved {
            actions["target"]["audio"] = "media/work/clip.ogg".into();
            actions["voice"] = false.into();
        }
        ws.set_host("moltis", json_to_data(&data));
        ws.flush();
        ws.take_outbox();
        press(&mut ws, help)?;
        let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
        assert!(
            !tree
                .nodes
                .iter()
                .any(|n| matches!(n.name.as_str(), "Voice it" | "Play voice"))
        );
        assert!(
            tree.nodes
                .iter()
                .any(|n| n.role == "text" && n.name == help),
            "{}",
            tree.lines()
        );
        assert!(tree.nodes.iter().any(|n| n.name == "Retry" && !n.disabled));
        assert!(ws.take_outbox().is_empty());
        press(&mut ws, help)?;
    }
    Ok(())
}

#[test]
fn rich_reply_delayed_responses_stay_with_their_answer() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    let mut data = action_chat();
    let first = data["active_chat"]["view"]["rows"][0].clone();
    let answer = |i: usize| {
        let mut row = first.clone();
        row["key"] = format!("a-{i}").into();
        row["text"]["body"] = format!("Answer {i}").into();
        let actions = &mut row["text"]["actions"];
        actions["id"] = format!("reply-9-4-{i}").into();
        actions["target"] = json!({"index":i,"run_id":format!("run{i}")});
        row
    };
    data["active_chat"]["view"]["rows"] = json!([answer(2), answer(4)]);
    ws.set_host("moltis", json_to_data(&data));
    ws.flush();
    let (owner, vote) = action(&mut ws, "Good response")?;
    assert_eq!(vote["params"]["messageId"], "run2");
    press_nth(&mut ws, "Retry", 1)?;
    data["active_chat"]["view"]["rows"] = json!([answer(2), answer(4), answer(6)]);
    ws.set_host("moltis", json_to_data(&data));
    ws.flush();
    ws.send(
        "provider:moltis",
        &owner,
        json_to_data(&json!({"reply":"rate","ok":true,"data":{"ok":true}})),
    );
    ws.flush();
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    let ratings: Vec<_> = tree
        .nodes
        .iter()
        .map(|n| n.name.as_str())
        .filter(|n| matches!(*n, "Remove rating" | "Good response"))
        .collect();
    assert_eq!(ratings, ["Remove rating", "Good response", "Good response"]);
    assert_eq!(
        tree.nodes.iter().filter(|n| n.name == "Try again").count(),
        1
    );
    let (other, request) = action(&mut ws, "Add details")?;
    assert_ne!(owner, other);
    assert_eq!(request["id"], "retry");
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    let busy: Vec<_> = tree
        .nodes
        .iter()
        .filter(|n| n.name == "Retry")
        .map(|n| n.disabled)
        .collect();
    assert_eq!(busy, [false, true, false]);
    ws.send(
        "provider:moltis",
        &other,
        json_to_data(&json!({"reply":"retry","ok":false,"error":"Follow-up failed"})),
    );
    ws.flush();
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    let order: Vec<_> = tree
        .nodes
        .iter()
        .map(|n| n.name.as_str())
        .filter(|n| n.starts_with("Answer ") || *n == "Follow-up failed")
        .collect();
    assert_eq!(order, [
        "Answer 2",
        "Answer 4",
        "Follow-up failed",
        "Answer 6"
    ]);
    assert!(ws.problems().is_empty(), "{:?}", ws.problems());
    Ok(())
}
