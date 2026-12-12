//! Construct a turn from the two native attachment formats. No client field
//! can select a different destination, override tools or steer another run.
use {
    base64::{Engine, engine::general_purpose::STANDARD},
    moltis_gateway::state::GatewayState,
    serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned},
    serde_json::{Value, json},
};

// Serde also accepts positional arrays for structs. Native requests must use
// named fields, including inside content blocks and attachments.
#[derive(Serialize)]
#[serde(transparent)]
struct Object<T>(T);

impl<'de, T: DeserializeOwned> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        let fields = serde_json::Map::deserialize(input)?;
        T::deserialize(Value::Object(fields))
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

// A field may be omitted, but an explicit null is not a native payload.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Turn {
    #[serde(rename = "sessionKey")]
    session_key: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    text: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    content: Option<Vec<Object<Block>>>,
    #[serde(
        rename = "_document_files",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    documents: Option<[Object<Document>; 1]>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Block {
    Text { text: String },
    ImageUrl { image_url: Object<Image> },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Image {
    url: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    display_name: String,
    stored_filename: String,
    mime_type: String,
    size_bytes: u64,
}

fn allowed_text(text: &str) -> bool {
    !text.trim_start().starts_with('/')
}

impl Block {
    fn allowed(&self) -> bool {
        match self {
            Self::Text { text } => allowed_text(text),
            Self::ImageUrl {
                image_url: Object(image),
            } => image
                .url
                .split_once(";base64,")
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
                }),
        }
    }
}

impl Turn {
    fn parse(key: &str, params: Value) -> Option<Self> {
        let Object(turn) = serde_json::from_value::<Object<Self>>(params).ok()?;
        if turn.session_key != key
            || (turn.text.is_none() && turn.content.is_none() && turn.documents.is_none())
            || !turn.text.as_deref().is_none_or(allowed_text)
            || turn.content.as_ref().is_some_and(|blocks| {
                blocks.is_empty() || !blocks.iter().all(|Object(block)| block.allowed())
            })
            || turn.documents.as_ref().is_some_and(|[Object(file)]| {
                file.display_name.contains(['/', '\\', '\n', '\r'])
                    || file.mime_type.contains(['\n', '\r'])
            })
        {
            return None;
        }
        Some(turn)
    }
}

pub(crate) async fn prepare(
    state: &GatewayState,
    key: &str,
    conn: &str,
    params: Value,
) -> Option<Value> {
    let turn = Turn::parse(key, params)?;
    if let Some([Object(file)]) = &turn.documents {
        {
            let registry = state.client_registry.read().await;
            let uploads = &registry.relay_operators.get(conn)?.uploads;
            if !uploads
                .iter()
                .any(|(stored, kind)| stored == &file.stored_filename && kind == &file.mime_type)
            {
                return None;
            }
        }
        let store = state.services.session_store.as_ref()?;
        let path = store.media_path_for(key, &file.stored_filename).ok()?;
        let metadata = tokio::fs::symlink_metadata(path).await.ok()?;
        if !metadata.is_file() || metadata.len() != file.size_bytes {
            return None;
        }
    }
    let mut params = serde_json::to_value(turn).ok()?;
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

    #[test]
    fn native_turn_preserves_only_strict_native_payloads() {
        let file = json!({"display_name":"a.txt","stored_filename":"stored.txt","mime_type":"text/plain","size_bytes":5});
        let text = json!({"type":"text","text":"look"});
        let url = "data:image/png;base64,iVBORw==";
        let image = json!({"type":"image_url","image_url":{"url":url}});
        for valid in [
            json!({"sessionKey":"main","text":"hello"}),
            json!({"sessionKey":"main","content":[text,image]}),
            json!({"sessionKey":"main","content":[text],"_document_files":[file]}),
            json!({"sessionKey":"main","text":"read","_document_files":[file]}),
        ] {
            let turn = crate::relay::turn::Turn::parse("main", valid.clone()).unwrap();
            assert_eq!(serde_json::to_value(turn).unwrap(), valid);
        }

        let mut extra = file.clone();
        extra["path"] = json!("unexpected");
        let mut wrong_size = file.clone();
        wrong_size["size_bytes"] = json!("5");
        for invalid in [
            json!({"sessionKey":"main"}),
            json!({"sessionKey":"other","text":"hello"}),
            json!({"sessionKey":"main","text":"hello","_private_context":true}),
            json!({"sessionKey":"main","text":null,"content":[text]}),
            json!({"sessionKey":"main","text":"hello","content":null}),
            json!({"sessionKey":"main","text":"hello","_document_files":null}),
            json!({"sessionKey":"main","text":" /command"}),
            json!({"sessionKey":"main","content":[]}),
            json!({"sessionKey":"main","content":[{"type":"text","text":" /command"}]}),
            json!({"sessionKey":"main","content":[{"type":"text","text":"ok","extra":true}]}),
            json!({"sessionKey":"main","content":[{"type":"image_url","image_url":{"url":url,"extra":true}}]}),
            json!({"sessionKey":"main","content":[{"type":"image_url","image_url":[url]}]}),
            json!({"sessionKey":"main","content":[{"type":"tool","text":"no"}]}),
            json!({"sessionKey":"main","_document_files":[file,file]}),
            json!({"sessionKey":"main","_document_files":[extra]}),
            json!({"sessionKey":"main","_document_files":[wrong_size]}),
            json!({"sessionKey":"main","_document_files":[["a.txt","stored.txt","text/plain",5]]}),
        ] {
            assert!(crate::relay::turn::Turn::parse("main", invalid).is_none());
        }
    }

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
