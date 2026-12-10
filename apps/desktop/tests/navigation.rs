use {
    moonframe::moonframe_core::{
        AppLayer, Command, Data, Request, Roots, WindowRequest, Workspace,
    },
    std::{path::Path, process::Command as Process},
};

#[test]
fn management_pages_share_a_window_while_chat_stays_mounted()
-> Result<(), Box<dyn std::error::Error>> {
    // Use the same toolbox the executable resolved for this checkout.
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
    let mut workspace = Workspace::open(roots, false);
    workspace.take_requests();

    let main_view = |workspace: &Workspace| workspace.view_tree("shell", &|_| true, &|_, _| None);
    let initial = main_view(&workspace)?;
    assert!(initial.owners.contains("chat") && initial.owners.contains("sidebar"));
    assert!(initial.nodes.iter().any(|node| node.name == "Settings"));

    for page in [
        "settings",
        "servers",
        "agents",
        "projects",
        "skills",
        "mcp",
        "channels",
        "providers",
        "crons",
        "connectors",
        "webhooks",
        "hooks",
        "monitoring",
        "logs",
        "audit",
        "nodes",
    ] {
        let message = Data::map([("page", page.into())]);
        workspace.send("sidebar", "shell", message.clone());
        assert!(
            workspace
                .take_requests()
                .iter()
                .any(|(_, request)| matches!(
                    request, Request::Window(WindowRequest::Open { name, send: Some(sent), .. })
                        if name == "settings-window" && *sent == message
                ))
        );
        let settings = workspace.view_tree("settings-window", &|_| true, &|_, _| None)?;
        assert!(
            settings.owners.contains(page),
            "{page} missing from Settings"
        );
        assert_eq!(main_view(&workspace)?, initial);
    }
    workspace.send("servers", "shell", Data::map([("page", "chat".into())]));
    assert!(
        workspace
            .take_requests()
            .contains(&("shell".into(), Request::Command(Command::Activate)))
    );
    Ok(())
}
