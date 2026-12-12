//! Exercise the actual Providers workspace through the native RPC admission check.
use {
    anyhow::{Context, Result},
    moonframe::moonframe_core::{Acting, Action, Data, Input, Roots, ViewAct, Workspace},
    serde_json::{Value, json},
    std::path::Path,
};

use crate::{
    data_conv::{data_to_json, json_to_data},
    provider::action_target::Target,
};

fn workspace() -> Workspace {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("app");
    Workspace::open(Roots::new([app]), false)
}

fn requests(ws: &mut Workspace) -> Vec<Value> {
    ws.take_outbox()
        .into_iter()
        .filter(|(_, from, _)| from == "providers")
        .map(|(to, _, msg)| {
            assert_eq!(to, "moltis");
            data_to_json(&msg)
        })
        .collect()
}

fn connect(ws: &mut Workspace, server: &str, generation: u64) -> Result<()> {
    ws.set_host(
        "moltis",
        json_to_data(&json!({
            "generation":generation,"connected":true,
            "active_server":{"id":server,"name":"Same label"}
        })),
    );
    let catalog = requests(ws);
    assert_eq!(catalog.len(), 4);
    let available = catalog
        .iter()
        .find(|r| r["rpc"] == "providers.available")
        .context("missing catalog")?;
    ws.send(
        "moltis",
        "providers",
        json_to_data(&json!({
            "reply":available["id"], "ok":true, "data":{"providers":[{"name":"example"}]}
        })),
    );
    Ok(())
}

fn click(ws: &Workspace, label: &str) -> Result<Data> {
    let view = ws
        .view_tree("providers", &|_| true, &|_, _| None)
        .map_err(anyhow::Error::msg)?;
    let button = view
        .nodes
        .iter()
        .find(|n| n.name == label && !n.disabled)
        .context("missing button")?;
    let Acting::Send {
        action: Action::Send { msg, .. },
        ..
    } = ws
        .view_act("providers", &|_| true, &button.reference, &ViewAct::Click)
        .map_err(anyhow::Error::msg)?
    else {
        anyhow::bail!("expected provider button");
    };
    Ok(msg)
}

fn edit(ws: &Workspace, field: &str, text: &str) -> Result<Data> {
    let view = ws
        .view_tree("providers", &|_| true, &|_, _| None)
        .map_err(anyhow::Error::msg)?;
    for node in view.nodes.iter().filter(|n| n.role == "textbox") {
        if let Acting::Fill {
            change: Some(change),
            id,
            text,
            ..
        } = ws
            .view_act(
                "providers",
                &|_| true,
                &node.reference,
                &ViewAct::Fill(text.into()),
            )
            .map_err(anyhow::Error::msg)?
            && change.get("msg").and_then(Data::as_str) == Some(field)
        {
            if field.ends_with("-key") {
                assert!(id.is_none());
            }
            return Ok(Input::message_at(&change, &text, text.len()));
        }
    }
    anyhow::bail!("missing provider input")
}

fn admitted(request: &Value, server: &str, generation: u64) -> Result<bool> {
    let target = Target {
        server: Some(server),
        generation,
        demo: false,
    };
    Ok(target.provider(request.as_object().context("expected RPC object")?))
}

#[test]
fn provider_save_and_refresh_are_bound_at_native_dispatch() -> Result<()> {
    let mut ws = workspace();
    connect(&mut ws, "a", 1)?;
    ws.send("providers", "providers", click(&ws, "Configure")?);
    let mut pending = Value::Null;
    for ok in [false, true] {
        ws.send(
            "providers",
            "providers",
            edit(&ws, "form-key", "dummy-key")?,
        );
        let save = click(&ws, "Save Key")?;
        assert!(!format!("{save:?}").contains("dummy-key"));
        ws.send("providers", "providers", save.clone());
        ws.send("providers", "providers", save);
        let sent = requests(&mut ws);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["rpc"], "providers.save_key");
        assert_eq!(sent[0]["params"]["apiKey"], "dummy-key");
        let reply = json!({"reply":sent[0]["id"],"ok":ok});
        ws.send("moltis", "providers", json_to_data(&reply));
        let reload = requests(&mut ws);
        if !ok {
            assert!(reload.is_empty());
            continue;
        }
        pending = reply;
        assert_eq!(reload.len(), 5);
        for method in [
            "providers.available",
            "models.list_all",
            "providers.local.status",
            "providers.local.models",
        ] {
            assert!(reload.iter().any(|r| r["rpc"] == method));
        }
        assert!(reload.iter().any(|r| r["refresh_models"] == true));
        for request in sent.iter().chain(&reload) {
            assert!(admitted(request, "a", 1)?);
            assert!(!admitted(request, "b", 1)?);
            assert!(!admitted(request, "b", 2)?);
            assert!(!admitted(request, "a", 3)?);
        }
    }
    ws.send("moltis", "providers", json_to_data(&pending));
    assert!(requests(&mut ws).is_empty());
    Ok(())
}

#[test]
fn provider_delayed_save_edit_and_reply_never_follow_profile_switches() -> Result<()> {
    let mut ws = workspace();
    connect(&mut ws, "a", 1)?;
    let open = click(&ws, "Configure")?;
    ws.send("providers", "providers", open.clone());
    let old_edit = edit(&ws, "form-key", "dummy-old")?;
    ws.send("providers", "providers", old_edit.clone());
    let old_save = click(&ws, "Save Key")?;
    ws.send("providers", "providers", old_save.clone());
    let old = requests(&mut ws);
    assert_eq!(old.len(), 1);
    for (server, generation) in [("b", 2), ("a", 3)] {
        connect(&mut ws, server, generation)?;
        ws.send("providers", "providers", open.clone());
        assert!(click(&ws, "Save Key").is_err());
        ws.send("providers", "providers", click(&ws, "Configure")?);
        ws.send(
            "providers",
            "providers",
            edit(&ws, "form-key", "dummy-current")?,
        );
        ws.send("providers", "providers", old_edit.clone());
        ws.send("providers", "providers", old_save.clone());
        ws.send(
            "moltis",
            "providers",
            json_to_data(&json!({"reply":old[0]["id"],"ok":true})),
        );
        assert!(requests(&mut ws).is_empty());
        ws.send("providers", "providers", click(&ws, "Save Key")?);
        let live = requests(&mut ws);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0]["params"]["apiKey"], "dummy-current");
        assert!(admitted(&live[0], server, generation)?);
    }
    Ok(())
}

#[test]
fn custom_provider_cancel_drops_secret_and_delayed_form_controls() -> Result<()> {
    let mut ws = workspace();
    connect(&mut ws, "a", 1)?;
    ws.send("providers", "providers", click(&ws, "Custom Provider")?);
    let old_edit = edit(&ws, "custom-key", "dummy-custom")?;
    ws.send("providers", "providers", old_edit.clone());
    let stale = click(&ws, "Add Provider")?;
    let inspected = ws
        .view_tree("providers", &|_| true, &|_, _| Some("dummy-live".into()))
        .map_err(anyhow::Error::msg)?;
    assert!(!format!("{inspected:?}").contains("dummy-custom"));
    ws.send("providers", "providers", click(&ws, "Cancel")?);
    ws.send("providers", "providers", click(&ws, "Custom Provider")?);
    for (name, value) in [
        ("custom-name", "local"),
        ("custom-url", "https://example.invalid"),
    ] {
        ws.send("providers", "providers", edit(&ws, name, value)?);
    }
    ws.send("providers", "providers", old_edit);
    ws.send("providers", "providers", stale);
    assert!(requests(&mut ws).is_empty());
    ws.send("providers", "providers", click(&ws, "Add Provider")?);
    let sent = requests(&mut ws);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["rpc"], "providers.add_custom");
    assert!(sent[0]["params"].get("apiKey").is_none());
    assert!(admitted(&sent[0], "a", 1)?);
    assert!(!admitted(&sent[0], "a", 3)?);
    Ok(())
}
