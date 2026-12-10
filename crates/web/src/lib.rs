//! Web UI: static asset serving, SPA routing, share pages, terminal PTY,
//! and all browser-facing handlers.
//!
//! This crate depends on `moltis-gateway` for [`AppState`] and server-side
//! services. It provides [`web_routes()`] which returns an Axum `Router` that
//! the CLI (or any other host) can merge into the gateway router.

pub mod api;
pub mod assets;
mod container_management;
pub mod error;
pub mod gon;
mod image_input;
pub mod oauth;
pub mod share;
pub mod share_render;
pub mod spa;
pub mod templates;
pub mod terminal;

pub use error::{Error, Result};

use {
    axum::{Router, handler::Handler, middleware::from_fn, routing::get},
    moltis_httpd::{
        AppState,
        auth_middleware::{
            require_admin_middleware, require_read_middleware, require_write_middleware,
        },
    },
};

/// Build the web-UI router: pages, API routes, assets, and SPA fallback.
///
/// Does **not** include the `auth_gate` middleware — the caller applies it
/// globally after merging with the gateway base router (matching the old
/// architecture where auth_gate ran on every inbound request).
pub fn web_routes() -> Router<AppState> {
    let api = build_api_routes();
    let api = add_feature_routes(api);

    Router::new()
        .route(
            "/api/public/identity",
            get(gon::api_public_identity_handler),
        )
        .route("/auth/callback", get(oauth::oauth_callback_handler))
        .route(
            "/share/{share_id}/og-image.svg",
            get(share::share_social_image_handler),
        )
        .route("/share/{share_id}", get(share::share_page_handler))
        .route("/onboarding", get(spa::onboarding_handler))
        .route("/login", get(spa::login_handler_page))
        .route("/setup-required", get(spa::setup_required_handler))
        .route(
            "/assets/v/{version}/{*path}",
            get(assets::versioned_asset_handler),
        )
        .route("/assets/{*path}", get(assets::asset_handler))
        .route("/manifest.json", get(assets::manifest_handler))
        .route("/sw.js", get(assets::service_worker_handler))
        .route("/offline.html", get(assets::offline_handler))
        .merge(api)
        .fallback(spa::spa_fallback)
}

/// API routes served behind auth, with per-tier API-key scope enforcement.
fn build_api_routes() -> Router<AppState> {
    let read_routes = Router::new()
        .route("/api/bootstrap", get(api::api_bootstrap_handler))
        .route("/api/gon", get(gon::api_gon_handler))
        .route("/api/skills", get(api::api_skills_handler))
        .route("/api/skills/search", get(api::api_skills_search_handler))
        .route("/api/mcp", get(api::api_mcp_handler))
        .route("/api/hooks", get(api::api_hooks_handler))
        .route(
            "/api/sandbox/containers",
            get(api::api_list_containers_handler),
        )
        .route(
            "/api/sandbox/available-backends",
            get(api::api_available_backends_handler),
        )
        .route("/api/sandbox/disk-usage", get(api::api_disk_usage_handler))
        .route("/api/sessions", get(api::api_sessions_handler))
        .route(
            "/api/sessions/{session_key}/history",
            get(api::api_session_history_handler),
        )
        .route(
            "/api/sessions/{session_key}/media/{filename}",
            get(api::api_session_media_handler),
        )
        .route("/api/logs/download", get(api::api_logs_download_handler));

    // Add metrics API routes (read-scoped).
    #[cfg(feature = "metrics")]
    let read_routes = read_routes
        .route(
            "/api/metrics",
            get(moltis_httpd::metrics_routes::api_metrics_handler),
        )
        .route(
            "/api/metrics/summary",
            get(moltis_httpd::metrics_routes::api_metrics_summary_handler),
        )
        .route(
            "/api/metrics/history",
            get(moltis_httpd::metrics_routes::api_metrics_history_handler),
        )
        .route(
            "/api/metrics/insights",
            get(moltis_httpd::metrics_routes::api_metrics_insights_handler),
        );

    let read_routes = read_routes.route_layer(from_fn(require_read_middleware));

    // Routes sharing a path between read (GET) and admin mutation (PUT/DELETE).
    let mixed_routes = Router::new()
        .route(
            "/api/images/cached",
            get(api::api_cached_images_handler.layer(from_fn(require_read_middleware))).delete(
                api::api_prune_cached_images_handler.layer(from_fn(require_admin_middleware)),
            ),
        )
        .route(
            "/api/images/default",
            get(api::api_get_default_image_handler.layer(from_fn(require_read_middleware)))
                .put(api::api_set_default_image_handler.layer(from_fn(require_admin_middleware))),
        )
        .route(
            "/api/sandbox/shared-home",
            get(api::api_get_shared_home_handler.layer(from_fn(require_read_middleware)))
                .put(api::api_set_shared_home_handler.layer(from_fn(require_admin_middleware))),
        )
        .route(
            "/api/sandbox/remote-backends",
            get(api::api_get_remote_backends_handler.layer(from_fn(require_read_middleware)))
                .put(api::api_set_remote_backend_handler.layer(from_fn(require_admin_middleware))),
        );

    let write_routes = Router::new()
        .route(
            "/api/sessions/{session_key}/upload",
            axum::routing::post(moltis_httpd::upload_routes::session_upload).layer(
                axum::extract::DefaultBodyLimit::max(moltis_httpd::upload_routes::MAX_UPLOAD_SIZE),
            ),
        )
        .route_layer(from_fn(require_write_middleware));

    let admin_routes = Router::new()
        .route(
            "/api/images/cached/{tag}",
            axum::routing::delete(api::api_delete_cached_image_handler),
        )
        .route(
            "/api/images/build",
            axum::routing::post(api::api_build_image_handler),
        )
        .route(
            "/api/images/check-packages",
            axum::routing::post(api::api_check_packages_handler),
        )
        .route(
            "/api/sandbox/containers/clean",
            axum::routing::post(api::api_clean_all_containers_handler),
        )
        .route(
            "/api/sandbox/containers/{name}/stop",
            axum::routing::post(api::api_stop_container_handler),
        )
        .route(
            "/api/sandbox/containers/{name}",
            axum::routing::delete(api::api_remove_container_handler),
        )
        .route(
            "/api/sandbox/daemon/restart",
            axum::routing::post(api::api_restart_daemon_handler),
        )
        .route(
            "/api/terminal/windows",
            get(terminal::api_terminal_windows_handler)
                .post(terminal::api_terminal_windows_create_handler),
        )
        .route(
            "/api/terminal/ws",
            get(terminal::api_terminal_ws_upgrade_handler),
        )
        .route(
            "/api/env",
            get(moltis_httpd::env_routes::env_list).post(moltis_httpd::env_routes::env_set),
        )
        .route(
            "/api/env/{id}",
            axum::routing::delete(moltis_httpd::env_routes::env_delete),
        )
        .route("/api/ssh", get(moltis_httpd::ssh_routes::ssh_status))
        .route("/api/ssh/doctor", get(moltis_httpd::ssh_routes::ssh_doctor))
        .route(
            "/api/ssh/host-key/scan",
            axum::routing::post(moltis_httpd::ssh_routes::ssh_scan_host_key),
        )
        .route(
            "/api/ssh/doctor/test-active",
            axum::routing::post(moltis_httpd::ssh_routes::ssh_doctor_test_active),
        )
        .route(
            "/api/ssh/keys/generate",
            axum::routing::post(moltis_httpd::ssh_routes::ssh_generate_key),
        )
        .route(
            "/api/ssh/keys/import",
            axum::routing::post(moltis_httpd::ssh_routes::ssh_import_key),
        )
        .route(
            "/api/ssh/keys/{id}",
            axum::routing::delete(moltis_httpd::ssh_routes::ssh_delete_key),
        )
        .route(
            "/api/ssh/targets",
            axum::routing::post(moltis_httpd::ssh_routes::ssh_create_target),
        )
        .route(
            "/api/ssh/targets/{id}",
            axum::routing::delete(moltis_httpd::ssh_routes::ssh_delete_target),
        )
        .route(
            "/api/ssh/targets/{id}/default",
            axum::routing::post(moltis_httpd::ssh_routes::ssh_set_default_target),
        )
        .route(
            "/api/ssh/targets/{id}/test",
            axum::routing::post(moltis_httpd::ssh_routes::ssh_test_target),
        )
        .route(
            "/api/ssh/targets/{id}/pin",
            axum::routing::post(moltis_httpd::ssh_routes::ssh_pin_target_host_key)
                .delete(moltis_httpd::ssh_routes::ssh_clear_target_host_key),
        )
        .route(
            "/api/config",
            get(moltis_httpd::tools_routes::config_get)
                .post(moltis_httpd::tools_routes::config_save),
        )
        .route(
            "/api/config/validate",
            axum::routing::post(moltis_httpd::tools_routes::config_validate),
        )
        .route(
            "/api/config/template",
            get(moltis_httpd::tools_routes::config_template),
        )
        .route(
            "/api/config/provenance",
            get(moltis_httpd::tools_routes::config_provenance),
        )
        .route(
            "/api/restart",
            axum::routing::post(moltis_httpd::tools_routes::restart),
        )
        .route(
            "/api/system/update",
            axum::routing::post(moltis_httpd::tools_routes::update),
        )
        .route_layer(from_fn(require_admin_middleware));

    Router::new()
        .merge(read_routes)
        .merge(mixed_routes)
        .merge(write_routes)
        .merge(admin_routes)
        .nest("/api/files", moltis_httpd::files_routes::files_router())
        .nest("/api/data", moltis_httpd::data_routes::data_router())
}

/// Add feature-specific routes to API routes.
fn add_feature_routes(routes: Router<AppState>) -> Router<AppState> {
    #[cfg(feature = "ngrok")]
    let routes = routes.nest("/api/ngrok", moltis_httpd::ngrok_routes::ngrok_router());

    #[cfg(feature = "cloudflare-tunnel")]
    let routes = routes.nest(
        "/api/cloudflare-tunnel",
        moltis_httpd::cloudflare_tunnel_routes::cloudflare_tunnel_router(),
    );

    #[cfg(feature = "tailscale")]
    let routes = routes.nest(
        "/api/tailscale",
        moltis_httpd::tailscale_routes::tailscale_router(),
    );

    #[cfg(feature = "netbird")]
    let routes = routes.nest(
        "/api/netbird",
        moltis_httpd::netbird_routes::netbird_router(),
    );

    #[cfg(feature = "push-notifications")]
    let routes = routes.nest("/api/push", moltis_httpd::push_routes::push_router());

    routes
}
