use moonframe::moonframe_core::{Acting, Data, Input, Node, ViewAct, Workspace};

pub fn channel_action(
    workspace: &Workspace,
    label: &str,
) -> Result<Acting, Box<dyn std::error::Error>> {
    let tree = workspace.view_tree("channels", &|_| true, &|_, _| None)?;
    let button = tree
        .nodes
        .iter()
        .find(|node| node.role == "button" && node.name == label)
        .ok_or_else(|| format!("missing channel button {label}"))?;
    Ok(workspace.view_act("channels", &|_| true, &button.reference, &ViewAct::Click)?)
}

fn masked_editor(node: &Node, change: &Data) -> bool {
    match node {
        Node::Stack(stack) => stack
            .children
            .iter()
            .any(|child| masked_editor(child, change)),
        Node::Input(input) => {
            input.change.as_ref() == Some(change)
                && input.secret
                && input.id.is_none()
                && input.value.as_deref().is_none_or(str::is_empty)
        },
        _ => false,
    }
}

/// Exercise the rendered editor and the same message builder as the native host.
pub fn private_change(workspace: &Workspace, field: &str, value: &str) -> Result<Data, String> {
    let tree = workspace.view_tree("channels", &|_| true, &|_, _| None)?;
    for node in tree.nodes.iter().filter(|node| node.role == "textbox") {
        let Acting::Fill {
            id,
            change: Some(change),
            text,
            ..
        } = workspace.view_act(
            "channels",
            &|_| true,
            &node.reference,
            &ViewAct::Fill(value.to_owned()),
        )?
        else {
            continue;
        };
        if change.get("field").and_then(Data::as_str) == Some(field) {
            assert!(id.is_none(), "private field has a live inspection ID");
            assert!(
                workspace
                    .slot("channels")
                    .and_then(|slot| slot.view())
                    .is_some_and(|view| masked_editor(view, &change)),
                "unmasked {field}"
            );
            return Ok(Input::message_at(&change, &text, text.len()));
        }
    }
    Err(format!("missing private editor for {field}"))
}
