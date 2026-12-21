//! `external_agents.*` RPCs: session binding plus agent install and
//! headless sign-in management.

use super::*;

pub(super) fn register(reg: &mut MethodRegistry) {
    reg.register(
        "external_agents.list",
        Box::new(|ctx| {
            Box::pin(async move {
                ctx.state
                    .services
                    .external_agent
                    .list()
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );
    reg.register(
        "external_agents.bind",
        Box::new(|ctx| {
            Box::pin(async move {
                ctx.state
                    .services
                    .external_agent
                    .bind(ctx.params.clone())
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );
    reg.register(
        "external_agents.unbind",
        Box::new(|ctx| {
            Box::pin(async move {
                ctx.state
                    .services
                    .external_agent
                    .unbind(ctx.params.clone())
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );
    reg.register(
        "external_agents.status",
        Box::new(|ctx| {
            Box::pin(async move {
                ctx.state
                    .services
                    .external_agent
                    .status(ctx.params.clone())
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );
    reg.register(
        "external_agents.catalog",
        Box::new(|ctx| {
            Box::pin(async move {
                let mut catalog = ctx
                    .state
                    .services
                    .external_agent
                    .catalog()
                    .await
                    .map_err(ErrorShape::from)?;
                // Only clients that can finish a sign-in see its link and code.
                let can_write = ctx.client_scopes.iter().any(|scope| {
                    scope == moltis_protocol::scopes::WRITE
                        || scope == moltis_protocol::scopes::ADMIN
                });
                if !can_write {
                    crate::external_agents::redact_sign_in_secrets(&mut catalog);
                }
                Ok(catalog)
            })
        }),
    );
    reg.register(
        "external_agents.install",
        Box::new(|ctx| {
            Box::pin(async move {
                ctx.state
                    .services
                    .external_agent
                    .install(ctx.params.clone())
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );
    reg.register(
        "external_agents.auth.start",
        Box::new(|ctx| {
            Box::pin(async move {
                ctx.state
                    .services
                    .external_agent
                    .auth_start(ctx.params.clone())
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );
    reg.register(
        "external_agents.auth.submit",
        Box::new(|ctx| {
            Box::pin(async move {
                ctx.state
                    .services
                    .external_agent
                    .auth_submit(ctx.params.clone())
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );
    reg.register(
        "external_agents.auth.cancel",
        Box::new(|ctx| {
            Box::pin(async move {
                ctx.state
                    .services
                    .external_agent
                    .auth_cancel(ctx.params.clone())
                    .await
                    .map_err(ErrorShape::from)
            })
        }),
    );
}
