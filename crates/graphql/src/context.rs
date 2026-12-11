//! GraphQL request context bridging to gateway state and services.

use std::sync::Arc;

use {
    async_graphql::ErrorExtensions, moltis_service_traits::Services, serde_json::Value,
    tokio::sync::broadcast,
};

/// Scope names matching `moltis_protocol::scopes`.
pub mod scopes {
    pub const ADMIN: &str = "operator.admin";
    pub const READ: &str = "operator.read";
    pub const WRITE: &str = "operator.write";
    pub const APPROVALS: &str = "operator.approvals";
    pub const PAIRING: &str = "operator.pairing";
}

/// Per-request caller authorization context attached to GraphQL executions.
///
/// Mirrors the gateway RPC scope model (`operator.read`, `operator.write`,
/// `operator.approvals`, `operator.pairing`, `operator.admin`):
/// - Interactive sessions (password, passkey, loopback) are unrestricted.
/// - API keys are restricted strictly to their granted scopes; an API key with
///   no scopes has no access (least privilege).
#[derive(Debug, Clone)]
pub struct GqlAuth {
    unrestricted: bool,
    scopes: Vec<String>,
}

impl GqlAuth {
    /// Unrestricted operator identity (password/passkey/loopback session).
    #[must_use]
    pub fn unrestricted() -> Self {
        Self {
            unrestricted: true,
            scopes: Vec::new(),
        }
    }

    /// Scoped identity (typically an API key).
    #[must_use]
    pub fn with_scopes(scopes: Vec<String>) -> Self {
        Self {
            unrestricted: false,
            scopes,
        }
    }

    /// Whether the caller holds `scope` or `operator.admin` (or is unrestricted).
    #[must_use]
    pub fn has_scope(&self, scope: &str) -> bool {
        if self.unrestricted {
            return true;
        }
        self.scopes
            .iter()
            .any(|granted| granted == scopes::ADMIN || granted == scope)
    }

    /// Whether the caller can perform read operations (`operator.read`,
    /// `operator.write`, or `operator.admin`).
    #[must_use]
    pub fn can_read(&self) -> bool {
        self.has_scope(scopes::READ) || self.has_scope(scopes::WRITE)
    }

    /// Whether the caller can perform standard mutations (`operator.write` or
    /// `operator.admin`).
    #[must_use]
    pub fn can_write(&self) -> bool {
        self.has_scope(scopes::WRITE)
    }

    /// Whether the caller holds `operator.admin`.
    #[must_use]
    pub fn is_admin(&self) -> bool {
        self.has_scope(scopes::ADMIN)
    }
}

fn auth_from_ctx<'a>(ctx: &'a async_graphql::Context<'_>) -> async_graphql::Result<&'a GqlAuth> {
    ctx.data_opt::<GqlAuth>().ok_or_else(|| {
        async_graphql::Error::new("unauthorized: missing authentication context")
            .extend_with(|_, e| e.set("code", "UNAUTHORIZED"))
    })
}

fn forbidden_scope_error(scope: &str) -> async_graphql::Error {
    async_graphql::Error::new(format!("unauthorized: missing scope '{scope}'"))
        .extend_with(|_, e| e.set("code", "FORBIDDEN"))
}

/// Enforce read access; fails closed if [`GqlAuth`] is missing from context.
pub fn require_read(ctx: &async_graphql::Context<'_>) -> async_graphql::Result<()> {
    let auth = auth_from_ctx(ctx)?;
    if !auth.can_read() {
        return Err(forbidden_scope_error(scopes::READ));
    }
    Ok(())
}

/// Enforce write access; fails closed if [`GqlAuth`] is missing from context.
pub fn require_write(ctx: &async_graphql::Context<'_>) -> async_graphql::Result<()> {
    let auth = auth_from_ctx(ctx)?;
    if !auth.can_write() {
        return Err(forbidden_scope_error(scopes::WRITE));
    }
    Ok(())
}

/// Enforce admin access; fails closed if [`GqlAuth`] is missing from context.
pub fn require_admin(ctx: &async_graphql::Context<'_>) -> async_graphql::Result<()> {
    let auth = auth_from_ctx(ctx)?;
    if !auth.is_admin() {
        return Err(forbidden_scope_error(scopes::ADMIN));
    }
    Ok(())
}

/// Enforce a specific scope (or `operator.admin`); fails closed if [`GqlAuth`] is missing.
pub fn require_scope(ctx: &async_graphql::Context<'_>, scope: &str) -> async_graphql::Result<()> {
    let auth = auth_from_ctx(ctx)?;
    if !auth.has_scope(scope) {
        return Err(forbidden_scope_error(scope));
    }
    Ok(())
}

/// Context injected into every GraphQL resolver via `Context::data()`.
///
/// Holds an `Arc` to the broadcast sender so resolvers can subscribe to
/// real-time events, plus a direct reference to the service bundle so
/// resolvers can call domain services without RPC indirection.
pub struct GqlContext {
    /// Broadcast channel for subscription events.
    /// Each event is `(event_name, payload)`.
    pub broadcast_tx: broadcast::Sender<(String, Value)>,

    /// Service bundle: all domain services accessible directly.
    /// Both the RPC layer and GraphQL resolvers share the same service
    /// instances — no string-based dispatch or ServiceCaller indirection.
    pub services: Arc<Services>,
}

impl GqlContext {
    /// Subscribe to broadcast events.
    pub fn subscribe(&self) -> broadcast::Receiver<(String, Value)> {
        self.broadcast_tx.subscribe()
    }
}
