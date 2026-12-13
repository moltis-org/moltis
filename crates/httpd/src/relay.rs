//! A relay credential shares the normal verifier, never the generic operator
//! surface. Classify it by the verified database row before routing requests.

#[cfg(feature = "graphql")]
pub(crate) mod graphql;
pub(crate) mod socket;
mod turn;

use {
    axum::{
        extract::{MatchedPath, Request, State},
        http::{Method, StatusCode, header},
        middleware::Next,
        response::{IntoResponse, Response},
    },
    moltis_gateway::{
        pairing::relay::{RelayAccess, RelayCredential, RelayLease},
        state::GatewayState,
    },
    moltis_protocol::{ErrorShape, ResponseFrame, error_codes},
    moltis_sessions::metadata::SessionEntry,
    serde::Serialize,
    serde_json::{Value, json},
};

use crate::{auth_middleware::bearer_token, server::AppState};

#[derive(Clone, Copy)]
pub struct Operator {
    pub(crate) key_id: i64,
    pub(crate) access: RelayAccess,
}

pub(crate) async fn guard(
    State(app): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let state = &app.gateway;
    let (Some(key), Some(store)) = (bearer_token(request.headers()), &state.credential_store)
    else {
        return next.run(request).await;
    };
    let verified = match store.verify_api_key(key).await {
        Ok(Some(verified)) => verified,
        // A grant may become active between this check and downstream
        // authentication. Never retry an unclassified Moltis bearer there.
        Ok(None) if key.starts_with("mk_") => return StatusCode::UNAUTHORIZED.into_response(),
        Ok(None) => return next.run(request).await,
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let lease = match RelayLease::classify(
        state.pairing_store.as_deref(),
        Some(store),
        RelayCredential::Operator(verified.key_id),
    )
    .await
    {
        Ok(Some(lease)) => lease,
        Ok(None) => return next.run(request).await,
        Err(_) => return StatusCode::UNAUTHORIZED.into_response(),
    };
    let Some(access) = RelayAccess::from_scopes(&verified.scopes) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    // Never combine the grant with a cookie or a loopback authentication fallback.
    if store.is_auth_disabled()
        || !store.is_setup_complete()
        || request.headers().contains_key(header::COOKIE)
        || request
            .headers()
            .get_all(header::AUTHORIZATION)
            .iter()
            .count()
            != 1
        || request.uri().query().is_some()
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let path = request
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str);
    match (request.method(), path) {
        (&Method::GET, Some("/ws" | "/ws/chat"))
        | (&Method::POST, Some("/api/rpc" | "/api/sessions/{session_key}/upload")) => {},
        #[cfg(feature = "graphql")]
        (&Method::POST, Some("/graphql")) => {},
        _ => return StatusCode::FORBIDDEN.into_response(),
    }
    request.extensions_mut().insert(Operator {
        key_id: lease.api_key_id(),
        access,
    });
    next.run(request).await
}

fn denied(id: &str) -> ResponseFrame {
    ResponseFrame::err(
        id,
        ErrorShape::new(error_codes::FORBIDDEN, "operation outside relay grant"),
    )
}

pub(crate) async fn rpc(
    state: &GatewayState,
    method: &str,
    id: &str,
    params: &Value,
) -> ResponseFrame {
    if !params.is_null() && !params.as_object().is_some_and(|obj| obj.is_empty()) {
        return denied(id);
    }
    match method {
        "health" => ResponseFrame::ok(id, json!({"ok": true})),
        "sessions.list" => ResponseFrame::ok(id, json!(sessions(state).await)),
        _ => denied(id),
    }
}

// Only ordinary private chats are selectable. In particular, a channel,
// external agent or managed node must never inherit a mobile turn.
fn chat_key(key: &str) -> bool {
    key == "main"
        || uuid::Uuid::try_parse(key).is_ok()
        || key.strip_prefix("session:").is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix.len() <= 128
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

fn eligible(entry: &SessionEntry) -> bool {
    chat_key(&entry.key)
        && entry.channel_binding.is_none()
        && entry.external_agent_kind.is_none()
        && entry.external_session_id.is_none()
        && entry.node_id.is_none()
        && entry.project_id.is_none()
        && entry.parent_session_key.is_none()
}

async fn private_session(state: &GatewayState, key: &str) -> bool {
    let Some(metadata) = &state.services.session_metadata else {
        return false;
    };
    metadata.get(key).await.as_ref().is_some_and(eligible)
}

pub(crate) async fn can_upload(state: &GatewayState, key_id: i64, key: &str) -> bool {
    if !private_session(state, key).await {
        return false;
    }
    let registry = state.client_registry.read().await;
    registry.relay_operators.iter().any(|(conn, selection)| {
        selection.key_id == key_id
            && registry
                .active_sessions
                .get(conn)
                .is_some_and(|active| active == key)
    })
}

pub(crate) async fn record_upload(
    state: &GatewayState,
    key_id: i64,
    key: &str,
    filename: &str,
    mime: &str,
) -> bool {
    if !private_session(state, key).await {
        return false;
    }
    let mut registry = state.client_registry.write().await;
    let registry = &mut *registry;
    let mut recorded = false;
    for (conn, selection) in &mut registry.relay_operators {
        if selection.key_id == key_id
            && registry
                .active_sessions
                .get(conn)
                .is_some_and(|active| active == key)
        {
            if selection.uploads.len() >= 32 {
                selection.uploads.pop_front();
            }
            selection
                .uploads
                .push_back((filename.to_owned(), mime.to_owned()));
            recorded = true;
        }
    }
    recorded
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "graphql", derive(async_graphql::SimpleObject))]
#[cfg_attr(feature = "graphql", graphql(name = "SessionEntry"))]
struct SessionView {
    id: String,
    key: String,
    label: Option<String>,
    model: Option<String>,
    preview: Option<String>,
    created_at: u64,
    updated_at: u64,
    message_count: u32,
    last_seen_message_count: u32,
    archived: bool,
    pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_id: Option<String>,
}

impl From<SessionEntry> for SessionView {
    fn from(entry: SessionEntry) -> Self {
        Self {
            id: entry.id,
            key: entry.key,
            label: entry.label,
            model: entry.model,
            preview: entry.preview,
            created_at: entry.created_at,
            updated_at: entry.updated_at,
            message_count: entry.message_count,
            last_seen_message_count: entry.last_seen_message_count,
            archived: entry.archived,
            pinned: entry.pinned,
            // Project-bound sessions are excluded from relay grants.
            project_id: None,
        }
    }
}

async fn sessions(state: &GatewayState) -> Vec<SessionView> {
    let Some(metadata) = &state.services.session_metadata else {
        return Vec::new();
    };
    metadata
        .list()
        .await
        .into_iter()
        .filter(eligible)
        .map(SessionView::from)
        .collect()
}
