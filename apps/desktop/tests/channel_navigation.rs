#[path = "support/channel_input.rs"]
mod channel_input;

use {
    channel_input::channel_action,
    moonframe::moonframe_core::{Acting, AppLayer, Data, Request, Roots, WindowState, Workspace},
    std::{path::Path, process::Command},
};

fn channel_workspace() -> Workspace {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
    Workspace::open(Roots::new([app]), false)
}

fn connect(workspace: &mut Workspace, name: &str, url: &str, generation: i64) {
    workspace.set_host(
        "moltis",
        Data::map([
            ("connected", true.into()),
            ("generation", Data::Integer(generation)),
            (
                "active_server",
                Data::map([
                    ("id", name.into()),
                    ("name", name.into()),
                    ("address", url.into()),
                ]),
            ),
            ("web_url", url.into()),
        ]),
    );
}

fn click(workspace: &mut Workspace, label: &str) -> Result<(), Box<dyn std::error::Error>> {
    let Acting::Send { owner, action } = channel_action(workspace, label)? else {
        return Err(format!("button {label} has no action").into());
    };
    workspace.dispatch(&owner, &action);
    Ok(())
}

fn bundled_roots() -> Result<Roots, Box<dyn std::error::Error>> {
    // The server chooser routes through settings-window, which uses the bundled toolbox.
    let check = Command::new(env!("CARGO_BIN_EXE_moltis-desktop"))
        .args(["--no-user", "--check"])
        .output()?;
    assert!(check.status.success());
    let output = String::from_utf8(check.stdout)?;
    let (toolbox, _) = output
        .lines()
        .find_map(|line| line.strip_prefix("ok: "))
        .and_then(|paths| paths.split_once(" + "))
        .ok_or("missing bundled toolbox")?;
    let roots = Roots::bundled(toolbox.into(), vec![], AppLayer {
        path: Path::new(env!("CARGO_MANIFEST_DIR")).join("app"),
        keep: vec![],
    });
    Ok(roots)
}

#[test]
fn leaving_channels_invalidates_the_rendered_save_action() -> Result<(), Box<dyn std::error::Error>>
{
    let roots = bundled_roots()?;
    let refresh = |ws: &mut Workspace| connect(ws, "Laptop", "http://localhost:13131", 4);
    let page = |ws: &mut Workspace, name: &str| {
        ws.send("sidebar", "shell", Data::map([("page", name.into())]));
    };
    let open = |ws: &mut Workspace| -> Result<(), Box<dyn std::error::Error>> {
        page(ws, "channels");
        click(ws, "Add to Laptop")?;
        ws.send(
            "channels",
            "channels",
            Data::map([("msg", "account-id".into()), ("value", "same".into())]),
        );
        Ok(())
    };
    for destination in [
        "providers",
        "servers",
        "chat",
        "terminal",
        "new-chat",
        "focus-search",
    ] {
        let mut workspace = Workspace::open(roots.clone(), false);
        refresh(&mut workspace);
        open(&mut workspace)?;
        let marker = uuid::Uuid::new_v4().to_string();
        let token = channel_input::private_change(&workspace, "token", &marker)?;
        let json = format!(r#"{{"key":"{marker}"}}"#);
        let advanced = channel_input::private_change(&workspace, "advanced-json", &json)?;
        for edit in [&token, &advanced] {
            workspace.send("channels", "channels", edit.clone());
        }
        let Acting::Send { owner, action } = channel_action(&workspace, "Save Channel")? else {
            return Err("missing save action".into());
        };
        workspace.take_outbox();
        match destination {
            "new-chat" | "focus-search" => workspace.send("shell", "shell", destination.into()),
            "servers" => workspace.send(
                "settings-window",
                "settings-window",
                Data::map([("page", destination.into())]),
            ),
            _ => page(&mut workspace, destination),
        }
        if destination == "providers" {
            workspace.send(
                "moltis",
                "providers",
                Data::map([("reply", "pr-saved".into()), ("ok", true.into())]),
            );
            refresh(&mut workspace);
        }
        let state = workspace
            .slot("channels")
            .and_then(|s| s.state())
            .ok_or("missing draft")??;
        assert!(
            state
                .get("form_fields")
                .and_then(|f| f.get("token"))
                .is_none(),
            "retained token on {destination}"
        );
        assert_eq!(
            state.get("advanced_json").and_then(Data::as_str),
            Some(""),
            "{destination}"
        );
        workspace.dispatch(&owner, &action);
        assert!(
            !workspace.take_outbox().iter().any(|(_, _, msg)| {
                msg.get("rpc").and_then(Data::as_str) == Some("channels.add")
            }),
            "stale save on {destination}"
        );

        // The same account on the same gateway must still get a fresh editor.
        open(&mut workspace)?;
        let fresh = uuid::Uuid::new_v4().to_string();
        let current = channel_input::private_change(&workspace, "token", &fresh)?;
        workspace.send("channels", "channels", current);
        workspace.send("channels", "channels", token);
        workspace.send("channels", "channels", advanced);
        workspace.take_outbox();
        workspace.dispatch(&owner, &action);
        assert!(workspace.take_outbox().is_empty());
        refresh(&mut workspace);
        click(&mut workspace, "Save Channel")?;
        let outbox = workspace.take_outbox();
        let [(_, _, save)] = outbox.as_slice() else {
            return Err("expected one current save".into());
        };
        assert_eq!(save.get("rpc").and_then(Data::as_str), Some("channels.add"));
        assert_eq!(save.get("expected_generation"), Some(&Data::Integer(4)));
        assert!(
            save.get("params")
                .and_then(|p| p.get("config"))
                .and_then(|c| c.get("token"))
                .and_then(Data::as_str)
                == Some(fresh.as_str())
        );
        assert!(
            save.get("json_field")
                .and_then(|f| f.get("text"))
                .and_then(Data::as_str)
                == Some("")
        );
    }
    Ok(())
}

#[test]
fn changing_destination_clears_private_drafts_and_rejects_delayed_edits()
-> Result<(), Box<dyn std::error::Error>> {
    let roots = bundled_roots()?;
    let local = "http://localhost:13131";
    for transition in [
        "account",
        "Choose server",
        "Cancel",
        "Discord",
        "edit",
        "generation",
        "identity",
        "address",
        "reconnect",
        "invalid account",
    ] {
        let mut workspace = Workspace::open(roots.clone(), false);
        connect(&mut workspace, "Laptop", local, 4);
        click(&mut workspace, "Add to Laptop")?;
        let account =
            |name: &str| Data::map([("msg", "account-id".into()), ("value", name.into())]);
        if transition != "invalid account" {
            workspace.send("channels", "channels", account("first"));
        }
        let marker = uuid::Uuid::new_v4().to_string();
        let json = format!(r#"{{"token":"{marker}"}}"#);
        let edits = [
            channel_input::private_change(&workspace, "token", &marker)?,
            channel_input::private_change(&workspace, "advanced-json", &json)?,
        ];
        for edit in &edits {
            workspace.send("channels", "channels", edit.clone());
        }
        let draft = |ws: &Workspace| -> Result<Data, Box<dyn std::error::Error>> {
            Ok(ws
                .slot("channels")
                .and_then(|slot| slot.state())
                .ok_or("missing draft")??)
        };
        // A routine host update must leave the current form alone.
        connect(&mut workspace, "Laptop", local, 4);
        let state = draft(&workspace)?;
        assert!(
            state
                .get("form_fields")
                .and_then(|fields| fields.get("token"))
                .and_then(Data::as_str)
                == Some(marker.as_str())
        );
        assert!(state.get("advanced_json").and_then(Data::as_str) == Some(json.as_str()));
        match transition {
            "account" => workspace.send("channels", "channels", account("second")),
            "invalid account" => click(&mut workspace, "Save Channel")?,
            "edit" => workspace.send(
                "channels",
                "channels",
                Data::map([(
                    "edit_channel",
                    Data::map([("account_id", "other".into()), ("type", "telegram".into())]),
                )]),
            ),
            "generation" => connect(&mut workspace, "Laptop", local, 5),
            "identity" => connect(&mut workspace, "Remote", local, 4),
            "address" => connect(&mut workspace, "Laptop", "https://remote.test", 4),
            "reconnect" => {
                workspace.set_host(
                    "moltis",
                    Data::map([("connected", false.into()), ("generation", 4_i64.into())]),
                );
                connect(&mut workspace, "Laptop", local, 4);
            },
            label => click(&mut workspace, label)?,
        }
        let cleared = |state: &Data| {
            assert!(
                state
                    .get("form_fields")
                    .and_then(|fields| fields.get("token"))
                    .is_none(),
                "{transition}"
            );
            assert!(
                state.get("advanced_json").and_then(Data::as_str) == Some(""),
                "{transition}"
            );
        };
        cleared(&draft(&workspace)?);
        if transition == "Choose server" {
            let settings = workspace
                .slot("settings-window")
                .and_then(|slot| slot.state())
                .ok_or("missing settings")??;
            assert_eq!(settings.get("page").and_then(Data::as_str), Some("servers"));
        }
        if matches!(transition, "account" | "invalid account") {
            assert!(
                workspace
                    .view_tree("channels", &|_| true, &|_, _| None)?
                    .nodes
                    .iter()
                    .any(|node| node.name == "Save Channel" && node.disabled)
            );
        }
        if matches!(
            transition,
            "generation" | "identity" | "address" | "reconnect" | "Cancel" | "Choose server"
        ) {
            click(
                &mut workspace,
                if transition == "identity" {
                    "Add to Remote"
                } else {
                    "Add to Laptop"
                },
            )?;
            workspace.send("channels", "channels", account("first"));
        }
        for edit in edits {
            workspace.send("channels", "channels", edit);
        }
        cleared(&draft(&workspace)?);
    }
    Ok(())
}

#[test]
fn sender_approval_stays_with_the_open_account() -> Result<(), Box<dyn std::error::Error>> {
    let mut workspace = channel_workspace();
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
        pending_sender(workspace, reply, peer, "123456");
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
    deliver(&mut workspace, remote.clone(), "404");
    let Acting::Send { owner, action } = channel_action(&workspace, "Approve")? else {
        return Err("missing remote approval action".into());
    };
    workspace.send("settings-window", "channels", "leave-workspace".into());
    deliver(&mut workspace, remote, "404");
    workspace.dispatch(&owner, &action);
    assert!(workspace.take_outbox().is_empty());
    let state = workspace
        .slot("channels")
        .and_then(|s| s.state())
        .ok_or("missing channels")??;
    assert!(state.get("senders_channel").is_none());
    assert!(!format!("{state:?}").contains("123456"));
    let reopened = open(&mut workspace, "first", 5)?;
    deliver(&mut workspace, reopened, "404");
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
        .rev()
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

const SETTINGS: &str = "settings-window";

fn open_channel_window(workspace: &mut Workspace) -> Result<(), Box<dyn std::error::Error>> {
    workspace.send("sidebar", "shell", Data::map([("page", "channels".into())]));
    workspace.set_mod_window(SETTINGS, Some(WindowState::default()));
    let status = status_request(workspace)?;
    telegram_status(workspace, status, "shared", Data::Nil);
    Ok(())
}

fn sender_list(workspace: &mut Workspace) -> Result<Data, Box<dyn std::error::Error>> {
    click(workspace, "Senders & OTP")?;
    workspace
        .take_outbox()
        .into_iter()
        .find(|(_, _, req)| req.get("rpc").and_then(Data::as_str) == Some("channels.senders.list"))
        .and_then(|(_, _, req)| req.get("id").cloned())
        .ok_or_else(|| "missing list request".into())
}

fn pending_sender(workspace: &mut Workspace, reply: Data, peer: &str, code: &str) {
    let row = Data::map([
        ("peer_id", peer.into()),
        ("allowed", false.into()),
        ("otp_pending", Data::map([("code", code.into())])),
    ]);
    workspace.send(
        "provider:moltis",
        "channels",
        Data::map([
            ("reply", reply),
            ("ok", true.into()),
            ("data", Data::map([("senders", Data::List(vec![row]))])),
        ]),
    );
}

#[test]
fn native_close_discards_draft_but_focus_and_resize_keep_it()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::open(bundled_roots()?, false);
    connect(&mut ws, "Laptop", "http://localhost:13131", 4);
    open_channel_window(&mut ws)?;
    click(&mut ws, "Add to Laptop")?;
    ws.send(
        "channels",
        "channels",
        Data::map([("msg", "account-id".into()), ("value", "shared".into())]),
    );
    let marker = uuid::Uuid::new_v4().to_string();
    let json = format!(r#"{{"key":"{marker}"}}"#);
    for (field, value) in [("token", &marker), ("advanced-json", &json)] {
        let edit = channel_input::private_change(&ws, field, value)?;
        ws.send("channels", "channels", edit);
    }
    let Acting::Send { owner, action } = channel_action(&ws, "Save Channel")? else {
        return Err("missing save".into());
    };
    let draft = |ws: &Workspace| -> Result<Data, Box<dyn std::error::Error>> {
        Ok(ws
            .slot("channels")
            .and_then(|slot| slot.state())
            .ok_or("missing draft")??)
    };
    for window in [
        WindowState {
            active: false,
            ..WindowState::default()
        },
        WindowState {
            size: Some((900, 700)),
            ..WindowState::default()
        },
        WindowState::default(),
    ] {
        ws.set_mod_window(SETTINGS, Some(window));
        let state = draft(&ws)?;
        assert!(
            state
                .get("form_fields")
                .and_then(|fields| fields.get("token"))
                .and_then(Data::as_str)
                == Some(marker.as_str())
        );
        assert!(state.get("advanced_json").and_then(Data::as_str) == Some(json.as_str()));
    }
    // Native release calls set_mod_window(None) even when the two windows
    // have identical geometry, activation state and decorations.
    ws.set_mod_window(SETTINGS, None);
    assert!(!format!("{:?}", draft(&ws)?).contains(&marker));
    open_channel_window(&mut ws)?;
    ws.dispatch(&owner, &action);
    assert!(ws.take_outbox().is_empty());
    assert!(channel_action(&ws, "Save Channel").is_err());
    Ok(())
}

#[test]
fn native_close_revokes_the_rendered_approval() -> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::open(bundled_roots()?, false);
    connect(&mut ws, "Laptop", "http://localhost:13131", 4);
    open_channel_window(&mut ws)?;
    let id = sender_list(&mut ws)?;
    pending_sender(&mut ws, id, "101", "123456");
    let Acting::Send { owner, action } = channel_action(&ws, "Approve")? else {
        return Err("missing approval".into());
    };
    ws.set_mod_window(
        SETTINGS,
        Some(WindowState {
            active: false,
            ..WindowState::default()
        }),
    );
    assert!(
        ws.view_tree(SETTINGS, &|_| true, &|_, _| None)?
            .lines()
            .contains("Pending OTP: 123456")
    );
    ws.set_mod_window(SETTINGS, None);
    open_channel_window(&mut ws)?;
    ws.dispatch(&owner, &action);
    assert!(ws.take_outbox().is_empty());
    assert!(
        !ws.view_tree(SETTINGS, &|_| true, &|_, _| None)?
            .lines()
            .contains("123456")
    );
    Ok(())
}

#[test]
fn native_close_drops_late_sender_lists_before_and_after_reopen()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = Workspace::open(bundled_roots()?, false);
    connect(&mut ws, "Laptop", "http://localhost:13131", 4);
    open_channel_window(&mut ws)?;
    let old = sender_list(&mut ws)?;
    ws.set_mod_window(SETTINGS, None);
    pending_sender(&mut ws, old.clone(), "101", "123456");
    let state = ws
        .slot("channels")
        .and_then(|slot| slot.state())
        .ok_or("missing state")??;
    assert!(!format!("{state:?}").contains("123456"));
    connect(&mut ws, "Remote", "https://remote.test", 5);
    open_channel_window(&mut ws)?;
    let current = sender_list(&mut ws)?;
    pending_sender(&mut ws, current, "101", "654321");
    pending_sender(&mut ws, old, "101", "123456");
    let view = ws.view_tree(SETTINGS, &|_| true, &|_, _| None)?.lines();
    assert!(view.contains("Pending OTP: 654321") && !view.contains("123456"));
    click(&mut ws, "Approve")?;
    let outbox = ws.take_outbox();
    let [(_, _, request)] = outbox.as_slice() else {
        return Err("expected one approval".into());
    };
    assert_eq!(
        request.get("rpc").and_then(Data::as_str),
        Some("channels.senders.approve")
    );
    assert_eq!(request.get("expected_generation"), Some(&Data::Integer(5)));
    assert_eq!(
        request
            .get("params")
            .and_then(|p| p.get("account_id"))
            .and_then(Data::as_str),
        Some("shared")
    );
    Ok(())
}

#[test]
fn telegram_start_receipt_matches_the_clicked_account_and_server()
-> Result<(), Box<dyn std::error::Error>> {
    let mut workspace = channel_workspace();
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
    let mut workspace = channel_workspace();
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
        Data::map([("msg", "account-id".into()), ("value", "my-bot".into())]),
    );
    let token = uuid::Uuid::new_v4().to_string();
    let change = channel_input::private_change(&workspace, "token", &token)?;
    workspace.send("channels", "channels", change);
    click(&mut workspace, "Save Channel")?;
    let outbox = workspace.take_outbox();
    let add = outbox
        .iter()
        .map(|(_, _, req)| req)
        .find(|req| req.get("rpc").and_then(Data::as_str) == Some("channels.add"))
        .ok_or("missing channels.add")?;
    assert_eq!(add.get("expected_generation"), Some(&Data::Integer(4)));
    assert!(
        add.get("params")
            .and_then(|p| p.get("config"))
            .and_then(|c| c.get("token"))
            .and_then(Data::as_str)
            == Some(token.as_str())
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
