use {
    crate::{Acting, Data, ViewAct, Workspace, desktop},
    moltis_desktop_chat::data_conv::json_to_data,
    serde_json::{Value, json},
    std::error::Error,
};

fn connect(ws: &mut Workspace, server: &str, generation: i64, key: &str) {
    let sessions = json!([
        {"key": "a", "title": "Release checklist", "project_id": "desktop"},
        {"key": "b", "title": "Trail routes", "unread": true, "elapsed_seconds": 120},
        {"key": "c", "title": "Build", "replying": true},
    ]);
    ws.set_host(
        "moltis",
        json_to_data(&json!({
            "active_server": {"id": server, "name": server, "address":"https://example.org"}, "connected": true,
            "phase": {"kind": "connected"}, "generation": generation, "data_epoch": generation,
            "selected_session": key, "sessions": sessions,
            "selected_session_info": if key == "a" { &sessions[0] } else { &sessions[1] },
            "archived_sessions": [{"key":"old", "title":"Retired"}],
            "identity":{"owner_name":"Alex Moon"},
        })),
    );
    ws.flush();
}

fn send(ws: &mut Workspace, msg: Value) {
    ws.send("shell", "sidebar", json_to_data(&msg));
    ws.flush();
}

fn view(ws: &Workspace) -> Result<String, Box<dyn Error>> {
    let tree = ws.view_tree("sidebar", &|_| true, &|_, _| None)?;
    assert!(ws.problems().is_empty(), "{:?}", ws.problems());
    Ok(tree.lines())
}

#[test]
fn recents_new_chat_works_when_expanded_and_folded() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    connect(&mut ws, "Laptop", 1, "b");
    for folded in [false, true] {
        if folded {
            send(&mut ws, json!({"fold":"Recents"}));
        }
        ws.take_outbox();
        let tree = ws.view_tree("sidebar", &|_| true, &|_, _| None)?;
        let button = tree
            .nodes
            .iter()
            .skip_while(|node| node.name != "Recents")
            .find(|node| node.role == "button" && node.name == "New chat")
            .ok_or("missing New chat button beside Recents")?;
        let Acting::Send { owner, action } =
            ws.view_act("sidebar", &|_| true, &button.reference, &ViewAct::Click)?
        else {
            return Err("missing New chat action".into());
        };
        ws.dispatch(&owner, &action);
        ws.flush();
        assert!(ws.take_outbox().iter().any(|(_, owner, msg)| {
            owner == "sidebar" && msg.get("new_session") == Some(&Data::Bool(true))
        }));
        assert_eq!(view(&ws)?.contains("Trail routes"), !folded);
    }
    Ok(())
}

#[test]
fn sidebar_folders_history_and_profile_scoping() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    ws.set_host(
        "moltis",
        json_to_data(&json!({
            "generation":2,"data_epoch":2,"connected":true,
            "active_server":{"id":"Laptop","name":"Laptop","address":"https://example.org"},
            "selected_session":"a"
        })),
    );
    ws.flush();
    connect(&mut ws, "Laptop", 2, "a");
    send(
        &mut ws,
        json!({"generation":2,"folders":[{"id":"desktop","label":"Mac app"}]}),
    );
    send(
        &mut ws,
        json!({"generation":2,"requests":[{"type":"telegram","account_id":"home","count":2}]}),
    );
    let tree = view(&ws)?;
    for label in [
        "Agents",
        "Channels",
        "Automations",
        "Activity",
        "Telegram requests",
        "2 senders need approval",
        "Running",
        "Projects",
        "Mac app",
        "Release checklist",
        "Recents",
        "Trail routes",
        "Alex Moon",
    ] {
        assert!(tree.contains(label), "{label} missing in {tree}");
    }
    send(&mut ws, json!({"folder":"desktop","expand":false}));
    assert!(!view(&ws)?.contains("Release checklist"));
    send(
        &mut ws,
        json!({"menu":"options","key":"b","label":"Trail routes"}),
    );
    assert!(view(&ws)?.contains("Pin chat"));
    send(&mut ws, json!({"pick":"pin"}));
    assert!(view(&ws)?.contains("Pinned"));
    send(&mut ws, json!({"fold":"Pinned"}));
    assert!(!view(&ws)?.contains("Trail routes"));
    connect(&mut ws, "Laptop", 2, "b");
    ws.take_outbox();
    send(&mut ws, json!({"step":-1}));
    assert!(
        ws.take_outbox()
            .iter()
            .any(|(_, owner, msg)| owner == "sidebar"
                && msg.get("select_session") == Some(&Data::from("a")))
    );
    connect(&mut ws, "Remote", 3, "a");
    send(
        &mut ws,
        json!({"generation":2, "folders":[{"id":"desktop","label":"Earlier project"}]}),
    );
    let remote = view(&ws)?;
    assert!(
        !remote.contains("Pinned")
            && !remote.contains("Telegram requests")
            && !remote.contains("Earlier project")
    );
    connect(&mut ws, "Laptop", 4, "b");
    assert!(view(&ws)?.contains("Pinned"));
    Ok(())
}

#[test]
fn sidebar_filters_archive_and_search_ignore_stale_results() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    connect(&mut ws, "Laptop", 1, "a");
    for (filter, expected, hidden) in [
        ("unread", "Trail routes", "Build"),
        ("running", "Build", "Trail routes"),
        ("archived", "Retired", "Build"),
    ] {
        send(&mut ws, json!({"pick":filter}));
        let tree = view(&ws)?;
        assert!(tree.contains(expected) && !tree.contains(hidden), "{tree}");
    }
    send(&mut ws, json!("focus-search"));
    send(&mut ws, json!({"msg":"search","value":"trail"}));
    send(&mut ws, json!("submit-search"));
    let id = ws
        .take_outbox()
        .into_iter()
        .find(|(_, owner, msg)| {
            owner == "sidebar" && msg.get("rpc").and_then(Data::as_str) == Some("sessions.search")
        })
        .and_then(|(_, _, msg)| msg.get("id").cloned())
        .ok_or("missing search")?;
    send(&mut ws, json!({"msg":"search","value":"release"}));
    ws.send(
        "provider:moltis",
        "sidebar",
        Data::map([
            ("reply", id),
            ("ok", true.into()),
            (
                "data",
                json_to_data(&json!({"results":[{"sessionKey":"b","label":"Stale result"}]})),
            ),
        ]),
    );
    ws.flush();
    let tree = view(&ws)?;
    assert!(
        tree.contains("Release checklist") && !tree.contains("Stale result"),
        "{tree}"
    );
    Ok(())
}

#[test]
fn sidebar_migrates_local_pins_only_once_and_unpins_on_server() -> Result<(), Box<dyn Error>> {
    let mut ws = desktop()?;
    connect(&mut ws, "Laptop", 1, "b");
    send(&mut ws, json!({"menu":"options","key":"b"}));
    send(&mut ws, json!({"pick":"pin"}));
    ws.take_outbox();
    let publish = |ws: &mut Workspace, pinned: bool| {
        ws.set_host("moltis", json_to_data(&json!({
            "active_server":{"id":"Laptop","name":"Laptop","address":"https://example.org"}, "generation":2,"data_epoch":2,
            "connected":true,"selected_session":"b",
            "sessions":[{"key":"b","title":"Trail routes","pinned":pinned}]
        })));
        ws.flush();
    };
    let patches = |ws: &mut Workspace| {
        ws.take_outbox()
            .into_iter()
            .filter_map(|(_, _, msg)| {
                if msg.get("rpc")?.as_str()? != "sessions.organize" {
                    return None;
                }
                msg.get("params")?.get("pinned")?.as_bool()
            })
            .collect::<Vec<_>>()
    };
    publish(&mut ws, false);
    assert_eq!(patches(&mut ws), [true]);
    publish(&mut ws, true);
    assert!(view(&ws)?.contains("Pinned"));
    send(&mut ws, json!({"menu":"options","key":"b"}));
    send(&mut ws, json!({"pick":"pin"}));
    assert_eq!(patches(&mut ws), [false]);
    publish(&mut ws, false);
    assert!(patches(&mut ws).is_empty());
    assert!(!view(&ws)?.contains("Pinned"));
    Ok(())
}
