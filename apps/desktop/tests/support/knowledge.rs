use {
    super::{Acting, ViewAct, desktop_with_entries, knowledge},
    moltis_desktop_chat::data_conv::json_to_data,
    moonframe::{Handle, Moonframe, Native},
    serde_json::json,
    std::sync::Arc,
};

#[test]
fn knowledge_opens_saved_note_and_reviews_before_sending() -> Result<(), Box<dyn std::error::Error>>
{
    let dir = tempfile::tempdir()?;
    let entries = knowledge::install(Moonframe::new("test-library")).entry_handle();
    assert!(entries.set_files_dir(dir.path()).is_empty());
    let mut ws = desktop_with_entries(Some(&entries))?;
    let entry = moonbase::ENTRY_NAME;
    ws.set_host("moltis", json_to_data(&json!({"connected":true, "phase":{"kind":"connected"}, "selected_session":"main", "generation":1})));
    ws.set_host(
        entry,
        json_to_data(&json!({"available":true,"vault":{"name":"Knowledge"},"counts":{"all":1}})),
    );
    ws.send(
        "chat",
        "shell",
        json_to_data(&json!({"page":"knowledge","path":"notes/Design.md"})),
    );
    ws.flush();
    let requests = ws.take_outbox();
    assert!(
        requests.iter().any(|(to, _, msg)| to == entry
            && moltis_desktop_chat::data_conv::data_to_json(msg)["watch"]["path"]
                == "notes/Design.md"),
        "{requests:?} {:?}",
        ws.problems()
    );
    ws.send("provider:moonbase:app", entry, json_to_data(&json!({"view":"note","data":{"path":"notes/Design.md","exists":true,"text":"# Design\n\nPrivate content"}})));
    ws.flush();
    let tree = ws.view_tree(entry, &|_| true, &|_, _| None)?;
    let ask = tree
        .nodes
        .iter()
        .find(|node| node.name == "Ask Moltis")
        .ok_or_else(|| format!("{} {:?}", tree.lines(), ws.problems()))?;
    let Acting::Send { owner, action } =
        ws.view_act(entry, &|_| true, &ask.reference, &ViewAct::Click)?
    else {
        return Err("Ask not clickable".into());
    };
    ws.dispatch(&owner, &action);
    ws.flush();
    let view = ws.view_tree(entry, &|_| true, &|_, _| None)?.lines();
    assert!(
        view.contains("Review before sending"),
        "{view} {:?}",
        ws.problems()
    );
    assert!(!ws.take_outbox().iter().any(|(to, ..)| to == "moltis"));
    let tree = ws.view_tree(entry, &|_| true, &|_, _| None)?;
    let input = tree
        .nodes
        .iter()
        .find(|node| node.name.starts_with("Ask about"))
        .ok_or_else(|| tree.lines())?;
    let Acting::Fill {
        owner,
        change: Some(change),
        text,
        ..
    } = ws.view_act(
        entry,
        &|_| true,
        &input.reference,
        &ViewAct::Fill("Why?".into()),
    )?
    else {
        return Err("no question field".into());
    };
    ws.send(
        "test",
        &owner,
        super::Input::message_at(&change, &text, text.len()),
    );
    ws.flush();
    let click = |ws: &mut super::Workspace, name: &str| -> Result<(), String> {
        let tree = ws.view_tree(entry, &|_| true, &|_, _| None)?;
        let button = tree
            .nodes
            .iter()
            .find(|n| n.name == name && !n.disabled)
            .ok_or_else(|| tree.lines())?;
        let Acting::Send { owner, action } =
            ws.view_act(entry, &|_| true, &button.reference, &ViewAct::Click)?
        else {
            return Err("not clickable".into());
        };
        ws.dispatch(&owner, &action);
        ws.flush();
        Ok(())
    };
    click(&mut ws, "Review before sending")?;
    let sent = ws.take_outbox();
    let [(to, owner, review)] = sent.as_slice() else {
        return Err(format!("{sent:?}").into());
    };
    assert_eq!(to, "moltis");
    assert_eq!(
        moltis_desktop_chat::data_conv::data_to_json(review),
        json!({"knowledge_review":true})
    );
    ws.send("provider:moltis", owner, json_to_data(&json!({"reply":"knowledge-review","server":"Remote","model":"ollama::qwen3:32b","model_label":"Qwen 3 32B","generation":4,"epoch":2,"key":"once"})));
    ws.flush();
    assert!(ws.take_outbox().is_empty());
    let review_view = ws.view_tree(entry, &|_| true, &|_, _| None)?.lines();
    assert!(review_view.contains("Remote (Qwen 3 32B)"), "{review_view}");
    click(&mut ws, "Send")?;
    let sent = ws.take_outbox();
    let [(_, owner, prompt)] = sent.as_slice() else {
        return Err(format!("{sent:?}").into());
    };
    let prompt = moltis_desktop_chat::data_conv::data_to_json(prompt);
    assert_eq!(prompt["generation"], 4);
    assert_eq!(prompt["model"], "ollama::qwen3:32b");
    assert!(
        prompt["knowledge_prompt"]
            .as_str()
            .is_some_and(|text| text.contains("Private content") && text.contains("Why?"))
    );
    ws.send(
        "provider:moltis",
        owner,
        json_to_data(&json!({"reply":"once","ok":true,"data":{"text":"Answer [1]"}})),
    );
    ws.flush();
    assert!(
        ws.view_tree(entry, &|_| true, &|_, _| None)?
            .lines()
            .contains("Answer [1]")
    );
    // Stop waiting cancels an in-flight prompt.
    click(&mut ws, "Review before sending")?;
    let second = ws.take_outbox();
    let [(_, owner, _)] = second.as_slice() else {
        return Err("missing second review request".into());
    };
    let owner = owner.clone();
    ws.send("provider:moltis", &owner, json_to_data(&json!({"reply":"knowledge-review","server":"Remote","model":"ollama::qwen3:32b","model_label":"Qwen 3 32B","generation":4,"epoch":2,"key":"second"})));
    ws.flush();
    click(&mut ws, "Send")?;
    ws.take_outbox();
    click(&mut ws, "Stop waiting")?;
    let cancelled = ws.take_outbox();
    assert!(
        cancelled.iter().any(|(to, _, msg)| to == "moltis"
            && moltis_desktop_chat::data_conv::data_to_json(msg)["knowledge_cancel"] == "second"),
        "{cancelled:?}"
    );
    assert!(ws.problems().is_empty(), "{:?}", ws.problems());
    Ok(())
}

#[test]
fn knowledge_vault_is_reachable_without_a_gateway_connection()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let entries = knowledge::install(Moonframe::new("test-offline-library")).entry_handle();
    assert!(entries.set_files_dir(dir.path()).is_empty());
    let mut ws = desktop_with_entries(Some(&entries))?;
    let entry = moonbase::ENTRY_NAME;
    ws.set_host(
        entry,
        json_to_data(&json!({"available":true,"vault":{"name":"Knowledge"},"counts":{"all":1}})),
    );

    for phase in ["local_not_running", "needs_login", "onboarding"] {
        ws.set_host(
            "moltis",
            json_to_data(&json!({
                "connected": false,
                "allows_local": true,
                "active_server": {"id": "local", "name": "This Mac", "is_local": true},
                "phase": {"kind": phase, "can_install": true, "starting": false}
            })),
        );
        ws.flush();
        let shell_tree = ws.view_tree("shell", &|_| true, &|_, _| None)?;
        assert!(
            shell_tree.owners.contains("palette"),
            "palette missing during {phase}: {:?}",
            shell_tree.owners
        );
        let open = shell_tree
            .nodes
            .iter()
            .find(|node| node.name == "Knowledge" && !node.disabled)
            .ok_or_else(|| {
                format!(
                    "Knowledge link missing during {phase}: {}",
                    shell_tree.lines()
                )
            })?;
        let Acting::Send { owner, action } =
            ws.view_act("shell", &|_| true, &open.reference, &ViewAct::Click)?
        else {
            return Err(format!("Knowledge not clickable during {phase}").into());
        };
        ws.dispatch(&owner, &action);
        ws.flush();
        let open_tree = ws.view_tree("shell", &|_| true, &|_, _| None)?;
        assert!(
            open_tree.owners.contains(entry),
            "Knowledge view not mounted during {phase}: {:?}",
            open_tree.owners
        );
        assert!(
            open_tree.lines().contains("Personal vault"),
            "{}",
            open_tree.lines()
        );
        let back = open_tree
            .nodes
            .iter()
            .find(|node| node.name == "Back" && !node.disabled)
            .ok_or_else(|| format!("Back button missing during {phase}: {}", open_tree.lines()))?;
        let Acting::Send { owner, action } =
            ws.view_act("shell", &|_| true, &back.reference, &ViewAct::Click)?
        else {
            return Err(format!("Back not clickable during {phase}").into());
        };
        ws.dispatch(&owner, &action);
        ws.flush();
        assert!(
            !ws.view_tree("shell", &|_| true, &|_, _| None)?
                .owners
                .contains(entry),
            "Knowledge stayed open after Back during {phase}"
        );
    }
    assert!(ws.problems().is_empty(), "{:?}", ws.problems());
    Ok(())
}

#[cfg(feature = "capture")]
#[test]
fn knowledge_library_renders_headlessly() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let entries = knowledge::install(Moonframe::new("test-library")).entry_handle();
    assert!(entries.set_files_dir(dir.path()).is_empty());
    let snapshot = entries.snapshot();
    // The headless host has no native providers. Keep it from replacing the
    // fixture with the result of trying to launch one in this temporary copy.
    std::fs::remove_file(
        snapshot[moonbase::ENTRY_NAME]
            .provider_dir()
            .join("provider.toml"),
    )?;
    let path = "notes/Rebuilding the search index.md";
    let options = moonframe::CheckOptions {
        name: Some(moonbase::ENTRY_NAME.into()),
        app: vec![json_to_data(
            &json!({"moonbase:app":{"available":true,"vault":{"name":"Knowledge"},"counts":{"all":3}}}),
        )],
        messages: vec![
            json_to_data(&json!({"view":"list","data":{"total":3,"rows":[
                {"path":path,"title":"Rebuilding the search index","excerpt":"Keep search available during a rebuild."},
                {"path":"notes/Hybrid search.md","title":"Hybrid search","excerpt":"Combine keyword and semantic search."},
                {"path":"notes/Local-first memory.md","title":"Local-first memory","excerpt":"Markdown is the source of truth."}
            ]}})),
            json_to_data(
                &json!({"view":"note","data":{"path":path,"title":"Rebuilding the search index","exists":true,"info":{"props":{"tags":["search","architecture"],"format":"summary","created":"2026-12-17"}},"text":"---\ntags: [search, architecture]\nmoltis_source_id: abc123\n---\n\nKeep search available by building a replacement index alongside the active one. The Markdown files stay untouched.\n\n## Rebuild steps\n\n1. Snapshot the vault and track changes.\n2. Build the new index and replay edits.\n3. Test known queries, then switch indexes atomically.\n\nKeep the old index until the new one passes a health check."}}),
            ),
            json_to_data(
                &json!({"view":"context","data":{"backlinks":[{"title":"Local-first memory","path":"notes/Local-first memory.md","context":"The index can be rebuilt from the vault."}]}}),
            ),
        ],
        ..Default::default()
    };
    let rendered = moonframe::render_entry(
        &snapshot[moonbase::ENTRY_NAME].path,
        &moonframe::RootPolicy::default(),
        &options,
        (1160., 740.),
    )
    .map_err(anyhow::Error::msg)?;
    let view = rendered
        .snapshot
        .ok_or_else(|| anyhow::anyhow!("missing snapshot"))?;
    assert!(
        view.error.is_none() && format!("{:?}", view.tree).contains("Ask Moltis"),
        "{:?}",
        view.tree
    );
    assert!(rendered.png.starts_with(b"\x89PNG"));
    if let Some(file) = std::env::var_os("MOLTIS_KNOWLEDGE_CAPTURE") {
        std::fs::write(file, rendered.png)?;
    }
    Ok(())
}

#[test]
fn knowledge_native_provider_creates_unique_local_files() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let vault = dir.path().join("Knowledge");
    let mut settings = serde_json::to_value(knowledge::provider_settings()?)?;
    settings["vault"] = json!(vault);
    settings["index"] = json!(dir.path().join("index.db"));
    let host = Handle::new(
        moonbase::ENTRY_NAME,
        dir.path(),
        json_to_data(&settings),
        Arc::new(|_| {}),
    );
    let mut provider = moonbase::NotesProvider::new(None);
    provider.start(&host).map_err(anyhow::Error::msg)?;
    provider.receive(
        &host,
        "sidebar",
        json_to_data(&json!({
            "id":"denied", "create":{"path":"notes/Design.md","text":"unauthorized"}
        })),
    );
    assert!(!vault.join("notes/Design.md").exists());
    for body in ["original", "new"] {
        provider.receive(&host,"chat",json_to_data(&json!({"id":"save", "create":{"path":"notes/Design.md","text":body,"unique":true}})));
    }
    assert!(std::fs::read_to_string(vault.join("notes/Design.md"))?.ends_with("\noriginal"));
    assert!(std::fs::read_to_string(vault.join("notes/Design 2.md"))?.ends_with("\nnew"));
    Ok(())
}
