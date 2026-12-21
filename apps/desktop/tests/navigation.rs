use {
    moonframe::moonframe_core::{
        Acting, Action, AppLayer, Command, Data, Input, Platform, Request, Roots, StatusEntry,
        StatusItem, ViewAct, WindowRequest, WindowState, Workspace,
    },
    std::{path::Path, process::Command as Process},
};

#[path = "../src/knowledge.rs"]
mod knowledge;
#[path = "support/knowledge.rs"]
mod knowledge_flow;

fn desktop() -> Result<Workspace, Box<dyn std::error::Error>> {
    desktop_with_entries(None)
}

fn desktop_with_entries(
    entries: Option<&moonframe::Entries>,
) -> Result<Workspace, Box<dyn std::error::Error>> {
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
    let roots = if let Some(entries) = entries {
        entries.apply(roots)
    } else {
        roots
    };
    let mut workspace = Workspace::open_with_capabilities(
        roots,
        false,
        None,
        [("messaging".to_owned(), true)].into(),
    );
    workspace.take_requests();

    Ok(workspace)
}

fn click(workspace: &Workspace, label: &str) -> Result<(String, Data), String> {
    let tree = workspace.view_tree("chat", &|_| true, &|_, _| None)?;
    let button = tree
        .nodes
        .iter()
        .find(|node| node.name == label && !node.disabled)
        .ok_or_else(|| format!("missing {label} in {}", tree.lines()))?;
    match workspace.view_act("chat", &|_| true, &button.reference, &ViewAct::Click)? {
        Acting::Send {
            action: Action::Send { to: Some(to), msg },
            ..
        } => Ok((to, msg)),
        other => Err(format!("unexpected action for {label}: {other:?}")),
    }
}

#[test]
fn local_setup_recovers_and_links_to_model_settings() -> Result<(), Box<dyn std::error::Error>> {
    let mut workspace = desktop()?;
    let view = |ws: &Workspace| ws.view_tree("chat", &|_| true, &|_, _| None);
    let local = |starting: bool, error: Data| {
        Data::map([
            ("allows_local", true.into()),
            ("generation", Data::Integer(3)),
            (
                "active_server",
                Data::map([("id", "local".into()), ("is_local", true.into())]),
            ),
            (
                "phase",
                Data::map([
                    ("kind", "local_not_running".into()),
                    ("can_install", true.into()),
                    ("starting", starting.into()),
                    ("error", error),
                ]),
            ),
        ])
    };
    workspace.set_window(WindowState {
        platform: Platform::Macos,
        ..WindowState::default()
    });
    workspace.set_host("moltis", local(false, Data::Nil));
    assert_eq!(
        click(&workspace, "Use this Mac")?,
        (
            "provider:moltis".into(),
            Data::map([
                ("start_local_daemon", true.into()),
                ("generation", Data::Integer(3)),
                ("server_id", "local".into())
            ])
        )
    );
    assert_eq!(
        click(&workspace, "Connect to Remote Server")?,
        ("shell".into(), Data::map([("page", "servers".into())]))
    );
    workspace.set_host("moltis", local(true, Data::Nil));
    let starting = view(&workspace)?;
    assert!(starting.lines().contains("Starting Moltis"));
    assert!(starting.nodes.iter().all(|n| n.role != "button"));
    workspace.set_host("moltis", local(false, "Startup interrupted".into()));
    assert!(view(&workspace)?.lines().contains("Startup interrupted"));
    assert_eq!(
        click(&workspace, "Retry")?,
        (
            "provider:moltis".into(),
            Data::map([
                ("retry", true.into()),
                ("expected_generation", Data::Integer(3))
            ])
        )
    );
    workspace.set_window(WindowState {
        platform: Platform::Linux,
        ..WindowState::default()
    });
    workspace.set_host("moltis", local(false, Data::Nil));
    assert!(click(&workspace, "Use this computer").is_ok());

    let connected = |is_local: bool, models: Data| {
        Data::map([
            ("generation", Data::Integer(4)),
            ("connected", true.into()),
            ("phase", Data::map([("kind", "connected".into())])),
            ("active_server", Data::map([("is_local", is_local.into())])),
            ("models", models),
            ("chat_instance_id", "setup".into()),
            ("selected_session", "main".into()),
        ])
    };
    workspace.set_host("moltis", connected(true, Data::Nil));
    assert!(!view(&workspace)?.lines().contains("Set up a model"));
    workspace.set_host("moltis", connected(true, Data::List(vec![])));
    let (target, msg) = click(&workspace, "Remote access")?;
    assert_eq!(target, "shell");
    workspace.send("chat", &target, msg);
    let remote = workspace
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(
        remote.contains("Sheprd Relay") && remote.contains("Tailscale"),
        "{remote}"
    );
    let (target, msg) = click(&workspace, "Set up a model")?;
    assert_eq!(target, "shell");
    assert_eq!(msg, Data::map([("page", "providers".into())]));
    workspace.send("chat", &target, msg);
    assert!(
        workspace
            .view_tree("settings-window", &|_| true, &|_, _| None)?
            .owners
            .contains("providers")
    );
    workspace.set_host(
        "moltis",
        connected(
            true,
            Data::List(vec![Data::map([("id", "configured".into())])]),
        ),
    );
    assert!(!view(&workspace)?.lines().contains("Set up a model"));
    workspace.set_host("moltis", connected(false, Data::List(vec![])));
    assert!(!view(&workspace)?.lines().contains("Set up a model"));
    workspace.set_host(
        "moltis",
        Data::map([
            ("allows_local", false.into()),
            ("phase", Data::map([("kind", "onboarding".into())])),
        ]),
    );
    assert!(click(&workspace, "Add Remote Server").is_ok());
    assert!(!view(&workspace)?.lines().contains("Use this"));
    Ok(())
}

#[test]
fn relay_conflict_refreshes_once_and_request_errors_remain_distinct()
-> Result<(), Box<dyn std::error::Error>> {
    let mut workspace = desktop()?;
    workspace.set_host(
        "moltis",
        Data::map([("generation", Data::Integer(1)), ("connected", true.into())]),
    );
    workspace.send(
        "settings",
        "settings",
        Data::map([("section", "remote".into())]),
    );
    let request = |workspace: &mut Workspace, method: &str| -> Result<Data, &'static str> {
        let msg = workspace
            .take_outbox()
            .into_iter()
            .map(|(_, _, msg)| msg)
            .find(|msg| {
                msg.get("id")
                    .and_then(Data::as_str)
                    .is_some_and(|id| id.starts_with("st-relay-"))
            })
            .ok_or("missing relay request")?;
        let http = msg.get("http").ok_or("missing HTTP request")?;
        assert_eq!(http.get("method").and_then(Data::as_str), Some(method));
        msg.get("id").cloned().ok_or("missing request id")
    };
    let id = request(&mut workspace, "GET")?;
    workspace.send(
        "settings",
        "settings",
        Data::map([
            ("reply", id),
            ("ok", true.into()),
            (
                "data",
                Data::map([("phase", "starting".into()), ("id", "invitation".into())]),
            ),
        ]),
    );
    let stale = request(&mut workspace, "GET")?;
    workspace.send(
        "settings",
        "settings",
        Data::map([("relay_action", "cancel".into())]),
    );
    let post = request(&mut workspace, "POST")?;
    let failure = |reply, status| {
        Data::map([
            ("reply", reply),
            ("ok", false.into()),
            ("status", Data::Integer(status)),
        ])
    };
    workspace.send("settings", "settings", failure(post, 409));
    let refresh = request(&mut workspace, "GET")?;
    workspace.send("settings", "settings", failure(stale, 403));
    workspace.send("settings", "settings", failure(refresh, 409));
    assert!(workspace.take_outbox().is_empty());
    let phase = |workspace: &Workspace| -> Result<String, Box<dyn std::error::Error>> {
        let state = workspace
            .slot("settings")
            .and_then(|slot| slot.state())
            .ok_or("missing settings state")??;
        Ok(state
            .get("relay")
            .and_then(|r| r.get("phase"))
            .and_then(Data::as_str)
            .ok_or("missing relay phase")?
            .to_owned())
    };
    assert_eq!(phase(&workspace)?, "request_error");
    for (status, expected) in [(503, "request_error"), (401, "denied"), (403, "denied")] {
        workspace.send(
            "settings",
            "settings",
            Data::map([("relay_action", "refresh".into())]),
        );
        let id = request(&mut workspace, "GET")?;
        workspace.send("settings", "settings", failure(id, status));
        assert_eq!(phase(&workspace)?, expected);
    }
    Ok(())
}

#[test]
fn management_pages_share_a_window_while_chat_stays_mounted()
-> Result<(), Box<dyn std::error::Error>> {
    let mut workspace = desktop()?;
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

#[test]
fn login_never_publishes_password_or_key_in_the_view() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    let login = |generation, id: &str| {
        Data::map([
            ("generation", Data::Integer(generation)),
            ("active_server", Data::map([("id", id.into())])),
            ("phase", Data::map([("kind", "needs_login".into())])),
        ])
    };
    ws.set_host("moltis", login(1, "first"));
    for (tab, field, action, key) in [
        ("password", "password", "submit-password", "login_password"),
        ("key", "api-key", "submit-api-key", "login_api_key"),
    ] {
        ws.send("chat", "chat", Data::map([("auth_tab", tab.into())]));
        let edit = Data::map([
            ("msg", field.into()),
            ("value", "dummy-editor-value".into()),
        ]);
        ws.send("chat", "chat", edit.clone());
        let tree = ws.view_tree("chat", &|_| true, &|_, _| Some("dummy-live-value".into()))?;
        assert!(tree.nodes.iter().any(|n| n.role == "textbox"));
        assert!(!format!("{tree:?}").contains("dummy-"));
        ws.take_outbox();
        ws.send("chat", "chat", action.into());
        assert!(
            ws.take_outbox()
                .iter()
                .any(|(_, _, msg)| msg.get(key).and_then(Data::as_str)
                    == Some("dummy-editor-value")
                    && msg.get("server_id").and_then(Data::as_str) == Some("first")
                    && msg.get("generation") == Some(&Data::Integer(1)))
        );
        ws.send("chat", "chat", action.into());
        assert!(ws.take_outbox().is_empty());
        ws.send("chat", "chat", edit.clone());
        let (to, msg) = click(&ws, "Switch Server")?;
        assert_eq!(to, "chat");
        ws.send("chat", &to, msg);
        ws.take_outbox();
        ws.send("chat", "chat", action.into());
        assert!(ws.take_outbox().is_empty());
        ws.send("chat", "chat", edit.clone());
        ws.set_host("moltis", login(1, "second"));
        ws.take_outbox();
        ws.send("chat", "chat", action.into());
        assert!(ws.take_outbox().is_empty());
        ws.set_host("moltis", login(1, "first"));
        ws.send("chat", "chat", edit);
        ws.send("chat", "chat", Data::map([("auth_tab", "password".into())]));
        ws.send("chat", "chat", action.into());
        assert!(ws.take_outbox().is_empty());
    }
    ws.send(
        "chat",
        "chat",
        Data::map([
            ("msg", "password".into()),
            ("value", "dummy-interrupted".into()),
        ]),
    );
    ws.set_host("moltis", login(2, "first"));
    ws.take_outbox();
    ws.send("chat", "chat", "submit-password".into());
    assert!(ws.take_outbox().is_empty());
    Ok(())
}

#[test]
fn watch_controls_send_only_bound_commands_and_keep_setup_local()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    let key = guest_binding();
    let show =
        |ws: &mut Workspace, open: bool, local: bool, human: bool, media: bool, private: bool| {
            ws.set_host(
                "moltis",
                Data::map([
                    ("generation", Data::Integer(2)),
                    ("connected", true.into()),
                    ("selected_session", "alpha".into()),
                    ("chat_instance_id", "qa".into()),
                    (
                        "guest",
                        Data::map([
                            ("binding", key.clone()),
                            ("revision", Data::Integer(7)),
                            ("control", (!private).into()),
                            ("open", open.into()),
                            ("local_setup", local.into()),
                            ("frame", "/unused.png".into()),
                            (
                                "status",
                                Data::map([
                                    ("phase", "running".into()),
                                    ("bootID", "boot".into()),
                                    (
                                        "owner",
                                        if human {
                                            "human".into()
                                        } else {
                                            "agent".into()
                                        },
                                    ),
                                    ("generation", "lease-generation".into()),
                                    ("installerAttached", media.into()),
                                    ("privateConsole", true.into()),
                                    ("setupOpen", private.into()),
                                ]),
                            ),
                        ]),
                    ),
                ]),
            );
        };
    let command = |ws: &Workspace, label: &str, action: &str| -> Result<(), String> {
        let (to, msg) = click(ws, label)?;
        assert_eq!(to, "provider:moltis");
        assert_eq!(
            msg,
            Data::map([(
                "guest",
                Data::map([
                    ("binding", key.clone()),
                    ("revision", Data::Integer(7)),
                    ("action", action.into()),
                    ("generation", "lease-generation".into())
                ])
            )])
        );
        Ok(())
    };
    show(&mut ws, false, true, false, true, false);
    command(&ws, "Watch", "watch")?;
    show(&mut ws, true, true, false, true, false);
    command(&ws, "Take control", "take")?;
    assert!(click(&ws, "Open setup console").is_err());
    for (local, media) in [(false, true), (true, false), (true, true)] {
        show(&mut ws, true, local, true, media, false);
        command(&ws, "Return control", "return")?;
        if local && !media {
            command(&ws, "Open private console", "console")?;
        } else {
            assert!(click(&ws, "Open private console").is_err());
        }
        if local && media {
            command(&ws, "Open setup console", "setup")?;
        } else {
            assert!(click(&ws, "Open setup console").is_err());
        }
    }
    show(&mut ws, true, true, true, true, true);
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    assert!(tree.lines().contains("The console is private"));
    assert!(!tree.nodes.iter().any(|node| node.role == "image"));
    assert!(click(&ws, "Return control").is_err());
    assert!(click(&ws, "Open setup console").is_err());
    command(&ws, "Close Watch", "close")?;
    ws.set_host(
        "moltis",
        Data::map([
            ("connected", true.into()),
            ("selected_session", "beta".into()),
            ("chat_instance_id", "qb".into()),
        ]),
    );
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    assert!(!tree.lines().contains("Watch"));
    Ok(())
}

#[test]
fn tray_and_chat_bind_local_actions_to_the_displayed_server()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    let mut queued = None;
    for (generation, local, demo, allowed) in [
        (1, true, false, true),
        (2, true, false, true),
        (3, false, false, true),
        (4, true, true, true),
        (5, true, false, false),
    ] {
        ws.set_host(
            "moltis",
            Data::map([
                (
                    "active_server",
                    Data::map([
                        (
                            "id",
                            if local {
                                "local".into()
                            } else {
                                "ssh".into()
                            },
                        ),
                        ("is_local", local.into()),
                        ("name", "Test".into()),
                    ]),
                ),
                ("connected", true.into()),
                ("chat_instance_id", "tray".into()),
                ("selected_session", "main".into()),
                ("phase", Data::map([("kind", "connected".into())])),
                ("generation", Data::Integer(generation)),
                ("demo", demo.into()),
                ("allows_local", allowed.into()),
                ("reinstall", true.into()),
            ]),
        );
        let tray = ws
            .take_requests()
            .into_iter()
            .find_map(|(_, request)| match request {
                Request::StatusItem(StatusItem::Show(look)) => Some(look.items),
                _ => None,
            })
            .ok_or_else(|| format!("missing tray update for {generation}: {:?}", ws.problems()))?;
        let restart = tray.into_iter().find_map(|item| match item {
            StatusEntry::Item {
                label,
                to,
                msg,
                enabled: true,
                ..
            } if label == "Restart Background Daemon" => Some((to, msg)),
            _ => None,
        });
        if generation == 3 {
            let original: Data = queued.take().ok_or("missing queued click")?;
            ws.take_outbox();
            ws.send("tray", "tray", original.clone());
            assert!(
                ws.take_outbox()
                    .iter()
                    .any(|(target, from, msg)| target == "moltis"
                        && from == "tray"
                        && msg == &original)
            );
        }
        if local && allowed && !demo {
            queued = restart.as_ref().and_then(|(_, msg)| msg.clone());
            assert_eq!(
                restart,
                Some((
                    Some("tray".into()),
                    Some(Data::map([
                        ("restart_local_daemon", true.into()),
                        ("generation", Data::Integer(generation)),
                        ("server_id", "local".into())
                    ]))
                ))
            );
            assert_eq!(
                click(&ws, "Reinstall Service")?,
                (
                    "provider:moltis".into(),
                    Data::map([
                        ("install_local_daemon", true.into()),
                        ("generation", Data::Integer(generation)),
                        ("server_id", "local".into())
                    ])
                )
            );
        } else {
            assert!(restart.is_none());
            assert!(click(&ws, "Reinstall Service").is_err());
        }
    }
    Ok(())
}

fn guest_binding() -> Data {
    Data::map([
        ("session", "alpha".into()),
        ("connection", "socket-1".into()),
        ("profile", "first".into()),
        ("selection", Data::Integer(4)),
        ("epoch", Data::Integer(1)),
        ("server", Data::Integer(2)),
    ])
}

#[test]
fn guest_lifecycle_keeps_chat_open_and_emits_only_displayed_actions()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    let show = |ws: &mut Workspace, phase: &str, action: Data, hint: Data, cancelling: bool| {
        let active = matches!(phase, "installing" | "running" | "starting" | "stopping");
        let installed = action.as_str() == Some("start")
            || matches!(
                phase,
                "running" | "starting" | "stopping" | "waitingForMacSlot"
            );
        ws.set_host(
            "moltis",
            Data::map([
                ("generation", Data::Integer(2)),
                ("connected", true.into()),
                ("selected_session", "alpha".into()),
                ("chat_instance_id", "qa".into()),
                (
                    "guest",
                    Data::map([
                        ("binding", guest_binding()),
                        ("revision", Data::Integer(8)),
                        ("open", true.into()),
                        ("cancelling", cancelling.into()),
                        ("control", (phase == "running").into()),
                        ("lifecycle", Data::map([("action", action), ("hint", hint)])),
                        (
                            "status",
                            Data::map([
                                ("phase", phase.into()),
                                ("installed", installed.into()),
                                (
                                    "generation",
                                    if active {
                                        "g".into()
                                    } else {
                                        Data::Nil
                                    },
                                ),
                                (
                                    "owner",
                                    if active {
                                        "agent".into()
                                    } else {
                                        Data::Nil
                                    },
                                ),
                                (
                                    "bootID",
                                    if phase == "running" {
                                        "boot".into()
                                    } else {
                                        Data::Nil
                                    },
                                ),
                                (
                                    "installationProgress",
                                    if phase == "installing" {
                                        Data::Number(0.375)
                                    } else {
                                        Data::Nil
                                    },
                                ),
                            ]),
                        ),
                    ]),
                ),
            ]),
        );
    };
    let tree = |ws: &Workspace| ws.view_tree("chat", &|_| true, &|_, _| None);
    for hint in [
        "A compatible macOS restore image is required.",
        "Free disk space on the guest host, then refresh.",
    ] {
        show(&mut ws, "stopped", Data::Nil, hint.into(), false);
        let view = tree(&ws)?;
        assert!(view.lines().contains(hint));
        assert!(
            view.nodes
                .iter()
                .any(|n| n.role == "textbox" && !n.disabled),
            "{}",
            view.lines()
        );
        assert!(click(&ws, "Install").is_err() && click(&ws, "Start").is_err());
        assert!(click(&ws, "Refresh").is_ok());
    }
    for (phase, action, label) in [
        ("failed", "install", "Install"),
        ("stopped", "start", "Start"),
        ("running", "stop", "Stop"),
        ("installing", "cancelInstall", "Cancel installation"),
    ] {
        show(&mut ws, phase, action.into(), Data::Nil, false);
        let (to, msg) = click(&ws, label)?;
        assert_eq!(to, "provider:moltis");
        let cmd = msg.get("guest").ok_or("missing bound guest command")?;
        assert_eq!(cmd.get("binding"), Some(&guest_binding()));
        assert_eq!(cmd.get("revision"), Some(&Data::Integer(8)));
        assert_eq!(cmd.get("action").and_then(Data::as_str), Some(action));
        let generation = matches!(phase, "running" | "installing").then_some("g");
        assert_eq!(cmd.get("generation").and_then(Data::as_str), generation);
    }
    assert!(tree(&ws)?.lines().contains("37%"));
    show(
        &mut ws,
        "installing",
        "cancelInstall".into(),
        Data::Nil,
        true,
    );
    assert!(tree(&ws)?.lines().contains("Cancelling installation"));
    assert!(click(&ws, "Cancel installation").is_err());
    for (phase, label) in [
        ("starting", "Starting virtual Mac"),
        ("stopping", "Stopping virtual Mac"),
        ("waitingForMacSlot", "Waiting for a virtual Mac slot"),
    ] {
        show(&mut ws, phase, Data::Nil, Data::Nil, false);
        assert!(tree(&ws)?.lines().contains(label));
        assert!(click(&ws, "Close Watch").is_ok());
        assert!(click(&ws, "Stop").is_err());
    }
    Ok(())
}

fn watch_target() -> Data {
    Data::map([
        ("connected", true.into()),
        ("generation", Data::Integer(2)),
        ("active_server", Data::map([("id", "first".into())])),
        ("selected_session", "alpha".into()),
        ("chat_instance_id", "qa".into()),
        (
            "guest",
            Data::map([
                ("open", true.into()),
                ("control", true.into()),
                ("turn_token", "watch-once".into()),
                ("revision", Data::Integer(9)),
                ("binding", guest_binding()),
                (
                    "status",
                    Data::map([
                        ("setupOpen", false.into()),
                        ("owner", "agent".into()),
                        ("phase", "running".into()),
                        ("generation", "lease".into()),
                        ("bootID", "boot".into()),
                    ]),
                ),
            ]),
        ),
    ])
}

#[test]
fn watch_video_replaces_the_still_and_disappears_during_private_control()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    for private in [false, true] {
        let mut model = watch_target();
        let Data::Map(root) = &mut model else {
            return Err("missing model".into());
        };
        let Some(Data::Map(guest)) = root.get_mut("guest") else {
            return Err("missing guest".into());
        };
        guest.insert("video".into(), "vm-synthetic".into());
        guest.insert("frame".into(), "/unused.png".into());
        let Some(Data::Map(status)) = guest.get_mut("status") else {
            return Err("missing status".into());
        };
        status.insert("setupOpen".into(), private.into());
        ws.set_host("moltis", model);
        let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
        assert_eq!(tree.nodes.iter().any(|node| node.role == "video"), !private);
        assert!(!tree.nodes.iter().any(|node| node.role == "image"));
    }
    Ok(())
}

fn guest_edit(ws: &Workspace, text: &str) -> Result<Data, String> {
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    for field in tree.nodes.iter().filter(|field| field.role == "textbox") {
        if let Acting::Fill {
            change: Some(change),
            text,
            ..
        } = ws.view_act(
            "chat",
            &|_| true,
            &field.reference,
            &ViewAct::Fill(text.into()),
        )? && change.get("edit_guest_turn").is_some()
        {
            return Ok(Input::message_at(&change, &text, text.len()));
        }
    }
    Err(format!("missing guest turn editor in {}", tree.lines()))
}

fn open_guest_turn(ws: &mut Workspace) -> Result<(), String> {
    let (to, open) = click(ws, "Use guest for this turn")?;
    assert_eq!(to, "chat");
    ws.send("chat", &to, open);
    let tree = ws.view_tree("chat", &|_| true, &|_, _| None)?;
    assert!(tree.lines().contains("screenshots of the virtual Mac"));
    assert!(
        tree.nodes
            .iter()
            .filter(|n| n.role == "textbox" && !n.disabled)
            .count()
            >= 2
    );
    assert!(click(ws, "Send guest turn").is_err());
    Ok(())
}

#[test]
fn guest_turn_is_explicit_one_shot_and_never_routes_to_ordinary_chat()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    ws.set_host("moltis", watch_target());
    ws.take_outbox();
    open_guest_turn(&mut ws)?;
    let blank = guest_edit(&ws, "  ")?;
    ws.send("chat", "chat", blank);
    assert!(click(&ws, "Send guest turn").is_err());
    let edit = guest_edit(&ws, "dummy task")?;
    ws.send("chat", "chat", edit.clone());
    let (to, send) = click(&ws, "Send guest turn")?;
    assert_eq!(to, "chat");
    let (_, cancel) = click(&ws, "Cancel")?;
    ws.send("chat", "chat", cancel);
    open_guest_turn(&mut ws)?;
    ws.send("chat", "chat", edit);
    ws.send("chat", &to, send);
    assert!(click(&ws, "Send guest turn").is_err());
    let edit = guest_edit(&ws, "new dummy task")?;
    ws.send("chat", "chat", edit.clone());
    ws.set_host("moltis", watch_target());
    let (_, send) = click(&ws, "Send guest turn")?;
    assert!(!format!("{send:?}").contains("dummy"));
    assert!(ws.take_outbox().is_empty());
    ws.send("chat", "chat", send.clone());
    ws.set_host("moltis", watch_target());
    ws.send("chat", "chat", edit);
    ws.send("chat", "chat", send);
    assert_eq!(ws.take_outbox(), vec![(
        "moltis".into(),
        "chat".into(),
        Data::map([(
            "guest",
            Data::map([
                ("action", "send".into()),
                ("binding", guest_binding()),
                ("generation", "lease".into()),
                ("revision", Data::Integer(9)),
                (
                    "turn",
                    Data::map([
                        ("token", "watch-once".into()),
                        ("message", "new dummy task".into())
                    ])
                ),
            ])
        )])
    )]);
    assert!(click(&ws, "Use guest for this turn").is_err());
    Ok(())
}

#[test]
fn guest_turn_drops_delayed_edit_and_submit_on_each_target_change()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    ws.set_host("moltis", watch_target());
    for (path, value) in [
        ("active_server.id", "remote".into()),
        ("generation", Data::Integer(3)),
        ("selected_session", "beta".into()),
        ("connected", false.into()),
        ("guest.binding.connection", "reconnect".into()),
        ("guest.binding.epoch", Data::Integer(5)),
        ("guest.binding.selection", Data::Integer(5)),
        ("guest.revision", Data::Integer(10)),
        ("guest.turn_token", Data::Nil),
        ("guest.open", false.into()),
        ("guest.pending", true.into()),
        ("guest.status.generation", "new".into()),
        ("guest.status.bootID", "replacement".into()),
        ("guest.status.owner", "human".into()),
        ("guest.status.setupOpen", true.into()),
        ("guest.status.setupOpen", Data::Nil),
    ] {
        open_guest_turn(&mut ws)?;
        let edit = guest_edit(&ws, "discard-me")?;
        ws.send("chat", "chat", edit.clone());
        let (_, send) = click(&ws, "Send guest turn")?;
        let mut changed = watch_target();
        let mut part = &mut changed;
        for key in path.split('.') {
            let Data::Map(map) = part else {
                panic!("expected map: {path}")
            };
            part = map.entry(key.to_owned()).or_default();
        }
        *part = value;
        ws.set_host("moltis", changed);
        assert!(
            guest_edit(&ws, "probe").is_err(),
            "old editor retained for {path}"
        );
        ws.set_host("moltis", watch_target());
        ws.take_outbox();
        open_guest_turn(&mut ws)?;
        ws.send("chat", "chat", edit);
        ws.send("chat", "chat", send);
        assert!(ws.take_outbox().is_empty(), "delayed submission for {path}");
        assert!(
            click(&ws, "Send guest turn").is_err(),
            "old draft for {path}"
        );
        let (_, cancel) = click(&ws, "Cancel")?;
        ws.send("chat", "chat", cancel);
    }
    Ok(())
}

#[test]
fn guest_turn_ack_is_visible_during_and_after_failed_watch_refresh()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    for pending in [true, false] {
        let error = if pending {
            Data::Nil
        } else {
            "Watch refresh failed.".into()
        };
        ws.set_host(
            "moltis",
            Data::map([
                ("connected", true.into()),
                ("generation", Data::Integer(2)),
                ("active_server", Data::map([("id", "first".into())])),
                ("selected_session", "alpha".into()),
                ("chat_instance_id", "qa".into()),
                (
                    "guest",
                    Data::map([
                        ("binding", guest_binding()),
                        ("revision", Data::Integer(10)),
                        ("open", true.into()),
                        ("pending", pending.into()),
                        ("turn_sent", true.into()),
                        ("error", error),
                    ]),
                ),
            ]),
        );
        let lines = ws.view_tree("chat", &|_| true, &|_, _| None)?.lines();
        assert!(lines.contains("Guest turn sent."));
        assert!(!lines.contains("unconfirmed"));
        assert_eq!(lines.contains("Watch refresh failed."), !pending);
        assert!(click(&ws, "Send guest turn").is_err());
        assert!(click(&ws, "Use guest for this turn").is_err());
    }
    Ok(())
}

#[test]
fn guest_turn_permission_refusal_keeps_only_the_bound_draft()
-> Result<(), Box<dyn std::error::Error>> {
    fn show(revision: i64, checking: bool, blocked: bool) -> Data {
        let mut snapshot = watch_target();
        let Data::Map(root) = &mut snapshot else {
            panic!("expected snapshot")
        };
        let Some(Data::Map(guest)) = root.get_mut("guest") else {
            panic!("expected guest")
        };
        guest.insert("revision".into(), Data::Integer(revision));
        guest.insert("pending".into(), checking.into());
        guest.insert("turn_checking".into(), checking.into());
        guest.insert("turn_blocked".into(), blocked.into());
        snapshot
    }
    let mut ws = desktop()?;
    ws.set_host("moltis", watch_target());
    ws.take_outbox();
    open_guest_turn(&mut ws)?;
    ws.send("chat", "chat", guest_edit(&ws, "dummy task")?);
    let (_, send) = click(&ws, "Send guest turn")?;
    ws.send("chat", "chat", send.clone());
    assert_eq!(ws.take_outbox().len(), 1);
    ws.set_host("moltis", show(10, true, false));
    assert!(click(&ws, "Send guest turn").is_err());
    ws.set_host("moltis", show(10, false, true));
    assert!(click(&ws, "Send guest turn").is_err());
    ws.send("chat", "chat", send.clone());
    assert!(ws.take_outbox().is_empty());
    let (to, check) = click(&ws, "Check permissions")?;
    assert_eq!(to, "provider:moltis");
    assert_eq!(
        check,
        Data::map([(
            "guest",
            Data::map([
                ("action", "checkPermissions".into()),
                ("binding", guest_binding()),
                ("revision", Data::Integer(10)),
                ("generation", "lease".into()),
            ])
        )])
    );
    ws.set_host("moltis", show(11, true, false));
    ws.set_host("moltis", show(11, false, false));
    ws.send("chat", "chat", send);
    assert!(ws.take_outbox().is_empty());
    let (_, fresh) = click(&ws, "Send guest turn")?;
    ws.send("chat", "chat", fresh);
    let sent = ws.take_outbox();
    assert_eq!(sent.len(), 1);
    let request = sent[0].2.get("guest").ok_or("missing guest request")?;
    assert_eq!(request.get("revision"), Some(&Data::Integer(11)));
    assert_eq!(
        request
            .get("turn")
            .and_then(|v| v.get("message"))
            .and_then(Data::as_str),
        Some("dummy task")
    );
    ws.set_host("moltis", show(12, false, true));
    ws.set_host("moltis", Data::map([("connected", false.into())]));
    ws.set_host("moltis", show(13, false, false));
    assert!(click(&ws, "Send guest turn").is_err());
    Ok(())
}

#[test]
fn leaving_servers_dismisses_the_review_but_resize_keeps_it()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    let settings = "settings-window";
    let page = |ws: &mut Workspace, name: &str| {
        ws.send("sidebar", "shell", Data::map([("page", name.into())]));
    };
    let busy = |ws: &Workspace| -> Result<bool, Box<dyn std::error::Error>> {
        let view = ws.view_tree("servers", &|_| true, &|_, _| None)?;
        Ok(view.nodes.iter().any(|node| node.name == "Cancel lookup"))
    };
    for target in [
        "close",
        "providers",
        "channels",
        "chat",
        "new-chat",
        "focus-search",
        "terminal",
    ] {
        page(&mut ws, "servers");
        ws.set_mod_window(settings, Some(WindowState::default()));
        let view = ws.view_tree("servers", &|_| true, &|_, _| None)?;
        let button = view
            .nodes
            .iter()
            .find(|node| node.name == "Open saved review")
            .ok_or("missing open button")?;
        let Acting::Send { owner, action } =
            ws.view_act("servers", &|_| true, &button.reference, &ViewAct::Click)?
        else {
            return Err("missing open action".into());
        };
        ws.dispatch(&owner, &action);
        assert!(busy(&ws)?);
        ws.set_mod_window(
            settings,
            Some(WindowState {
                active: false,
                size: Some((900, 700)),
                ..WindowState::default()
            }),
        );
        assert!(busy(&ws)?);
        match target {
            "close" => ws.set_mod_window(settings, None),
            "new-chat" | "focus-search" => ws.send("shell", "shell", target.into()),
            _ => page(&mut ws, target),
        }
        assert!(!busy(&ws)?, "still open after {target}");
        ws.dispatch(&owner, &action);
        assert!(!busy(&ws)?, "stale button reopened review after {target}");
    }
    Ok(())
}

#[path = "support/onboarding.rs"]
mod onboarding;

#[test]
fn native_onboarding_distinguishes_existing_credentials_and_required_setup()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    for complete in [true, false] {
        ws.set_host(
            "moltis",
            Data::map([
                (
                    "active_server",
                    Data::map([("id", "local".into()), ("is_local", true.into())]),
                ),
                (
                    "phase",
                    Data::map([
                        ("kind", "needs_login".into()),
                        ("reason", "401 Unauthorized".into()),
                        (
                            "status",
                            Data::map([
                                ("setup_required", Data::Bool(!complete)),
                                ("setup_complete", complete.into()),
                                ("has_password", complete.into()),
                            ]),
                        ),
                    ]),
                ),
            ]),
        );
        let view = ws.view_tree("shell", &|_| true, &|_, _| None)?;
        assert!(!view.owners.contains("sidebar"));
        assert!(!view.lines().contains("401"));
        assert_eq!(view.lines().contains("Welcome back to Moltis"), complete);
        assert_eq!(view.lines().contains("Finish server setup"), !complete);
        assert_eq!(view.nodes.iter().any(|n| n.role == "textbox"), complete);
    }
    Ok(())
}

#[test]
fn native_onboarding_offers_a_separate_assistant_before_local_sign_in()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    ws.set_host(
        "moltis",
        Data::map([
            ("generation", Data::Integer(12)),
            ("can_start_desktop", true.into()),
            (
                "active_server",
                Data::map([("id", "local".into()), ("is_local", true.into())]),
            ),
            (
                "phase",
                Data::map([
                    ("kind", "needs_login".into()),
                    (
                        "status",
                        Data::map([
                            ("setup_complete", true.into()),
                            ("has_password", true.into()),
                        ]),
                    ),
                ]),
            ),
        ]),
    );
    let view = |ws: &Workspace| ws.view_tree("shell", &|_| true, &|_, _| None);
    let first = view(&ws)?;
    assert!(first.lines().contains("Welcome to Moltis"));
    assert!(!first.nodes.iter().any(|n| n.role == "textbox"));
    assert_eq!(
        click(&ws, "Set up a new assistant")?,
        (
            "provider:moltis".into(),
            Data::map([
                ("select_server", "desktop-local".into()),
                ("server_id", "local".into()),
                ("generation", Data::Integer(12))
            ])
        )
    );
    let (to, msg) = click(&ws, "Use existing Moltis")?;
    ws.send("chat", &to, msg);
    assert!(view(&ws)?.nodes.iter().any(|n| n.role == "textbox"));
    let (to, msg) = click(&ws, "Back")?;
    ws.send("chat", &to, msg);
    assert_eq!(view(&ws)?, first);
    Ok(())
}

#[path = "support/sidebar.rs"]
mod sidebar;

#[path = "support/replies.rs"]
mod replies;
