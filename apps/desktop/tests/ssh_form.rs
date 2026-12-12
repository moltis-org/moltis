#![cfg(feature = "ssh")]

use {
    moonframe::moonframe_core::{
        Acting, Action, Command, Data, Request, Roots, ViewAct, Workspace,
    },
    std::path::Path,
};

#[test]
fn daemon_buttons_require_and_bind_the_active_local_profile() -> Result<(), String> {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
    let mut workspace = Workspace::open(Roots::new([app]), false);
    let server = |id: &str, kind: &str, local: bool| {
        Data::map([
            ("id", id.into()),
            ("name", "This computer".into()),
            ("address", "http://127.0.0.1:13131".into()),
            ("kind", kind.into()),
            ("is_local", local.into()),
        ])
    };
    let local = server("local", "direct", true);
    let ssh = server("remote", "ssh", false);
    let forward = server("forward", "direct", false);
    let servers = Data::List(vec![local.clone(), ssh.clone(), forward.clone()]);
    let snapshot = |generation, active: &Data| {
        Data::map([
            ("servers", servers.clone()),
            ("active_server", active.clone()),
            ("generation", Data::Integer(generation)),
            ("connected", true.into()),
            ("allows_local", true.into()),
        ])
    };
    let mut check = |value: Data, visible: bool| -> Result<(), String> {
        let generation = value
            .get("generation")
            .cloned()
            .ok_or("missing generation")?;
        workspace.set_host("moltis", value);
        let tree = workspace.view_tree("servers", &|_| true, &|_, _| None)?;
        for (label, field) in [
            ("Restart", "restart_local_daemon"),
            ("Stop", "stop_local_daemon"),
        ] {
            let mut buttons = tree.nodes.iter().filter(|node| node.name == label);
            let button = buttons.next();
            assert_eq!(
                button.is_some(),
                visible,
                "{label} at generation {generation:?}"
            );
            assert!(buttons.next().is_none());
            let Some(button) = button else {
                continue;
            };
            let Acting::Send {
                action: Action::Send { to: Some(to), msg },
                ..
            } = workspace.view_act("servers", &|_| true, &button.reference, &ViewAct::Click)?
            else {
                return Err(format!("missing {label} action"));
            };
            assert_eq!(to, "provider:moltis");
            assert_eq!(msg.get(field), Some(&Data::Bool(true)));
            assert_eq!(msg.get("server_id").and_then(Data::as_str), Some("local"));
            assert_eq!(msg.get("generation"), Some(&generation));
        }
        Ok(())
    };
    check(snapshot(1, &local), true)?;
    check(snapshot(2, &ssh), false)?;
    check(snapshot(3, &forward), false)?;
    check(snapshot(4, &server("local", "ssh", false)), false)?;
    for (field, flag) in [
        ("allows_local", false),
        ("demo", true),
        ("connected", false),
    ] {
        let Data::Map(mut state) = snapshot(5, &local) else {
            return Err("expected snapshot map".into());
        };
        state.insert(field.into(), flag.into());
        check(Data::Map(state), false)?;
    }
    check(snapshot(5, &local), true)
}

#[test]
fn server_drafts_survive_refresh_but_clear_on_external_switch() -> Result<(), String> {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
    let mut workspace = Workspace::open(Roots::new([app]), false);
    let snapshot = |generation, id: &str, connected: bool| {
        Data::map([
            ("generation", Data::Integer(generation)),
            ("active_server", Data::map([("id", id.into())])),
            ("connected", connected.into()),
            ("supports_ssh", true.into()),
        ])
    };
    workspace.set_host("moltis", snapshot(1, "first", true));
    workspace.send(
        "servers",
        "servers",
        Data::map([("kind", "private_ssh".into())]),
    );
    workspace.send(
        "servers",
        "servers",
        Data::map([("msg", "destination".into()), ("value", "studio".into())]),
    );
    workspace.send("servers", "servers", "cloud-open".into());
    workspace.take_outbox();
    workspace.send(
        "provider:moltis",
        "servers",
        Data::map([("reply", "cloud-review".into()), ("ok", true.into())]),
    );
    let marker = uuid::Uuid::new_v4().to_string();
    let check = |workspace: &Workspace, expected: &str| -> Result<(), String> {
        let state = workspace
            .slot("servers")
            .and_then(|slot| slot.state())
            .ok_or("missing state")?
            .map_err(|e| e.to_string())?;
        for field in ["gateway_key", "cloud_token"] {
            assert!(
                state.get(field).and_then(Data::as_str) == Some(expected),
                "{field}"
            );
        }
        let view = workspace.view_tree("servers", &|_| true, &|_, _| None)?;
        for name in ["Verify & Connect", "Look up and save price"] {
            assert!(
                view.nodes
                    .iter()
                    .any(|node| node.name == name && node.disabled == expected.is_empty()),
                "{name}"
            );
        }
        assert!(!view.lines().contains(&marker));
        Ok(())
    };
    for (generation, id, next_generation, next_id) in
        [(1, "first", 2, "first"), (2, "first", 2, "second")]
    {
        for field in ["gateway-key", "cloud-token"] {
            workspace.send(
                "servers",
                "servers",
                Data::map([("msg", field.into()), ("value", marker.as_str().into())]),
            );
        }
        workspace.set_host("moltis", snapshot(generation, id, false));
        check(&workspace, &marker)?;
        workspace.set_host("moltis", snapshot(next_generation, next_id, true));
        check(&workspace, "")?;
    }
    Ok(())
}

#[test]
fn private_gateway_sends_one_explicit_request_and_clears_the_key() -> Result<(), String> {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
    let mut workspace = Workspace::open(Roots::new([app]), false);
    workspace.set_host("moltis", Data::map([("supports_ssh", true.into())]));
    workspace.take_outbox();
    let send = |workspace: &mut Workspace, data| workspace.send("servers", "servers", data);
    send(&mut workspace, Data::map([("kind", "private_ssh".into())]));
    let change =
        |field: &str, value: &str| Data::map([("msg", field.into()), ("value", value.into())]);
    send(&mut workspace, change("destination", "studio"));
    let token = uuid::Uuid::new_v4().to_string();
    send(&mut workspace, change("gateway-key", &token));
    send(&mut workspace, change("destination", "other"));
    send(&mut workspace, "add-server".into());
    assert!(workspace.take_outbox().is_empty());
    send(&mut workspace, change("gateway-key", &token));
    let live = |_: &str, id: &str| (id == "srv-gateway-key").then(|| token.clone());
    let view = workspace.view_tree("servers", &|_| true, &live)?;
    assert!(
        view.nodes
            .iter()
            .any(|n| n.name == "Verify & Connect" && !n.disabled)
    );
    assert!(!view.lines().contains(&token));
    assert!(
        !workspace
            .view_tree("servers", &|_| true, &|_, _| None)?
            .lines()
            .contains(&token)
    );
    send(&mut workspace, "add-server".into());
    send(&mut workspace, "add-server".into());
    let outbox = workspace.take_outbox();
    let [(_, _, request)] = outbox.as_slice() else {
        return Err("expected one add request".into());
    };
    let spec = request.get("add_server").ok_or("missing SSH request")?;
    assert_eq!(
        spec.get("destination").and_then(Data::as_str),
        Some("other")
    );
    assert_eq!(spec.get("kind").and_then(Data::as_str), Some("private_ssh"));
    assert_eq!(spec.get("remote_port"), Some(&Data::Integer(13131)));
    assert!(spec.get("api_key").and_then(Data::as_str) == Some(&token));
    workspace.send(
        "provider:moltis",
        "servers",
        Data::map([
            ("reply", "add-server".into()),
            ("ok", false.into()),
            ("error", "Connection failed".into()),
        ]),
    );
    let retry = workspace.view_tree("servers", &|_| true, &|_, _| None)?;
    assert!(
        retry
            .nodes
            .iter()
            .any(|n| n.name == "Verify & Connect" && n.disabled)
    );
    assert!(!retry.lines().contains(&token));
    Ok(())
}

#[test]
fn saved_server_actions_show_failures_and_wait_for_selection() -> Result<(), String> {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
    let mut workspace = Workspace::open(Roots::new([app]), false);
    workspace.set_host("moltis", Data::map([("supports_ssh", true.into())]));
    workspace.take_outbox();
    workspace.take_requests();
    workspace.send(
        "servers",
        "servers",
        Data::map([("connect_server", "other".into())]),
    );
    let activated = |w: &mut Workspace| {
        w.take_requests()
            .contains(&("shell".into(), Request::Command(Command::Activate)))
    };
    assert!(!activated(&mut workspace));
    let outbox = workspace.take_outbox();
    let [(to, _, request)] = outbox.as_slice() else {
        return Err("expected selection before navigation".into());
    };
    assert_eq!(to, "moltis");
    assert_eq!(
        request.get("select_server").and_then(Data::as_str),
        Some("other")
    );
    assert_eq!(
        request.get("id").and_then(Data::as_str),
        Some("select-server")
    );

    for action in ["select-server", "remove-server"] {
        let error = format!("Failed {action}");
        workspace.send(
            "provider:moltis",
            "servers",
            Data::map([
                ("reply", action.into()),
                ("ok", false.into()),
                ("error", error.as_str().into()),
            ]),
        );
        assert!(workspace.take_outbox().is_empty());
        assert!(!activated(&mut workspace));
        let view = workspace.view_tree("servers", &|_| true, &|_, _| None)?;
        assert!(view.lines().contains(&error));
    }
    workspace.send(
        "provider:moltis",
        "servers",
        Data::map([("reply", "select-server".into()), ("ok", true.into())]),
    );
    let view = workspace.view_tree("servers", &|_| true, &|_, _| None)?;
    assert!(!view.lines().contains("Failed remove-server"));
    assert!(activated(&mut workspace));
    Ok(())
}
