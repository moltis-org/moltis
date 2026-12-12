//! Restrict the schema itself. Aliases, fragments and operation names never
//! change which resolvers the executor can invoke for a paired client.
use std::sync::Arc;

use {
    async_graphql::{EmptyMutation, EmptySubscription, Object, Schema, SimpleObject},
    moltis_gateway::state::GatewayState,
    serde::Deserialize,
};

use crate::relay::{SessionView, sessions};

struct Query(Arc<GatewayState>);

#[Object(name = "QueryRoot")]
impl Query {
    async fn sessions(&self) -> SessionQuery {
        SessionQuery(self.0.clone())
    }

    async fn models(&self) -> ModelQuery {
        ModelQuery(self.0.clone())
    }
}

struct SessionQuery(Arc<GatewayState>);

#[Object]
impl SessionQuery {
    async fn list(&self) -> Vec<SessionView> {
        sessions(&self.0).await
    }

    async fn search(&self, query: String) -> Vec<SessionView> {
        let text = query.to_lowercase();
        sessions(&self.0)
            .await
            .into_iter()
            .filter(|entry| {
                [
                    Some(&entry.key),
                    entry.label.as_ref(),
                    entry.preview.as_ref(),
                ]
                .into_iter()
                .flatten()
                .any(|field| field.to_lowercase().contains(&text))
            })
            .collect()
    }
}

struct ModelQuery(Arc<GatewayState>);

#[derive(Deserialize, SimpleObject)]
struct ModelInfo {
    id: Option<String>,
    #[serde(alias = "displayName")]
    name: Option<String>,
    provider: Option<String>,
}

#[Object]
impl ModelQuery {
    async fn list(&self) -> async_graphql::Result<Vec<ModelInfo>> {
        let list = self
            .0
            .services
            .model
            .list()
            .await
            .map_err(|_| "models unavailable")?;
        serde_json::from_value(list).map_err(|_| "invalid model list".into())
    }
}

pub(crate) async fn execute(
    state: Arc<GatewayState>,
    request: async_graphql::Request,
) -> async_graphql::Response {
    Schema::build(Query(state), EmptyMutation, EmptySubscription)
        .disable_introspection()
        .limit_depth(5)
        .limit_complexity(100)
        .finish()
        .execute(request)
        .await
}
