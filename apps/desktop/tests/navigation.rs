use {
    moonframe::moonframe_core::{
        Acting, AppLayer, Command, Data, Request, Roots, ViewAct, WindowRequest, Workspace,
    },
    std::{path::Path, process::Command as Process},
};

fn desktop_workspace() -> Result<Workspace, Box<dyn std::error::Error>> {
    // Use the same toolbox the executable resolved for this checkout.
    let check = Process::new(env!("CARGO_BIN_EXE_moltis-desktop"))
        .args(["--no-user", "--check"])
        .output()?;
    assert!(
        check.status.success(),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );
    let output = String::from_utf8(check.stdout)?;
    let toolbox = output
        .lines()
        .find_map(|line| line.strip_prefix("ok: "))
        .and_then(|roots| roots.split_once(" + "))
        .ok_or("desktop check did not report its toolbox path")?
        .0;
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
    let roots = Roots::bundled(toolbox.into(), vec![], AppLayer {
        path: app,
        keep: vec![],
    });
    let mut workspace = Workspace::open(roots, false);
    workspace.take_requests();

    Ok(workspace)
}

#[test]
fn management_pages_share_a_window_while_chat_stays_mounted()
-> Result<(), Box<dyn std::error::Error>> {
    let mut workspace = desktop_workspace()?;
    let main_view = |workspace: &Workspace| workspace.view_tree("shell", &|_| true, &|_, _| None);
    let initial = main_view(&workspace)?;
    assert!(initial.owners.contains("chat") && initial.owners.contains("sidebar"));
    assert!(initial.nodes.iter().any(|node| node.name == "Settings"));

    for page in [
        "settings",
        "servers",
        "agents",
        "projects",
        "skills",
        "mcp",
        "channels",
        "providers",
        "crons",
        "connectors",
        "webhooks",
        "hooks",
        "monitoring",
        "logs",
        "audit",
        "nodes",
    ] {
        let message = Data::map([("page", page.into())]);
        workspace.send("sidebar", "shell", message.clone());
        assert!(
            workspace
                .take_requests()
                .iter()
                .any(|(_, request)| matches!(
                    request, Request::Window(WindowRequest::Open { name, send: Some(sent), .. })
                        if name == "settings-window" && *sent == message
                ))
        );
        let settings = workspace.view_tree("settings-window", &|_| true, &|_, _| None)?;
        assert!(
            settings.owners.contains(page),
            "{page} missing from Settings"
        );
        assert_eq!(main_view(&workspace)?, initial);
    }
    workspace.send("servers", "shell", Data::map([("page", "chat".into())]));
    assert!(
        workspace
            .take_requests()
            .contains(&("shell".into(), Request::Command(Command::Activate)))
    );
    // Exercise the real Luau updates and inspect the resulting provider messages.
    workspace.set_host(
        "moltis",
        Data::map([
            ("connected", Data::Bool(true)),
            ("selected_session", "agent:work".into()),
            ("chat_instance_id", "session-123".into()),
            ("web_url", "https://example.test".into()),
        ]),
    );
    workspace.take_outbox();
    workspace.send(
        "chat",
        "chat",
        Data::map([("set_session_agent", "writer".into())]),
    );
    let outbox = workspace.take_outbox();
    let (_, _, request) = outbox
        .iter()
        .find(|(_, _, msg)| msg.get("rpc").and_then(Data::as_str) == Some("agents.set_session"))
        .ok_or("agent switch did not send RPC")?;
    assert_eq!(
        request
            .get("params")
            .and_then(|params| params.get("session_key"))
            .and_then(Data::as_str),
        Some("agent:work")
    );
    workspace.send(
        "hooks",
        "hooks",
        Data::map([(
            "edit_hook",
            Data::map([
                ("source", "user".into()),
                ("name", "on-save".into()),
                ("body", "original".into()),
            ]),
        )]),
    );
    workspace.send(
        "hooks",
        "hooks",
        Data::map([("msg", "edit-content".into()), ("value", "updated".into())]),
    );
    workspace.send("hooks", "hooks", "save-hook".into());
    let outbox = workspace.take_outbox();
    let (_, _, request) = outbox
        .iter()
        .find(|(_, _, msg)| msg.get("rpc").and_then(Data::as_str) == Some("hooks.save"))
        .ok_or("hook editor did not send RPC")?;
    assert_eq!(
        request.get("params"),
        Some(&Data::map([
            ("name", "on-save".into()),
            ("content", "updated".into())
        ]))
    );
    workspace.send("projects", "projects", "new-project".into());
    workspace.send(
        "projects",
        "projects",
        Data::map([
            ("msg", "form-dir".into()),
            ("value", "/tmp/new-project".into()),
        ]),
    );
    workspace.send("projects", "projects", "save-project".into());
    let outbox = workspace.take_outbox();
    let (_, _, request) = outbox
        .iter()
        .find(|(_, _, msg)| msg.get("rpc").and_then(Data::as_str) == Some("projects.upsert"))
        .ok_or("project did not send RPC")?;
    assert_eq!(
        request
            .get("params")
            .and_then(|params| params.get("code_index_enabled"))
            .and_then(Data::as_bool),
        Some(true)
    );
    workspace.take_requests();
    for (url, opens) in [
        ("https://example.test/docs", true),
        ("file:///example", false),
        ("custom:example", false),
    ] {
        workspace.send(
            "chat",
            "chat",
            Data::map([("msg", "open-link".into()), ("url", url.into())]),
        );
        assert_eq!(
            workspace
                .take_requests()
                .iter()
                .any(|(_, request)| matches!(request, Request::Open(address) if address == url)),
            opens
        );
    }
    workspace.take_outbox();
    workspace.send("nodes", "nodes", "ask-clean".into());
    assert!(workspace.take_outbox().is_empty());
    workspace.send("nodes", "nodes", "cancel-clean".into());
    workspace.send("nodes", "nodes", "clean-containers".into());
    assert!(workspace.take_outbox().is_empty());
    workspace.send("nodes", "nodes", "ask-clean".into());
    workspace.send("nodes", "nodes", "clean-containers".into());
    let cleanup = workspace.take_outbox();
    assert!(cleanup.iter().any(|(_, _, msg)| {
        msg.get("http")
            .and_then(|http| http.get("path"))
            .and_then(Data::as_str)
            == Some("/api/sandbox/containers/clean")
    }));
    let mut reads = Vec::new();
    for path in ["FIRST.md", "SECOND.md"] {
        workspace.send("agents", "agents", Data::map([("open_file", path.into())]));
        let outbox = workspace.take_outbox();
        reads.push(
            outbox
                .iter()
                .find_map(|(_, _, msg)| msg.get("id").cloned())
                .ok_or("missing read id")?,
        );
    }
    workspace.send("agents", "agents", "save-file".into());
    assert!(workspace.take_outbox().is_empty());
    for (index, content) in [(1, "second"), (0, "first")] {
        workspace.send(
            "agents",
            "agents",
            Data::map([
                ("reply", reads[index].clone()),
                ("ok", true.into()),
                ("data", Data::map([("content", content.into())])),
            ]),
        );
    }
    workspace.send("agents", "agents", "save-file".into());
    let outbox = workspace.take_outbox();
    let saved = outbox
        .iter()
        .find_map(|(_, _, msg)| msg.get("params"))
        .ok_or("missing file save")?;
    assert_eq!(saved.get("path").and_then(Data::as_str), Some("SECOND.md"));
    assert_eq!(saved.get("content").and_then(Data::as_str), Some("second"));
    workspace.send(
        "skills",
        "skills",
        Data::map([
            ("reply", "sk-scan".into()),
            ("ok", true.into()),
            (
                "data",
                Data::map([(
                    "results",
                    Data::map([("finding", "manual review required".into())]),
                )]),
            ),
        ]),
    );
    let skills = workspace
        .slot("skills")
        .and_then(|slot| slot.state())
        .ok_or("missing skills state")??;
    assert_eq!(
        skills.get("scan_summary").and_then(Data::as_str),
        Some("finding: manual review required")
    );
    let job = Data::map([
        ("id", "job".into()),
        ("name", "Check".into()),
        ("sessionTarget", "isolated".into()),
        (
            "schedule",
            Data::map([
                ("kind", "every".into()),
                ("every_ms", Data::Integer(3000)),
                ("anchor_ms", Data::Integer(1000)),
            ]),
        ),
        (
            "payload",
            Data::map([
                ("kind", "agentTurn".into()),
                ("message", "Check status".into()),
                ("agent_id", "ops".into()),
            ]),
        ),
    ]);
    workspace.send("crons", "crons", Data::map([("edit_job", job)]));
    for system in [false, true] {
        if system {
            workspace.send(
                "crons",
                "crons",
                Data::map([("payload_kind", "systemEvent".into())]),
            );
        }
        workspace.send("crons", "crons", "save-job".into());
        let outbox = workspace.take_outbox();
        let patch = outbox
            .iter()
            .find(|(_, _, msg)| msg.get("rpc").and_then(Data::as_str) == Some("cron.update"))
            .and_then(|(_, _, msg)| msg.get("params"))
            .and_then(|params| params.get("patch"))
            .ok_or("missing cron patch")?;
        let schedule = patch.get("schedule").ok_or("missing schedule")?;
        assert_eq!(schedule.get("every_ms").and_then(Data::as_i64), Some(3000));
        assert_eq!(schedule.get("anchor_ms").and_then(Data::as_i64), Some(1000));
        let payload = patch.get("payload").ok_or("missing payload")?;
        assert_eq!(
            payload.get("agent_id").and_then(Data::as_str),
            if system {
                None
            } else {
                Some("ops")
            }
        );
        assert_eq!(
            patch.get("sessionTarget").and_then(Data::as_str),
            Some(if system {
                "main"
            } else {
                "isolated"
            })
        );
    }
    workspace.send("agents", "agents", Data::map([("tab", "files".into())]));
    workspace.send(
        "mcp",
        "mcp",
        Data::map([("msg", "form-name".into()), ("value", "first-host".into())]),
    );
    workspace.send("mcp", "mcp", "add-server".into());
    workspace.take_outbox();
    for connected in [false, true] {
        let snapshot = Data::map([
            ("generation", Data::Integer(7)),
            ("connected", connected.into()),
        ]);
        workspace.set_host("moltis", snapshot);
    }
    let mcp = workspace
        .slot("mcp")
        .and_then(|slot| slot.state())
        .ok_or("missing MCP state")??;
    assert_eq!(mcp.get("saving").and_then(Data::as_bool), Some(false));
    assert_eq!(mcp.get("form_name").and_then(Data::as_str), Some(""));
    let requests = workspace.take_outbox();
    assert!(
        requests
            .iter()
            .any(|(_, _, msg)| msg.get("rpc").and_then(Data::as_str) == Some("agents.files.list"))
    );
    workspace.send(
        "settings",
        "settings",
        Data::map([("section", "config".into())]),
    );
    let config_reply = Data::map([
        ("reply", "st-cfg".into()),
        ("ok", true.into()),
        ("data", Data::map([("toml", "saved".into())])),
    ]);
    workspace.send("settings", "settings", config_reply.clone());
    workspace.send(
        "settings",
        "settings",
        Data::map([("msg", "cfg-toml".into()), ("value", "unsaved".into())]),
    );
    workspace.take_outbox();
    workspace.set_host(
        "moltis",
        Data::map([("generation", Data::Integer(7)), ("connected", true.into())]),
    );
    assert!(
        !workspace
            .take_outbox()
            .iter()
            .any(|(_, _, req)| req.get("id").and_then(Data::as_str) == Some("st-cfg"))
    );
    workspace.send("settings", "settings", config_reply);
    let settings = workspace
        .slot("settings")
        .and_then(|slot| slot.state())
        .ok_or("missing settings state")??;
    assert_eq!(
        settings.get("config_toml").and_then(Data::as_str),
        Some("unsaved")
    );
    Ok(())
}

fn connect(workspace: &mut Workspace, name: &str, url: &str, generation: i64) {
    workspace.set_host(
        "moltis",
        Data::map([
            ("connected", true.into()),
            ("generation", Data::Integer(generation)),
            (
                "active_server",
                Data::map([("name", name.into()), ("address", url.into())]),
            ),
            ("web_url", url.into()),
        ]),
    );
}

fn channel_action(
    workspace: &Workspace,
    label: &str,
) -> Result<Acting, Box<dyn std::error::Error>> {
    let tree = workspace.view_tree("channels", &|_| true, &|_, _| None)?;
    let button = tree
        .nodes
        .iter()
        .find(|node| node.role == "button" && node.name == label)
        .ok_or_else(|| format!("missing channel button {label}"))?;
    Ok(workspace.view_act("channels", &|_| true, &button.reference, &ViewAct::Click)?)
}

fn click(workspace: &mut Workspace, label: &str) -> Result<(), Box<dyn std::error::Error>> {
    let Acting::Send { owner, action } = channel_action(workspace, label)? else {
        return Err(format!("button {label} has no action").into());
    };
    workspace.dispatch(&owner, &action);
    Ok(())
}

#[test]
fn sender_approval_stays_with_the_open_account() -> Result<(), Box<dyn std::error::Error>> {
    let mut workspace = desktop_workspace()?;
    connect(&mut workspace, "Laptop", "http://localhost:13131", 4);
    let open = |workspace: &mut Workspace, account: &str, generation| {
        workspace.send(
            "channels",
            "channels",
            Data::map([
                ("generation", Data::Integer(generation)),
                (
                    "open_senders",
                    Data::map([("type", "telegram".into()), ("account_id", account.into())]),
                ),
            ]),
        );
        workspace
            .take_outbox()
            .into_iter()
            .find(|(_, _, req)| {
                req.get("rpc").and_then(Data::as_str) == Some("channels.senders.list")
            })
            .and_then(|(_, _, req)| req.get("id").cloned())
            .ok_or("missing sender request")
    };
    let deliver = |workspace: &mut Workspace, reply: Data, peer: &str| {
        workspace.send(
            "provider:moltis",
            "channels",
            Data::map([
                ("reply", reply),
                ("ok", true.into()),
                (
                    "data",
                    Data::map([(
                        "senders",
                        Data::List(vec![Data::map([
                            ("peer_id", peer.into()),
                            ("allowed", false.into()),
                            ("otp_pending", Data::map([("code", "123456".into())])),
                        ])]),
                    )]),
                ),
            ]),
        );
    };
    let first = open(&mut workspace, "first", 4)?;
    let second = open(&mut workspace, "second", 4)?;
    deliver(&mut workspace, first.clone(), "101");
    let assert_loading = |workspace: &Workspace| -> Result<(), Box<dyn std::error::Error>> {
        let tree = workspace.view_tree("channels", &|_| true, &|_, _| None)?;
        assert!(
            tree.nodes
                .iter()
                .any(|node| node.name == "Loading senders…")
        );
        assert!(!tree.nodes.iter().any(|node| node.name == "Approve"));
        Ok(())
    };
    assert_loading(&workspace)?;
    deliver(&mut workspace, second, "202");
    assert!(
        workspace
            .view_tree("channels", &|_| true, &|_, _| None)?
            .nodes
            .iter()
            .any(|node| node.name == "Pending OTP: 123456")
    );
    let Acting::Send { owner, action } = channel_action(&workspace, "Approve")? else {
        return Err("missing approval action".into());
    };
    let third = open(&mut workspace, "third", 4)?;
    deliver(&mut workspace, third, "303");
    workspace.dispatch(&owner, &action);
    assert!(
        workspace.take_outbox().is_empty(),
        "stale approval crossed accounts"
    );
    click(&mut workspace, "Approve")?;
    let outbox = workspace.take_outbox();
    let request = outbox
        .iter()
        .map(|(_, _, req)| req)
        .find(|req| req.get("rpc").and_then(Data::as_str) == Some("channels.senders.approve"))
        .ok_or("missing approval")?;
    assert_eq!(request.get("expected_generation"), Some(&Data::Integer(4)));
    let params = request.get("params").ok_or("missing approval params")?;
    assert_ne!(params.get("role").and_then(Data::as_str), Some("operator"));
    for (key, expected) in [
        ("account_id", "third"),
        ("type", "telegram"),
        ("identifier", "303"),
        ("peer_id", "303"),
    ] {
        assert_eq!(params.get(key).and_then(Data::as_str), Some(expected));
    }
    workspace.send(
        "provider:moltis",
        "channels",
        Data::map([
            (
                "reply",
                request.get("id").ok_or("missing approval id")?.clone(),
            ),
            ("ok", true.into()),
        ]),
    );
    assert!(workspace.take_outbox().iter().any(|(_, _, req)| {
        req.get("rpc").and_then(Data::as_str) == Some("channels.senders.list")
            && req
                .get("params")
                .and_then(|p| p.get("account_id"))
                .and_then(Data::as_str)
                == Some("third")
    }));
    // A new connection can reuse the same account name and request number.
    connect(&mut workspace, "Remote", "https://remote.test", 5);
    let remote = open(&mut workspace, "first", 5)?;
    deliver(&mut workspace, first, "101");
    assert_loading(&workspace)?;
    deliver(&mut workspace, remote, "404");
    click(&mut workspace, "Deny / Revoke")?;
    assert!(workspace.take_outbox().iter().any(|(_, _, req)| {
        req.get("rpc").and_then(Data::as_str) == Some("channels.senders.deny")
            && req.get("expected_generation") == Some(&Data::Integer(5))
            && req
                .get("params")
                .and_then(|p| p.get("identifier"))
                .and_then(Data::as_str)
                == Some("404")
    }));
    Ok(())
}

fn status_request(workspace: &mut Workspace) -> Result<Data, Box<dyn std::error::Error>> {
    workspace
        .take_outbox()
        .into_iter()
        .find(|(_, _, req)| req.get("rpc").and_then(Data::as_str) == Some("channels.status"))
        .and_then(|(_, _, req)| req.get("id").cloned())
        .ok_or_else(|| "missing channel status request".into())
}

fn telegram_status(workspace: &mut Workspace, reply: Data, account: &str, extra: Data) {
    workspace.send(
        "provider:moltis",
        "channels",
        Data::map([
            ("reply", reply),
            ("ok", true.into()),
            (
                "data",
                Data::map([(
                    "channels",
                    Data::List(vec![Data::map([
                        ("type", "telegram".into()),
                        ("account_id", account.into()),
                        ("details", "Bot: @verified_bot".into()),
                        ("status", "connected".into()),
                        ("extra", extra),
                    ])]),
                )]),
            ),
        ]),
    );
}

#[test]
fn telegram_start_receipt_matches_the_clicked_account_and_server()
-> Result<(), Box<dyn std::error::Error>> {
    let mut workspace = desktop_workspace()?;
    let parameter = "moltis_0123456789abcdef0123456789abcdef";
    let next = "moltis_11111111111111111111111111111111";
    let pending = Data::map([("start_parameter", parameter.into())]);
    let received = Data::map([
        ("start_parameter", next.into()),
        ("received_start", parameter.into()),
    ]);
    let refresh = |workspace: &mut Workspace| {
        workspace.send("channels", "channels", "load".into());
        status_request(workspace)
    };
    let receipt = |workspace: &Workspace| -> Result<Option<String>, Box<dyn std::error::Error>> {
        let tree = workspace.view_tree("channels", &|_| true, &|_, _| None)?;
        Ok(tree
            .nodes
            .iter()
            .find(|node| node.name.starts_with("Start received on "))
            .map(|node| node.name.clone()))
    };
    connect(&mut workspace, "Laptop", "http://localhost:13131", 4);
    let local = status_request(&mut workspace)?;
    telegram_status(&mut workspace, local, "shared", pending.clone());
    let Acting::Send { owner, action } = channel_action(&workspace, "Message @verified_bot")?
    else {
        return Err("missing start action".into());
    };
    let stale = refresh(&mut workspace)?;
    connect(&mut workspace, "Remote", "https://remote.test", 5);
    let remote = status_request(&mut workspace)?;
    telegram_status(&mut workspace, remote, "shared", pending);
    telegram_status(&mut workspace, stale, "shared", received.clone());
    workspace.dispatch(&owner, &action);
    assert!(
        !workspace
            .take_requests()
            .iter()
            .any(|(_, r)| matches!(r, Request::Open(_)))
    );
    click(&mut workspace, "Message @verified_bot")?;
    let expected = format!("https://t.me/verified_bot?start={parameter}");
    assert!(
        workspace
            .take_requests()
            .iter()
            .any(|(_, r)| matches!(r, Request::Open(url) if url == &expected))
    );
    assert!(receipt(&workspace)?.is_none());
    let request = refresh(&mut workspace)?;
    telegram_status(&mut workspace, request, "other", received.clone());
    assert!(receipt(&workspace)?.is_none());
    let request = refresh(&mut workspace)?;
    telegram_status(&mut workspace, request, "shared", received);
    assert!(receipt(&workspace)?.is_some_and(|text| text.starts_with("Start received on Remote.")));
    assert!(workspace.take_outbox().is_empty());
    Ok(())
}

#[test]
fn channel_setup_uses_the_selected_server() -> Result<(), Box<dyn std::error::Error>> {
    let mut workspace = desktop_workspace()?;
    connect(&mut workspace, "Laptop", "http://localhost:13131", 4);
    let status = status_request(&mut workspace)?;
    click(&mut workspace, "Add to Laptop")?;
    click(&mut workspace, "Open BotFather")?;
    assert!(
        workspace
            .take_requests()
            .iter()
            .any(|(_, r)| matches!(r, Request::Open(url) if url == "https://t.me/BotFather"))
    );
    click(&mut workspace, "Use my manager bot")?;
    for (manager, disabled) in [("other.test/path", true), ("@my_manager_bot", false)] {
        workspace.send(
            "channels",
            "channels",
            Data::map([
                ("msg", "manager-username".into()),
                ("value", manager.into()),
            ]),
        );
        assert_eq!(
            workspace
                .view_tree("channels", &|_| true, &|_, _| None)?
                .nodes
                .iter()
                .find(|node| node.name == "Create managed bot in Telegram")
                .ok_or("missing managed bot action")?
                .disabled,
            disabled
        );
    }
    click(&mut workspace, "Create managed bot in Telegram")?;
    assert!(workspace.take_requests().iter().any(
        |(_, r)| matches!(r, Request::Open(url) if url == "https://t.me/newbot/my_manager_bot")
    ));
    workspace.send(
        "channels",
        "channels",
        Data::map([
            ("msg", Data::map([("field", "token".into())])),
            ("value", "fixture-only".into()),
        ]),
    );
    workspace.send(
        "channels",
        "channels",
        Data::map([("msg", "account-id".into()), ("value", "my-bot".into())]),
    );
    click(&mut workspace, "Save Channel")?;
    let outbox = workspace.take_outbox();
    let add = outbox
        .iter()
        .map(|(_, _, req)| req)
        .find(|req| req.get("rpc").and_then(Data::as_str) == Some("channels.add"))
        .ok_or("missing channels.add")?;
    assert_eq!(add.get("expected_generation"), Some(&Data::Integer(4)));
    assert_eq!(
        add.get("params")
            .and_then(|p| p.get("config"))
            .and_then(|c| c.get("token"))
            .and_then(Data::as_str),
        Some("fixture-only")
    );

    telegram_status(&mut workspace, status, "my-bot", Data::Nil);
    click(&mut workspace, "Message @verified_bot")?;
    assert!(
        workspace
            .take_requests()
            .iter()
            .any(|(_, r)| matches!(r, Request::Open(url) if url == "https://t.me/verified_bot"))
    );
    click(&mut workspace, "Senders & OTP")?;
    let outbox = workspace.take_outbox();
    assert!(
        outbox
            .iter()
            .any(|(_, _, req)| req.get("rpc").and_then(Data::as_str)
                == Some("channels.senders.list")
                && req.get("expected_generation") == Some(&Data::Integer(4)))
    );

    connect(&mut workspace, "Remote", "https://remote.test", 5);
    let state = workspace
        .slot("channels")
        .and_then(|slot| slot.state())
        .ok_or("missing channels")??;
    assert!(
        state
            .get("form_fields")
            .and_then(|fields| fields.get("token"))
            .is_none()
    );
    click(&mut workspace, "Add to Remote")?;
    workspace.send(
        "channels",
        "channels",
        Data::map([("msg", "account-id".into()), ("value", "remote-bot".into())]),
    );
    workspace.send(
        "channels",
        "channels",
        Data::map([
            ("action", "save-channel".into()),
            ("generation", Data::Integer(4)),
        ]),
    );
    assert!(
        !workspace
            .take_outbox()
            .iter()
            .any(|(_, _, req)| req.get("rpc").and_then(Data::as_str) == Some("channels.add"))
    );
    for (kind, id) in [
        ("Discord", "discord"),
        ("Slack", "slack"),
        ("MS Teams", "msteams"),
        ("Signal", "signal"),
        ("Nostr", "nostr"),
        ("Matrix", "matrix"),
        ("WhatsApp", "whatsapp"),
    ] {
        click(&mut workspace, kind)?;
        click(&mut workspace, &format!("Open {kind} wizard on Remote"))?;
        let expected = format!("https://remote.test/settings/channels?connect={id}");
        assert!(
            workspace
                .take_requests()
                .iter()
                .any(|(_, r)| matches!(r, Request::Open(url) if url == &expected))
        );
    }
    assert!(
        !workspace
            .view_tree("channels", &|_| true, &|_, _| None)?
            .nodes
            .iter()
            .any(|node| node.name == "Save Channel")
    );
    Ok(())
}
