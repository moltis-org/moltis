//! Construct a turn from the two native attachment formats. No client field
//! can select a different destination, override tools or steer another run.
use {
    base64::{Engine, engine::general_purpose::STANDARD},
    moltis_gateway::state::GatewayState,
    serde_json::{Value, json},
};

fn text(value: &Value) -> bool {
    value
        .as_str()
        .is_some_and(|s| !s.trim_start().starts_with('/'))
}

fn block(value: &Value) -> bool {
    if !value.as_object().is_some_and(|obj| obj.len() == 2) {
        return false;
    }
    match value["type"].as_str() {
        Some("text") => text(&value["text"]),
        Some("image_url") => {
            let image = &value["image_url"];
            image.as_object().is_some_and(|obj| obj.len() == 1)
                && image["url"]
                    .as_str()
                    .and_then(|url| url.split_once(";base64,"))
                    .is_some_and(|(mime, bytes)| {
                        matches!(
                            mime,
                            "data:image/png"
                                | "data:image/jpeg"
                                | "data:image/gif"
                                | "data:image/webp"
                                | "data:image/heic"
                                | "data:image/heif"
                        ) && !bytes.is_empty()
                            && STANDARD.decode(bytes).is_ok()
                    })
        },
        _ => false,
    }
}

pub(crate) async fn prepare(
    state: &GatewayState,
    key: &str,
    conn: &str,
    mut params: Value,
) -> Option<Value> {
    let fields = params.as_object()?;
    if !fields.keys().all(|name| {
        matches!(
            name.as_str(),
            "text" | "sessionKey" | "content" | "_document_files"
        )
    }) || fields.get("text").is_some_and(|s| !text(s))
        || fields.get("content").is_some_and(|v| {
            !v.as_array()
                .is_some_and(|parts| !parts.is_empty() && parts.iter().all(block))
        })
        || fields.len() < 2
    {
        return None;
    }
    if let Some(files) = fields.get("_document_files") {
        let [file] = files.as_array()?.as_slice() else {
            return None;
        };
        let name = file["stored_filename"].as_str()?;
        if file.as_object()?.len() != 4
            || file["display_name"]
                .as_str()?
                .contains(['/', '\\', '\n', '\r'])
            || file["mime_type"].as_str()?.contains(['\n', '\r'])
        {
            return None;
        }
        let mime = file["mime_type"].as_str()?;
        {
            let registry = state.client_registry.read().await;
            let uploads = &registry.relay_operators.get(conn)?.uploads;
            if !uploads
                .iter()
                .any(|(stored, kind)| stored == name && kind == mime)
            {
                return None;
            }
        }
        let store = state.services.session_store.as_ref()?;
        let path = store.media_path_for(key, name).ok()?;
        let metadata = tokio::fs::symlink_metadata(path).await.ok()?;
        if !metadata.is_file() || metadata.len() != file["size_bytes"].as_u64()? {
            return None;
        }
    }
    // Same ceiling as moltis-chat's apply_untrusted_request_context. It must
    // already be present when the live service selects tools and queues work.
    params["_conn_id"] = json!(conn);
    params["_session_key"] = json!(key);
    params["_tool_audience"] = json!("public");
    params["_tool_policy"] = json!({"deny": ["*"]});
    params["_private_context"] = json!(false);
    Some(params)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use {
        moltis_gateway::{
            auth::{AuthMode, ResolvedAuth},
            services::GatewayServices,
            state::GatewayState,
        },
        moltis_tools::policy::ToolPolicy,
        serde_json::json,
    };

    #[tokio::test]
    async fn native_turn_has_no_private_context_or_authorized_tools() {
        let state = GatewayState::new(
            ResolvedAuth {
                mode: AuthMode::Token,
                token: None,
                password: None,
            },
            GatewayServices::noop(),
        );
        let params = crate::relay::turn::prepare(
            &state,
            "main",
            "actual",
            json!({"sessionKey":"main","text":"hello"}),
        )
        .await
        .unwrap();
        assert_eq!(params["_conn_id"], "actual");
        assert_eq!(params["_session_key"], "main");
        assert_eq!(params["_private_context"], false);
        assert_eq!(params["_tool_audience"], "public");
        let policy: ToolPolicy = serde_json::from_value(params["_tool_policy"].clone()).unwrap();
        for tool in ["exec", "node.invoke", "ssh", "web_fetch", "custom-overlay"] {
            assert!(!policy.is_allowed(tool));
        }
    }
}
