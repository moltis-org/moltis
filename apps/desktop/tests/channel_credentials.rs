use {
    moonframe::moonframe_core::{Data, Roots, Workspace},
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
        let input = || change(Data::map([("field", field.into())]), &marker);
        send(&mut workspace, input());
        send(&mut workspace, change("advanced-json".into(), &json));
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
        send(&mut workspace, action("save-channel"));
        send(&mut workspace, action("save-channel"));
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
                ("reply", "ch-save".into()),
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
        send(&mut workspace, input());
        send(&mut workspace, action("save-channel"));
        assert!(workspace.take_outbox().is_empty());
        send(&mut workspace, change("advanced-json".into(), &json));
        let tree = workspace.view_tree("channels", &|_| true, &|_, _| None)?;
        assert!(
            tree.nodes
                .iter()
                .any(|n| n.name == "Save Channel" && !n.disabled)
        );
        send(&mut workspace, "cancel-form".into());
    }
    send(&mut workspace, action("new-channel"));
    send(&mut workspace, change("advanced-json".into(), &json));
    connect(&mut workspace, 2);
    let state = workspace
        .slot("channels")
        .ok_or("missing channels")?
        .state()
        .ok_or("missing state")??;
    assert_eq!(state.get("advanced_json").and_then(Data::as_str), Some(""));
    Ok(())
}
