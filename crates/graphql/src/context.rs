//! GraphQL request context bridging to gateway state and services.

use std::sync::Arc;

use {moltis_service_traits::Services, serde_json::Value, tokio::sync::broadcast};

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

/// Enforce read access when [`GqlAuth`] is attached to the request context.
pub fn require_read(ctx: &async_graphql::Context<'_>) -> async_graphql::Result<()> {
    if let Some(auth) = ctx.data_opt::<GqlAuth>()
        && !auth.can_read()
    {
        return Err(async_graphql::Error::new(
            "unauthorized: missing scope 'operator.read'",
        ));
    }
    Ok(())
}

/// Enforce write access when [`GqlAuth`] is attached to the request context.
pub fn require_write(ctx: &async_graphql::Context<'_>) -> async_graphql::Result<()> {
    if let Some(auth) = ctx.data_opt::<GqlAuth>()
        && !auth.can_write()
    {
        return Err(async_graphql::Error::new(
            "unauthorized: missing scope 'operator.write'",
        ));
    }
    Ok(())
}

/// Enforce admin access when [`GqlAuth`] is attached to the request context.
pub fn require_admin(ctx: &async_graphql::Context<'_>) -> async_graphql::Result<()> {
    if let Some(auth) = ctx.data_opt::<GqlAuth>()
        && !auth.is_admin()
    {
        return Err(async_graphql::Error::new(
            "unauthorized: missing scope 'operator.admin'",
        ));
    }
    Ok(())
}

/// Enforce a specific scope (or `operator.admin`) when [`GqlAuth`] is attached.
pub fn require_scope(ctx: &async_graphql::Context<'_>, scope: &str) -> async_graphql::Result<()> {
    if let Some(auth) = ctx.data_opt::<GqlAuth>()
        && !auth.has_scope(scope)
    {
        return Err(async_graphql::Error::new(format!(
            "unauthorized: missing scope '{scope}'"
        )));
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
