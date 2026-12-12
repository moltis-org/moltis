#[path = "support/channel_input.rs"]
mod channel_input;

use {
    channel_input::{channel_action, private_change},
    moonframe::moonframe_core::{Acting, Data, Roots, Workspace},
    std::path::Path,
};

#[test]
fn channel_credentials_are_write_only_and_cleared_on_submit()
-> Result<(), Box<dyn std::error::Error>> {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
    let mut workspace = Workspace::open(Roots::new([app]), false);
    let connect = |ws: &mut Workspace, generation| {
        ws.set_host(
            "moltis",
            Data::map([
                ("connected", true.into()),
                ("generation", Data::Integer(generation)),
                (
                    "active_server",
                    Data::map([
                        ("name", "Fixture".into()),
                        ("address", "http://localhost".into()),
                    ]),
                ),
            ]),
        );
    };
    connect(&mut workspace, 1);
    workspace.take_outbox();
    let send = |ws: &mut Workspace, msg| ws.send("channels", "channels", msg);
    let action =
        |name: &str| Data::map([("action", name.into()), ("generation", Data::Integer(1))]);
    let change = |msg: Data, value: &str| Data::map([("msg", msg), ("value", value.into())]);
    let marker = uuid::Uuid::new_v4().to_string();
    let json = format!(r#"{{"token":"{marker}"}}"#);
    for (provider, field) in [
        ("telegram", "token"),
        ("discord", "token"),
        ("slack", "app_token"),
        ("slack", "bot_token"),
        ("matrix", "access_token"),
        ("msteams", "app_password"),
        ("nostr", "secret_key"),
    ] {
        send(&mut workspace, action("new-channel"));
        send(&mut workspace, Data::map([("pick_type", provider.into())]));
        send(&mut workspace, change("account-id".into(), "fixture"));
        let input = private_change(&workspace, field, &marker)?;
        let advanced = private_change(&workspace, "advanced-json", &json)?;
        send(&mut workspace, input.clone());
        send(&mut workspace, advanced.clone());
        let old_id = format!("ch-field-{provider}-{field}");
        for live in [false, true] {
            let tree = workspace.view_tree("channels", &|_| true, &|_, id| {
                (live && (id == old_id || id == "ch-adv-json")).then(|| marker.clone())
            })?;
            assert!(
                tree.nodes
                    .iter()
                    .any(|n| n.name == "Save Channel" && !n.disabled)
            );
            assert!(
                !tree.lines().contains(&marker),
                "exposed {provider} {field}, live={live}"
            );
        }
        let Acting::Send {
            owner,
            action: save,
        } = channel_action(&workspace, "Save Channel")?
        else {
            return Err("missing save action".into());
        };
        workspace.dispatch(&owner, &save);
        workspace.dispatch(&owner, &save);
        let outbox = workspace.take_outbox();
        let [(_, _, request)] = outbox.as_slice() else {
            return Err("expected one save".into());
        };
        assert_eq!(
            request.get("rpc").and_then(Data::as_str),
            Some("channels.add")
        );
        assert!(
            request
                .get("params")
                .and_then(|p| p.get("config"))
                .and_then(|c| c.get(field))
                .and_then(Data::as_str)
                == Some(marker.as_str())
        );
        assert!(
            request
                .get("json_field")
                .and_then(|j| j.get("text"))
                .and_then(Data::as_str)
                == Some(json.as_str())
        );
        workspace.send(
            "provider:moltis",
            "channels",
            Data::map([
                ("reply", request.get("id").ok_or("missing save id")?.clone()),
                ("ok", false.into()),
                ("error", marker.clone().into()),
            ]),
        );
        let tree = workspace.view_tree("channels", &|_| true, &|_, _| None)?;
        assert!(!tree.lines().contains(&marker));
        assert!(
            tree.nodes
                .iter()
                .any(|n| n.name == "Save Channel" && n.disabled)
        );
        send(&mut workspace, input);
        send(&mut workspace, advanced);
        workspace.dispatch(&owner, &save);
        assert!(workspace.take_outbox().is_empty());
        let fresh = private_change(&workspace, field, &marker)?;
        send(&mut workspace, fresh);
        workspace.dispatch(&owner, &save);
        assert!(workspace.take_outbox().is_empty());
        let fresh = private_change(&workspace, "advanced-json", &json)?;
        send(&mut workspace, fresh);
        let tree = workspace.view_tree("channels", &|_| true, &|_, _| None)?;
        assert!(
            tree.nodes
                .iter()
                .any(|n| n.name == "Save Channel" && !n.disabled)
        );
        // Even with replacement credentials, an old click cannot submit the new draft.
        workspace.dispatch(&owner, &save);
        assert!(workspace.take_outbox().is_empty());
        let Acting::Send {
            owner,
            action: retry,
        } = channel_action(&workspace, "Save Channel")?
        else {
            return Err("missing retry action".into());
        };
        workspace.dispatch(&owner, &retry);
        let retried = workspace.take_outbox();
        let [(_, _, new_request)] = retried.as_slice() else {
            return Err("expected one retry".into());
        };
        let complete = |ws: &mut Workspace, req: &Data| -> Result<(), String> {
            let reply = req.get("id").ok_or("missing save id")?.clone();
            ws.send(
                "provider:moltis",
                "channels",
                Data::map([("reply", reply), ("ok", true.into())]),
            );
            Ok(())
        };
        complete(&mut workspace, request)?;
        assert!(workspace.take_outbox().is_empty());
        assert!(
            workspace
                .view_tree("channels", &|_| true, &|_, _| None)?
                .nodes
                .iter()
                .any(|n| n.name == "Saving…" && n.disabled)
        );
        complete(&mut workspace, new_request)?;
        assert!(workspace.take_outbox().iter().any(|(_, _, req)| req.get("rpc").and_then(Data::as_str) == Some("channels.status")));
    }
    send(&mut workspace, action("new-channel"));
    let advanced = private_change(&workspace, "advanced-json", &json)?;
    send(&mut workspace, advanced);
    connect(&mut workspace, 2);
    let state = workspace
        .slot("channels")
        .ok_or("missing channels")?
        .state()
        .ok_or("missing state")??;
    assert_eq!(state.get("advanced_json").and_then(Data::as_str), Some(""));
    Ok(())
}
