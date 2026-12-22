use {
    crate::{Acting, Data, Request, ViewAct, Workspace, desktop},
    moonframe::moonframe_core::{Appearance, Node, Platform, WindowState},
    std::error::Error,
};

fn local(epoch: i64, setup: bool) -> Data {
    Data::map([
        ("connected", true.into()),
        ("local_setup", Data::Bool(setup)),
        ("generation", Data::Integer(5)),
        ("data_epoch", Data::Integer(epoch)),
        ("phase", Data::map([("kind", "connected".into())])),
        ("identity", Data::map([("name", "Moltis".into())])),
        (
            "active_server",
            Data::map([("id", "local".into()), ("is_local", true.into())]),
        ),
        ("models", Data::List(vec![])),
        ("chat_instance_id", "test".into()),
    ])
}

fn send(ws: &mut Workspace, msg: impl Into<Data>) {
    ws.send("onboarding", "onboarding", msg.into());
}

fn screen(ws: &Workspace) -> Result<String, String> {
    Ok(ws.view_tree("shell", &|_| true, &|_, _| None)?.lines())
}

fn edit(ws: &mut Workspace, key: &str, value: &str) {
    send(
        ws,
        Data::map([("msg", key.into()), ("value", value.into())]),
    );
}

fn respond(ws: &mut Workspace, id: Data, data: Data) {
    ws.send(
        "moltis",
        "onboarding",
        Data::map([("reply", id), ("ok", true.into()), ("data", data)]),
    );
}

// Drive the actual desktop workspace through its native message boundary.
fn discover(ws: &mut Workspace, flags: Data, auth: Data) -> Result<(), Box<dyn Error>> {
    ws.set_host("moltis", local(2, true));
    let requests = ws.take_outbox();
    for (key, data) in [
        ("flags", flags),
        ("identity", Data::map([("name", "moltis".into())])),
        ("security", auth),
        ("llm", Data::map([("providers", Data::List(vec![]))])),
    ] {
        let msg = requests
            .iter()
            .map(|(_, _, msg)| msg)
            .find(|msg| {
                msg.get("id")
                    .and_then(|id| id.get("key"))
                    .and_then(Data::as_str)
                    == Some(key)
            })
            .ok_or_else(|| format!("missing {key}"))?;
        assert_eq!(msg.get("expected_generation"), Some(&Data::Integer(5)));
        assert_eq!(msg.get("expected_epoch"), Some(&Data::Integer(2)));
        assert_eq!(msg.get("server_id").and_then(Data::as_str), Some("local"));
        respond(ws, msg.get("id").ok_or("missing ID")?.clone(), data);
    }
    Ok(())
}

#[test]
fn native_onboarding_only_sizes_the_mac_welcome_and_restores_once() -> Result<(), Box<dyn Error>> {
    fn sizing(ws: &Workspace) -> Option<&Data> {
        let Node::Stack(shell) = ws.slot("shell")?.view()? else {
            return None;
        };
        shell.children.iter().find_map(|node| {
            let Node::Stack(row) = node else {
                return None;
            };
            row.children.iter().find_map(|child| match child {
                Node::View(view) if view.name == "setup-window" => Some(&view.props),
                _ => None,
            })
        })
    }

    let mut ws = desktop()?;
    let window = |platform| WindowState {
        platform,
        size: Some((900, 680)),
        ..WindowState::default()
    };
    let local_launch = |starting| {
        Data::map([
            ("allows_local", true.into()),
            ("active_server", Data::map([("is_local", true.into())])),
            (
                "phase",
                Data::map([
                    ("kind", "local_not_running".into()),
                    ("starting", Data::Bool(starting)),
                ]),
            ),
        ])
    };
    ws.set_window(window(Platform::Linux));
    ws.set_host("moltis", local_launch(false));
    assert!(sizing(&ws).is_none());
    ws.set_host("moltis", local_launch(true));
    ws.set_window(window(Platform::Macos));
    assert!(sizing(&ws).is_none());
    ws.set_host("moltis", local_launch(false));
    assert_eq!(sizing(&ws), Some(&Data::map([("welcome", true.into())])));

    let saved = Data::map([
        ("width", Data::Integer(900)),
        ("height", Data::Integer(680)),
    ]);
    ws.send(
        "shell",
        "shell",
        Data::map([("before_welcome", saved.clone())]),
    );
    ws.set_host("moltis", local_launch(true));
    assert!(sizing(&ws).is_none());
    discover(&mut ws, Data::Nil, Data::Nil)?;
    assert_eq!(sizing(&ws), Some(&Data::map([("restore", saved)])));
    ws.send(
        "shell",
        "shell",
        Data::map([("restored_window", true.into())]),
    );
    assert!(sizing(&ws).is_none());
    ws.set_host("moltis", local(3, false));
    assert!(sizing(&ws).is_none());
    Ok(())
}

#[test]
fn native_onboarding_appearance_changes_in_place() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    discover(&mut ws, Data::Nil, Data::Nil)?;
    for (label, mode) in [
        ("Dark", Appearance::Dark),
        ("Light", Appearance::Light),
        ("System", Appearance::System),
    ] {
        let settings = ws.view_tree("settings", &|_| true, &|_, _| None)?;
        let option = settings
            .nodes
            .iter()
            .find(|node| node.name == label)
            .ok_or_else(|| format!("missing {label} appearance option"))?;
        let Acting::Send { owner, action } =
            ws.view_act("settings", &|_| true, &option.reference, &ViewAct::Click)?
        else {
            return Err("missing appearance action".into());
        };
        ws.take_requests();
        ws.dispatch(&owner, &action);
        assert!(
            ws.take_requests().iter().any(
                |(_, request)| matches!(request, Request::Appearance(value) if *value == mode)
            )
        );
        ws.set_appearance(mode, Default::default());
        for system_dark in [false, true] {
            ws.set_dark(mode.is_dark(system_dark));
            let tree = ws.view_tree("shell", &|_| true, &|_, _| None)?;
            assert!(tree.nodes.iter().any(|node| node.name == "AI provider"));
            let landscape = if mode.is_dark(system_dark) {
                "art/landscape.png"
            } else {
                "art/landscape-light.png"
            };
            assert!(tree.lines().contains(landscape));
        }
    }
    Ok(())
}

#[test]
fn native_onboarding_guides_setup_and_clears_stale_drafts() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    discover(
        &mut ws,
        Data::Nil,
        Data::map([
            ("auth_disabled", true.into()),
            ("localhost_only", true.into()),
        ]),
    )?;
    let tree = ws.view_tree("shell", &|_| true, &|_, _| None)?;
    assert!(!tree.owners.contains("sidebar"));
    assert!(tree.lines().contains("Choose your AI provider"));
    assert!(!tree.lines().contains("Security"));
    send(
        &mut ws,
        Data::map([("provider", "".into()), ("configure", true.into())]),
    );
    assert!(
        ws.view_tree("shell", &|_| true, &|_, _| None)?
            .owners
            .contains("providers")
    );
    send(&mut ws, "done");
    for title in [
        "What should Moltis help with?",
        "Access Moltis anywhere",
        "Chat where you already are",
        "Meet your assistant",
    ] {
        send(&mut ws, "next");
        assert!(screen(&ws)?.contains(title), "{}", screen(&ws)?);
    }
    edit(&mut ws, "owner", "   ");
    send(&mut ws, "next");
    assert!(screen(&ws)?.contains("Meet your assistant"));
    edit(&mut ws, "owner", "  Alex  ");
    send(&mut ws, "next");
    for (dark, artwork) in [(false, "art/summary-light.png"), (true, "art/summary.png")] {
        ws.set_dark(dark);
        let summary = screen(&ws)?;
        assert!(summary.contains("Almost there, Alex"));
        assert!(summary.contains(artwork));
    }
    send(&mut ws, Data::map([("jump", "identity".into())]));
    assert!(screen(&ws)?.contains("Back to summary"));
    edit(&mut ws, "theme", "  Concise ");
    edit(&mut ws, "emoji", "🌱");
    send(&mut ws, "next");
    assert!(screen(&ws)?.contains("Finish setup"));
    ws.take_outbox();
    send(&mut ws, "finish");
    send(&mut ws, "finish");
    let requests = ws.take_outbox();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].2,
        Data::map([
            (
                "finish_setup",
                Data::map([
                    ("name", "Moltis".into()),
                    ("user_name", "Alex".into()),
                    ("emoji", "🌱".into()),
                    ("theme", "Concise".into())
                ])
            ),
            ("generation", Data::Integer(5)),
            ("epoch", Data::Integer(2))
        ])
    );
    ws.send(
        "moltis",
        "onboarding",
        Data::map([
            ("generation", Data::Integer(5)),
            ("epoch", Data::Integer(2)),
            ("error", "Save failed".into()),
        ]),
    );
    assert!(screen(&ws)?.contains("Save failed"));
    ws.set_host("moltis", local(3, true));
    assert!(!screen(&ws)?.contains("Alex"));
    send(&mut ws, "finish");
    assert!(
        ws.take_outbox()
            .iter()
            .all(|(_, _, m)| m.get("finish_setup").is_none())
    );
    ws.set_host("moltis", local(3, false));
    let chat = ws.view_tree("shell", &|_| true, &|_, _| None)?;
    assert!(chat.owners.contains("sidebar") && chat.owners.contains("chat"));
    assert!(!chat.owners.contains("onboarding"));
    Ok(())
}

#[test]
fn native_onboarding_filters_steps_and_requires_explicit_import() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    discover(
        &mut ws,
        Data::map([
            ("voice_enabled", true.into()),
            ("codex_detected", true.into()),
        ]),
        Data::map([
            ("auth_disabled", true.into()),
            ("localhost_only", false.into()),
        ]),
    )?;
    let first = screen(&ws)?;
    assert!(
        first.contains("Protect your assistant")
            && first.contains("Voice")
            && first.contains("Import")
    );
    let reads = ws.take_outbox();
    assert!(
        reads
            .iter()
            .all(|(_, _, m)| m.get("rpc").and_then(Data::as_str) != Some("codex.import"))
    );
    let scan = reads
        .iter()
        .find(|(_, _, m)| m.get("rpc").and_then(Data::as_str) == Some("codex.detect"))
        .and_then(|(_, _, m)| m.get("id"))
        .ok_or("missing detection request")?;
    respond(
        &mut ws,
        scan.clone(),
        Data::map([("has_memory", true.into())]),
    );
    send(&mut ws, "next");
    assert!(screen(&ws)?.contains("Bring your setup along"));
    send(&mut ws, "import");
    assert!(ws.take_outbox().is_empty());
    send(&mut ws, Data::map([("field", "memory".into())]));
    send(&mut ws, "import");
    send(&mut ws, "import");
    let writes = ws.take_outbox();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0].2.get("rpc").and_then(Data::as_str),
        Some("codex.import")
    );
    assert_eq!(
        writes[0].2.get("params"),
        Some(&Data::map([("memory", true.into())]))
    );
    ws.set_host("moltis", local(3, true));
    respond(
        &mut ws,
        writes[0].2.get("id").ok_or("missing import id")?.clone(),
        Data::map([("total_imported", Data::Integer(1))]),
    );
    assert!(!screen(&ws)?.contains("imported"));
    Ok(())
}

#[test]
fn native_onboarding_signed_in_classic_offers_separate_setup() -> Result<(), Box<dyn Error>> {
    use crate::{Acting, ViewAct};
    let mut ws = desktop()?;
    let classic = |connected: bool, available: bool| {
        Data::map([
            ("allows_local", true.into()),
            ("can_start_desktop", available.into()),
            ("connected", connected.into()),
            ("generation", Data::Integer(9)),
            (
                "active_server",
                Data::map([
                    ("id", "local".into()),
                    ("kind", "direct".into()),
                    ("is_local", true.into()),
                ]),
            ),
        ])
    };
    let view = |workspace: &Workspace| workspace.view_tree("servers", &|_| true, &|_, _| None);
    let label = "Set up a new assistant";
    for (connected, available) in [(false, true), (true, false)] {
        ws.set_host("moltis", classic(connected, available));
        assert!(!view(&ws)?.lines().contains(label));
    }
    ws.set_host("moltis", classic(true, true));
    let tree = view(&ws)?;
    let button = tree
        .nodes
        .iter()
        .find(|node| node.name == label)
        .ok_or("setup action missing")?;
    let Acting::Send { owner, action } =
        ws.view_act("servers", &|_| true, &button.reference, &ViewAct::Click)?
    else {
        return Err("setup action did not send".into());
    };
    ws.take_outbox();
    ws.dispatch(&owner, &action);
    let requests = ws.take_outbox();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].2,
        Data::map([
            ("id", "select-server".into()),
            ("select_server", "desktop-local".into()),
            ("server_id", "local".into()),
            ("generation", Data::Integer(9)),
        ])
    );
    Ok(())
}

#[test]
fn native_onboarding_history_requires_separate_consent() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    discover(
        &mut ws,
        Data::map([("codex_detected", true.into())]),
        Data::map([("setup_required", false.into())]),
    )?;
    let reads = ws.take_outbox();
    let scan = reads
        .iter()
        .find(|(_, _, m)| m.get("rpc").and_then(Data::as_str) == Some("history.scan"))
        .and_then(|(_, _, m)| m.get("id"))
        .ok_or("missing history scan")?;
    respond(
        &mut ws,
        scan.clone(),
        Data::map([(
            "sources",
            Data::List(vec![Data::map([
                ("source", "codex".into()),
                ("count", Data::Integer(3)),
            ])]),
        )]),
    );
    assert!(screen(&ws)?.contains("Import conversations"));
    send(&mut ws, "history");
    let writes = ws.take_outbox();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0].2.get("rpc").and_then(Data::as_str),
        Some("history.import")
    );
    assert_eq!(
        writes[0].2.get("params"),
        Some(&Data::map([
            ("source", "codex".into()),
            ("memory", false.into()),
            (
                "review",
                Data::map([("suggest", false.into()), ("recent", false.into())])
            ),
        ]))
    );
    respond(
        &mut ws,
        writes[0].2.get("id").ok_or("no write ID")?.clone(),
        Data::map([
            ("imported", Data::Integer(3)),
            ("skipped", Data::Integer(0)),
            ("failed", Data::Integer(0)),
            ("memory_errors", Data::Integer(0)),
        ]),
    );
    ws.take_outbox();
    send(&mut ws, Data::map([("range", "chosen".into())]));
    let reads = ws.take_outbox();
    assert_eq!(
        reads[0].2.get("rpc").and_then(Data::as_str),
        Some("history.preview")
    );
    respond(
        &mut ws,
        reads[0].2.get("id").ok_or("missing preview")?.clone(),
        Data::map([(
            "chats",
            Data::List(vec![Data::map([
                ("key", "import:demo".into()),
                ("revision", "v1".into()),
                ("title", "Tea preferences".into()),
                ("messages", Data::Integer(2)),
            ])]),
        )]),
    );
    assert!(screen(&ws)?.contains("Tea preferences"));
    send(&mut ws, "history");
    assert!(ws.take_outbox().is_empty());
    send(&mut ws, Data::map([("chat", Data::Integer(1))]));
    send(&mut ws, "learn");
    send(&mut ws, "history");
    let writes = ws.take_outbox();
    let options = writes[0]
        .2
        .get("params")
        .and_then(|p| p.get("review"))
        .ok_or("no review")?;
    assert_eq!(
        options.get("selection"),
        Some(&Data::map([("import:demo", "v1".into())]))
    );
    assert_eq!(options.get("suggest"), Some(&Data::Bool(true)));
    let suggestions = (0..48)
        .map(|index| {
            let id = if index == 0 {
                "tea".to_owned()
            } else {
                format!("item{index}")
            };
            Data::map([
                ("id", id.into()),
                ("key", "import:demo".into()),
                ("title", format!("Preference {index}").into()),
                (
                    "category",
                    if index % 2 == 0 {
                        "About you"
                    } else {
                        "Workflow"
                    }
                    .into(),
                ),
                ("text", "I prefer tea".into()),
                ("mentions", Data::Integer(2)),
            ])
        })
        .collect();
    respond(
        &mut ws,
        writes[0].2.get("id").ok_or("no import ID")?.clone(),
        Data::map([
            ("imported", Data::Integer(0)),
            ("skipped", Data::Integer(1)),
            ("failed", Data::Integer(0)),
            ("memory_errors", Data::Integer(0)),
            ("suggestions", Data::List(suggestions)),
        ]),
    );
    ws.take_outbox();
    assert!(screen(&ws)?.contains("Review suggested memories"));
    send(&mut ws, "save-ideas");
    assert!(ws.take_outbox().is_empty());
    send(&mut ws, Data::map([("idea", Data::Integer(1))]));
    edit(&mut ws, "edit:1", "I prefer green tea");
    assert!(screen(&ws)?.contains("Page 1 of 10"));
    assert!(!screen(&ws)?.contains("Preference 47"));
    send(&mut ws, Data::map([("memoryFilter", "Workflow".into())]));
    send(&mut ws, "next-ideas");
    assert!(screen(&ws)?.contains("Page 2 of 5"));
    assert!(screen(&ws)?.contains("Preference 11"));
    send(&mut ws, "toggle-page");
    assert!(screen(&ws)?.contains("6 of 48 selected"));
    send(&mut ws, Data::map([("memoryFilter", "Selected".into())]));
    assert!(screen(&ws)?.contains("Page 1 of 2"));
    send(&mut ws, "next-ideas");
    send(&mut ws, "toggle-page");
    assert!(screen(&ws)?.contains("5 of 48 selected"));
    send(&mut ws, Data::map([("memoryFilter", "Workflow".into())]));
    send(&mut ws, "next-ideas");
    send(&mut ws, "toggle-page");
    send(&mut ws, "toggle-page");
    assert!(screen(&ws)?.contains("1 of 48 selected"));
    assert!(ws.take_outbox().is_empty());
    send(&mut ws, "save-ideas");
    let writes = ws.take_outbox();
    assert_eq!(
        writes[0].2.get("rpc").and_then(Data::as_str),
        Some("history.remember")
    );
    assert_eq!(
        writes[0].2.get("params"),
        Some(&Data::map([(
            "items",
            Data::List(vec![Data::map([
                ("key", "import:demo".into()),
                ("id", "tea".into()),
                ("text", "I prefer green tea".into())
            ])])
        )]))
    );
    Ok(())
}
