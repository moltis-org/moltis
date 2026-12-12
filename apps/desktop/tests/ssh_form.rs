#![cfg(feature = "ssh")]

use {
    moonframe::moonframe_core::{Data, Roots, Workspace},
    std::path::Path,
};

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
