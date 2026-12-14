use {
    moonframe::moonframe_core::{
        AppLayer, Data, Platform, Roots, Titlebar, WindowState, Workspace,
    },
    std::{path::Path, process::Command as Process},
};

fn desktop() -> Result<Workspace, Box<dyn std::error::Error>> {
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
    let mut workspace = Workspace::open_with_capabilities(
        roots,
        false,
        None,
        [("messaging".to_owned(), true)].into(),
    );
    workspace.take_requests();
    Ok(workspace)
}

fn connected_host_epoch(data_epoch: i64) -> Data {
    Data::map([
        ("generation", Data::Integer(1)),
        ("data_epoch", Data::Integer(data_epoch)),
        ("connected", true.into()),
        ("allows_local", true.into()),
        ("daemon_version", "0.1.0".into()),
        ("phase", Data::map([("kind", "connected".into())])),
        (
            "active_server",
            Data::map([
                ("id", "local".into()),
                ("name", "This Mac".into()),
                ("address", "http://127.0.0.1:18789".into()),
                ("is_local", true.into()),
                ("kind", "direct".into()),
            ]),
        ),
        (
            "models",
            Data::List(vec![
                Data::map([("id", "claude-sonnet".into())]),
                Data::map([("id", "gpt-5".into())]),
            ]),
        ),
        (
            "sessions",
            Data::List(vec![Data::map([("key", "main".into())])]),
        ),
    ])
}

fn connected_host() -> Data {
    connected_host_epoch(1)
}

#[test]
fn settings_left_pane_deep_search_jumps_to_pages_subsections_and_tabs()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    ws.set_host("moltis", connected_host());
    ws.set_mod_window("settings-window", Some(WindowState::default()));

    // Initial view shows live badges and All/Active filter strip.
    let initial = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(initial.contains("Search settings"), "{initial}");
    assert!(
        initial.contains("All") && initial.contains("Active"),
        "{initial}"
    );
    assert!(initial.contains("Local"), "{initial}");
    assert!(initial.contains("2 on"), "{initial}");

    // Deep search for "tailscale" finds Remote Access & Sheprd Relay and jumps directly to it.
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([
            ("msg", "search-query".into()),
            ("value", "tailscale".into()),
        ]),
    );
    let hits = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(hits.contains("Remote Access & Sheprd Relay"), "{hits}");
    ws.send("settings-window", "settings-window", "search-open".into());
    let remote = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(
        remote.contains("Sheprd Relay") && remote.contains("Tailscale"),
        "{remote}"
    );

    // Search for "sandbox containers" opens Nodes on the real `containers` tab.
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([
            ("msg", "search-query".into()),
            ("value", "sandbox containers".into()),
        ]),
    );
    ws.send("settings-window", "settings-window", "search-open".into());
    let containers = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(
        containers.contains("No active sandbox containers")
            && containers.contains("Restart Sandbox Daemon"),
        "{containers}"
    );

    // Search for "sandbox images" opens Nodes on the real `images` tab.
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([
            ("msg", "search-query".into()),
            ("value", "sandbox images".into()),
        ]),
    );
    ws.send("settings-window", "settings-window", "search-open".into());
    let images = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(
        images.contains("No cached sandbox images found"),
        "{images}"
    );

    // Search for "local models" switches AI Providers to the `local` tab via `navigate_tab`.
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([
            ("msg", "search-query".into()),
            ("value", "local models".into()),
        ]),
    );
    ws.send("settings-window", "settings-window", "search-open".into());
    let local_models = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(
        local_models.contains("Search HuggingFace GGUF Models"),
        "{local_models}"
    );

    // Search for "model catalog" switches AI Providers to the `models` tab.
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([
            ("msg", "search-query".into()),
            ("value", "model catalog".into()),
        ]),
    );
    ws.send("settings-window", "settings-window", "search-open".into());
    let model_catalog = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(model_catalog.contains("Filter Catalog"), "{model_catalog}");

    // Search for "toml" jumps straight into raw moltis.toml config editor.
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([("msg", "search-query".into()), ("value", "toml".into())]),
    );
    ws.send("settings-window", "settings-window", "search-open".into());
    let cfg = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(cfg.contains("Configuration (moltis.toml)"), "{cfg}");

    // Escape / clear-search restores the normal grouped sidebar.
    ws.send("settings-window", "settings-window", "clear-search".into());
    let cleared = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(cleared.contains("Network Audit"), "{cleared}");

    Ok(())
}

#[test]
fn settings_history_tracks_subsections_and_tabs_and_active_filter_uses_real_state()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    ws.set_host("moltis", connected_host());
    ws.set_mod_window("settings-window", Some(WindowState::default()));

    // Open Remote Access through search, then click Profile inside General,
    // navigate to Network Audit, then press Back: must land on Profile (not Remote Access).
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([
            ("msg", "search-query".into()),
            ("value", "tailscale".into()),
        ]),
    );
    ws.send("settings-window", "settings-window", "search-open".into());
    ws.send("settings-window", "settings-window", "clear-search".into());
    ws.send(
        "settings",
        "settings",
        Data::map([("section", "profile".into()), ("sync", true.into())]),
    );
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([("page", "audit".into())]),
    );
    ws.send("settings-window", "settings-window", "nav-back".into());
    let back_to_profile = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(
        back_to_profile.contains("Appearance & Native Style")
            && !back_to_profile.contains("Tunnels & Mesh Networks"),
        "{back_to_profile}"
    );

    // Tab history: switch AI Providers to `local`, leave to `audit`, go Back -> still on `local`.
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([("page", "providers".into()), ("tab", "local".into())]),
    );
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([("page", "audit".into())]),
    );
    ws.send("settings-window", "settings-window", "nav-back".into());
    let back_to_local = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(
        back_to_local.contains("Search HuggingFace GGUF Models"),
        "{back_to_local}"
    );

    // Clicking Active probes live daemon state rather than hardcoding features inactive.
    ws.take_outbox();
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([("set_filter", "active".into())]),
    );
    let probes = ws.take_outbox();
    let probe_seq = probes
        .iter()
        .find_map(|(_, from, msg)| {
            if from == "settings-window"
                && msg.get("rpc").and_then(Data::as_str) == Some("channels.status")
            {
                msg.get("id")
                    .and_then(|id| id.get("seq"))
                    .and_then(Data::as_i64)
            } else {
                None
            }
        })
        .ok_or("expected channels.status probe with seq")?;

    // Reply with 1 active channel and 0 webhooks: Channels stays visible with "1 on", Webhooks hides.
    ws.send(
        "provider:moltis",
        "settings-window",
        Data::map([
            (
                "reply",
                Data::map([
                    ("probe", "channels".into()),
                    ("generation", Data::Integer(1)),
                    ("data_epoch", Data::Integer(1)),
                    ("seq", Data::Integer(probe_seq)),
                ]),
            ),
            ("ok", true.into()),
            (
                "data",
                Data::map([(
                    "channels",
                    Data::List(vec![Data::map([("type", "telegram".into())])]),
                )]),
            ),
        ]),
    );
    ws.send(
        "provider:moltis",
        "settings-window",
        Data::map([
            (
                "reply",
                Data::map([
                    ("probe", "webhooks".into()),
                    ("generation", Data::Integer(1)),
                    ("data_epoch", Data::Integer(1)),
                    ("seq", Data::Integer(probe_seq)),
                ]),
            ),
            ("ok", true.into()),
            ("data", Data::map([("webhooks", Data::List(vec![]))])),
        ]),
    );
    let active_only = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(active_only.contains("Channels 1 on"), "{active_only}");
    assert!(!active_only.contains("Webhooks"), "{active_only}");

    // When a management page reloads after a mutation (e.g. a webhook is enabled),
    // it reports fresh page_status so Active reflects the change immediately.
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([("page", "webhooks".into())]),
    );
    ws.send(
        "provider:moltis",
        "webhooks",
        Data::map([
            ("reply", "wh-list".into()),
            ("ok", true.into()),
            (
                "data",
                Data::map([(
                    "webhooks",
                    Data::List(vec![Data::map([
                        ("id", "wh-1".into()),
                        ("name", "Deploy".into()),
                        ("enabled", true.into()),
                    ])]),
                )]),
            ),
        ]),
    );
    let after_mutation = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(after_mutation.contains("Webhooks 1 on"), "{after_mutation}");

    // Reconnecting to the same server bumps data_epoch (same generation):
    // cached counts reset, a fresh probe batch runs with a higher seq, and
    // replies from the earlier probe check are rejected.
    ws.take_outbox();
    ws.set_host("moltis", connected_host_epoch(2));
    let reprobes = ws.take_outbox();
    let reprobe_seq = reprobes
        .iter()
        .find_map(|(_, from, msg)| {
            if from == "settings-window"
                && msg.get("rpc").and_then(Data::as_str) == Some("channels.status")
            {
                msg.get("id")
                    .and_then(|id| id.get("seq"))
                    .and_then(Data::as_i64)
            } else {
                None
            }
        })
        .ok_or("expected channels.status re-probe on data_epoch change")?;
    assert!(reprobe_seq > probe_seq, "{reprobe_seq} <= {probe_seq}");

    // Stale reply from old epoch/seq must be ignored.
    ws.send(
        "provider:moltis",
        "settings-window",
        Data::map([
            (
                "reply",
                Data::map([
                    ("probe", "channels".into()),
                    ("generation", Data::Integer(1)),
                    ("data_epoch", Data::Integer(1)),
                    ("seq", Data::Integer(probe_seq)),
                ]),
            ),
            ("ok", true.into()),
            (
                "data",
                Data::map([(
                    "channels",
                    Data::List(vec![
                        Data::map([("type", "telegram".into())]),
                        Data::map([("type", "discord".into())]),
                    ]),
                )]),
            ),
        ]),
    );
    let after_stale = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(!after_stale.contains("Channels 2 on"), "{after_stale}");

    // Fresh reply for data_epoch=2 / reprobe_seq updates cleanly.
    ws.send(
        "provider:moltis",
        "settings-window",
        Data::map([
            (
                "reply",
                Data::map([
                    ("probe", "channels".into()),
                    ("generation", Data::Integer(1)),
                    ("data_epoch", Data::Integer(2)),
                    ("seq", Data::Integer(reprobe_seq)),
                ]),
            ),
            ("ok", true.into()),
            ("data", Data::map([("channels", Data::List(vec![]))])),
        ]),
    );
    let after_reprobe = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(!after_reprobe.contains("Channels"), "{after_reprobe}");

    Ok(())
}

#[test]
fn settings_adapts_to_macos_windows_and_linux_and_renders_all_pages()
-> Result<(), Box<dyn std::error::Error>> {
    let mut ws = desktop()?;
    ws.set_host("moltis", connected_host());

    for (platform, titlebar, expect_window_controls) in [
        (Platform::Macos, Titlebar::Hidden, false),
        (Platform::Windows, Titlebar::Hidden, true),
        (Platform::Linux, Titlebar::Hidden, true),
        (Platform::Linux, Titlebar::System, false),
    ] {
        ws.set_mod_window(
            "settings-window",
            Some(WindowState {
                platform,
                titlebar,
                ..WindowState::default()
            }),
        );
        let tree = ws
            .view_tree("settings-window", &|_| true, &|_, _| None)?
            .lines();
        assert_eq!(
            tree.contains("Minimize"),
            expect_window_controls,
            "platform={platform:?} titlebar={titlebar:?}\n{tree}"
        );
    }

    // Preview override propagates OS style into both window chrome and mounted page cards.
    ws.set_mod_window(
        "settings-window",
        Some(WindowState {
            platform: Platform::Macos,
            titlebar: Titlebar::Hidden,
            ..WindowState::default()
        }),
    );
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([("set_skin", "windows".into())]),
    );
    let preview = ws
        .view_tree("settings-window", &|_| true, &|_, _| None)?
        .lines();
    assert!(preview.contains("button \"Windows\" selected"), "{preview}");
    assert!(preview.contains("Minimize"), "{preview}");
    assert!(
        preview.contains("Core") && preview.contains("Workspace"),
        "{preview}"
    );
    let settings_state = ws
        .slot("settings")
        .and_then(|slot| slot.state())
        .ok_or("missing settings state")??;
    assert_eq!(
        settings_state.get("skin_override").and_then(Data::as_str),
        Some("windows")
    );
    ws.send(
        "settings-window",
        "settings-window",
        Data::map([("set_skin", "auto".into())]),
    );

    // Every settings page mounts and renders cleanly.
    for page in [
        "settings",
        "servers",
        "providers",
        "agents",
        "projects",
        "skills",
        "mcp",
        "channels",
        "connectors",
        "crons",
        "webhooks",
        "hooks",
        "monitoring",
        "logs",
        "audit",
        "nodes",
    ] {
        ws.send(
            "settings-window",
            "settings-window",
            Data::map([("page", page.into())]),
        );
        let tree = ws.view_tree("settings-window", &|_| true, &|_, _| None)?;
        assert!(
            tree.owners.contains(page),
            "expected page {page} in owners {:?}",
            tree.owners
        );
    }

    Ok(())
}
