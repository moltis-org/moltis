//! Generic session file upload endpoint.
//!
//! `POST /api/sessions/{session_key}/upload` accepts raw binary data.
//! The `Content-Type` header determines behaviour:
//! - **Audio** (`audio/*`): stored + optionally transcribed (`?transcribe=true`)
//! - **Images** (`image/*`): stored, URL returned
//! - **Other**: stored, URL returned

use {
    axum::{
        Extension, Json,
        body::Bytes,
        extract::{Path, Query, State},
        http::{HeaderMap, StatusCode},
        response::IntoResponse,
    },
    moltis_gateway::auth::AuthIdentity,
    serde::Deserialize,
    tracing::warn,
};

/// Query parameters for the upload endpoint.
#[derive(Debug, Deserialize, Default)]
pub struct UploadQuery {
    /// Request STT transcription for audio uploads.
    #[serde(default)]
    pub transcribe: bool,
    /// Optional STT provider override (e.g. `whisper`, `groq`).
    pub provider: Option<String>,
    /// Optional language hint for transcription.
    pub language: Option<String>,
    /// Optional transcription prompt.
    pub prompt: Option<String>,
}

/// Maximum upload size: 25 MB (also used as the route-level body limit).
pub const MAX_UPLOAD_SIZE: usize = 25 * 1024 * 1024;

/// Both the browser and paired-device listeners accept the same attachment sizes.
pub fn session_upload_route() -> axum::routing::MethodRouter<crate::server::AppState> {
    axum::routing::post(session_upload).layer(axum::extract::DefaultBodyLimit::max(MAX_UPLOAD_SIZE))
}
const UPLOAD_EMPTY_BODY: &str = "UPLOAD_EMPTY_BODY";
const UPLOAD_BODY_TOO_LARGE: &str = "UPLOAD_BODY_TOO_LARGE";
const UPLOAD_SESSION_STORE_UNAVAILABLE: &str = "UPLOAD_SESSION_STORE_UNAVAILABLE";
const UPLOAD_SAVE_FAILED: &str = "UPLOAD_SAVE_FAILED";

fn upload_error(code: &str, error: impl Into<String>) -> serde_json::Value {
    serde_json::json!({
        "ok": false,
        "code": code,
        "error": error.into()
    })
}

/// `POST /api/sessions/{session_key}/upload`
///
/// Accepts raw binary body. `Content-Type` header is required.
/// Optional `X-Filename` header for custom filenames.
pub async fn session_upload(
    identity: Option<Extension<AuthIdentity>>,
    State(state): State<crate::server::AppState>,
    relay: Option<Extension<crate::relay::Operator>>,
    Path(session_key): Path<String>,
    Query(query): Query<UploadQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if let Err(resp) =
        crate::auth_middleware::require_scope(identity.as_deref(), moltis_protocol::scopes::WRITE)
    {
        return resp.into_response();
    }

    if let Some(Extension(operator)) = relay
        && !crate::relay::can_upload(&state.gateway, operator.key_id, &session_key).await
    {
        return StatusCode::FORBIDDEN.into_response();
    }

    // Reject empty body.
    if body.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(upload_error(UPLOAD_EMPTY_BODY, "empty body")),
        )
            .into_response();
    }

    // Enforce upload size limit.
    if body.len() > MAX_UPLOAD_SIZE {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(upload_error(
                UPLOAD_BODY_TOO_LARGE,
                format!(
                    "body exceeds maximum upload size ({} bytes)",
                    MAX_UPLOAD_SIZE
                ),
            )),
        )
            .into_response();
    }

    // Read Content-Type (required).
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream");

    // Determine file extension from content-type.
    let ext = extension_for_content_type(content_type);

    // Read optional X-Filename or generate one.
    let filename = headers
        .get("x-filename")
        .and_then(|v| v.to_str().ok())
        .map(sanitize_filename)
        .unwrap_or_else(|| {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let prefix = if content_type.starts_with("audio/") {
                "voice"
            } else if content_type.starts_with("image/") {
                "image"
            } else {
                "file"
            };
            format!("{prefix}-{ts}.{ext}")
        });

    // We need the session store to save media.
    let Some(ref store) = state.gateway.services.session_store else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(upload_error(
                UPLOAD_SESSION_STORE_UNAVAILABLE,
                "session store not available",
            )),
        )
            .into_response();
    };

    // Save the file.
    let size = body.len();
    if let Some(Extension(operator)) = relay {
        use tokio::io::AsyncWriteExt;
        if headers.get("x-filename").and_then(|v| v.to_str().ok()) != Some(filename.as_str()) {
            return StatusCode::BAD_REQUEST.into_response();
        }
        let Ok(path) = store.media_path_for(&session_key, &filename) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let Some(parent) = path.parent() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if tokio::fs::create_dir_all(parent).await.is_err() {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        let Ok(mut file) = tokio::fs::File::create_new(&path).await else {
            return StatusCode::CONFLICT.into_response();
        };
        if file.write_all(&body).await.is_err() || file.flush().await.is_err() {
            let _ = tokio::fs::remove_file(path).await;
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        if !crate::relay::record_upload(
            &state.gateway,
            operator.key_id,
            &session_key,
            &filename,
            content_type,
        )
        .await
        {
            let _ = tokio::fs::remove_file(path).await;
            return StatusCode::FORBIDDEN.into_response();
        }
    } else if let Err(e) = store.save_media(&session_key, &filename, &body).await {
        warn!(session_key, filename, error = %e, "failed to save uploaded media");
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(upload_error(
                UPLOAD_SAVE_FAILED,
                format!("failed to save file: {e}"),
            )),
        )
            .into_response();
    }

    let url = format!(
        "/api/sessions/{}/media/{}",
        urlencoding::encode(&session_key),
        urlencoding::encode(&filename),
    );

    // Optionally transcribe audio.
    let transcription = if query.transcribe && content_type.starts_with("audio/") {
        let format = format_name_for_content_type(content_type);

        match state
            .gateway
            .services
            .stt
            .transcribe_bytes(
                body,
                format,
                query.provider.as_deref(),
                query.language.as_deref(),
                query.prompt.as_deref(),
            )
            .await
        {
            Ok(result) => Some(result),
            Err(e) => {
                warn!(
                    session_key,
                    provider = query.provider.as_deref().unwrap_or("auto"),
                    format,
                    error = %e,
                    "transcription failed for uploaded audio"
                );
                return (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "ok": true,
                        "url": url,
                        "filename": filename,
                        "contentType": content_type,
                        "size": size,
                        "transcriptionError": e.to_string(),
                    })),
                )
                    .into_response();
            },
        }
    } else {
        None
    };

    let mut response = serde_json::json!({
        "ok": true,
        "url": url,
        "filename": filename,
        "contentType": content_type,
        "size": size,
    });

    if let Some(t) = transcription {
        response["transcription"] = t;
    }

    Json(response).into_response()
}

/// Sanitize a user-provided filename: keep only safe characters.
fn sanitize_filename(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
        .collect();
    // Strip leading dots to prevent hidden files / path traversal remnants.
    let sanitized = sanitized.trim_start_matches('.');
    if sanitized.is_empty() {
        "upload".to_string()
    } else {
        sanitized.to_string()
    }
}

/// Map an audio content-type to a short format name for STT.
fn format_name_for_content_type(ct: &str) -> &'static str {
    let base = ct.split(';').next().unwrap_or(ct).trim();
    match base {
        "audio/webm" => "webm",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/aac" | "audio/mp4" | "audio/m4a" => "aac",
        "audio/pcm" | "audio/wav" | "audio/x-wav" => "pcm",
        _ => "webm",
    }
}

/// Map a content-type to a file extension.
fn extension_for_content_type(ct: &str) -> &'static str {
    let base = ct.split(';').next().unwrap_or(ct).trim();
    match base {
        "audio/webm" => "webm",
        "audio/ogg" | "audio/opus" => "ogg",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/aac" | "audio/mp4" => "aac",
        "audio/wav" | "audio/x-wav" => "wav",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "application/pdf" => "pdf",
        "text/plain" => "txt",
        _ => "bin",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("voice.webm"), "voice.webm");
        assert_eq!(sanitize_filename("my file (1).mp3"), "myfile1.mp3");
        assert_eq!(sanitize_filename("../../../etc/passwd"), "etcpasswd");
        assert_eq!(sanitize_filename(""), "upload");
        assert_eq!(sanitize_filename("hello-world_2.ogg"), "hello-world_2.ogg");
    }

    #[test]
    fn test_extension_for_content_type() {
        assert_eq!(extension_for_content_type("audio/webm"), "webm");
        assert_eq!(extension_for_content_type("audio/webm;codecs=opus"), "webm");
        assert_eq!(extension_for_content_type("audio/ogg"), "ogg");
        assert_eq!(extension_for_content_type("audio/mpeg"), "mp3");
        assert_eq!(extension_for_content_type("image/png"), "png");
        assert_eq!(extension_for_content_type("image/jpeg"), "jpg");
        assert_eq!(extension_for_content_type("application/pdf"), "pdf");
        assert_eq!(extension_for_content_type("something/else"), "bin");
    }
}
