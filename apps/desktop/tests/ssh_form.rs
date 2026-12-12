#![cfg(feature = "ssh")]

use {
    moonframe::moonframe_core::{Data, Roots, Workspace},
    std::path::Path,
};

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
