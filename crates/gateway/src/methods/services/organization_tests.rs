use std::sync::Arc;

use {
    moltis_projects::SqliteProjectStore,
    moltis_sessions::{metadata::SqliteSessionMetadata, store::SessionStore},
    serde_json::{Value, json},
    tempfile::TempDir,
};

use crate::{
    auth::{AuthMode, ResolvedAuth},
    methods::{MethodContext, MethodRegistry},
    project::LiveProjectService,
    services::GatewayServices,
    session::LiveSessionService,
    state::GatewayState,
};

struct Gateway {
    registry: MethodRegistry,
    state: Arc<GatewayState>,
    _dir: TempDir,
}

impl Gateway {
    async fn new() -> anyhow::Result<Self> {
        let dir = tempfile::tempdir()?;
        let pool = sqlx::SqlitePool::connect("sqlite::memory:").await?;
        moltis_projects::run_migrations(&pool).await?;
        SqliteSessionMetadata::init(&pool).await?;
        let metadata = Arc::new(SqliteSessionMetadata::new(pool.clone()));
        let mut services = GatewayServices::noop();
        services.project = Arc::new(LiveProjectService::new(Arc::new(SqliteProjectStore::new(
            pool,
        ))));
        services.session = Arc::new(LiveSessionService::new(
            Arc::new(SessionStore::new(dir.path().to_path_buf())),
            Arc::clone(&metadata),
        ));
        services.session_metadata = Some(metadata);
        let auth = ResolvedAuth {
            mode: AuthMode::Token,
            token: None,
            password: None,
        };
        Ok(Self {
            registry: MethodRegistry::new(),
            state: GatewayState::new(auth, services),
            _dir: dir,
        })
    }

    async fn call(&self, method: &str, params: Value) -> anyhow::Result<Value> {
        self.call_as("operator.write", method, params).await
    }

    async fn call_as(&self, scope: &str, method: &str, params: Value) -> anyhow::Result<Value> {
        let response = self
            .registry
            .dispatch(MethodContext {
                request_id: "request".into(),
                method: method.into(),
                params,
                client_conn_id: scope.into(),
                client_role: "operator".into(),
                client_scopes: vec![scope.into()],
                state: Arc::clone(&self.state),
                channel: None,
            })
            .await;
        anyhow::ensure!(response.ok, "{method}: {:?}", response.error);
        response
            .payload
            .ok_or_else(|| anyhow::anyhow!("{method} returned no payload"))
    }
}

#[tokio::test]
async fn switch_and_organize_share_project_membership_and_keep_pins_on_delete() -> anyhow::Result<()>
{
    let gateway = Gateway::new().await?;
    let project = gateway
        .call(
            "projects.upsert",
            json!({
                "label":" Reading list ", "auto_worktree":true, "code_index_enabled":true
            }),
        )
        .await?;
    let id = &project["id"];
    assert!(id.as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(project["label"], "Reading list");
    assert_eq!(project["directory"], Value::Null);
    assert_eq!(project["auto_worktree"], false);
    assert_eq!(project["code_index_enabled"], false);

    let key = "session:books";
    let switched = gateway
        .call(
            "sessions.switch",
            json!({"key":key, "include_history":false, "project_id":id}),
        )
        .await?;
    assert_eq!(switched["entry"]["projectId"], *id);
    let sessions = gateway
        .call_as("operator.read", "sessions.list", json!({}))
        .await?;
    let saved = sessions
        .as_array()
        .and_then(|items| items.iter().find(|item| item["key"] == key))
        .ok_or_else(|| anyhow::anyhow!("new session missing from second client"))?;
    assert_eq!(saved["projectId"], *id);
    assert_eq!(switched["entry"]["version"], saved["version"]);
    let pinned = gateway
        .call("sessions.organize", json!({"key":key,"pinned":true}))
        .await?;
    assert_eq!(pinned["projectId"], *id);
    assert_eq!(pinned["pinned"], true);
    assert_eq!(pinned["key"], key);
    assert!(pinned["version"].is_u64());

    let moved = gateway
        .call("sessions.organize", json!({"key":key,"projectId":null}))
        .await?;
    assert!(moved["projectId"].is_null());
    assert_eq!(moved["pinned"], true);
    gateway
        .call("sessions.organize", json!({"key":key,"projectId":id}))
        .await?;
    gateway.call("projects.delete", json!({"id":id})).await?;
    let reopened = gateway
        .call(
            "sessions.switch",
            json!({"key":key, "include_history":false}),
        )
        .await?;
    assert_eq!(reopened["entry"]["pinned"], true);
    assert!(reopened["entry"]["projectId"].is_null());
    Ok(())
}

#[tokio::test]
async fn rejected_organization_requests_leave_session_unchanged() -> anyhow::Result<()> {
    let gateway = Gateway::new().await?;
    let key = "session:notes";
    gateway.call("sessions.switch", json!({"key":key})).await?;
    assert!(
        gateway
            .call_as(
                "operator.read",
                "sessions.organize",
                json!({"key":key,"pinned":true})
            )
            .await
            .is_err()
    );
    for params in [
        json!({"key":key}),
        json!({"key":key,"pinned":true,"sandboxEnabled":true}),
        json!({"key":key,"pinned":true,"projectId":"unknown"}),
    ] {
        assert!(gateway.call("sessions.organize", params).await.is_err());
    }
    let entry = gateway.call("sessions.switch", json!({"key":key})).await?;
    assert_eq!(entry["entry"]["pinned"], false);
    assert!(entry["entry"]["projectId"].is_null());
    Ok(())
}

#[tokio::test]
async fn detected_projects_can_be_detached_and_linked_again() -> anyhow::Result<()> {
    let gateway = Gateway::new().await?;
    let dir = tempfile::tempdir()?;
    std::fs::create_dir(dir.path().join(".git"))?;
    let scan = json!({"directories":[dir.path()]});
    let projects = gateway.call("projects.detect", scan.clone()).await?;
    assert_eq!(projects[0]["directory"], json!(dir.path()));
    assert_eq!(gateway.call("projects.detect", scan).await?, json!([]));
    let id = &projects[0]["id"];
    let detached = gateway
        .call("projects.upsert", json!({"id":id, "label":"Notes"}))
        .await?;
    assert_eq!(detached["code_index_enabled"], false);
    let linked = gateway
        .call(
            "projects.upsert",
            json!({"id":id, "label":"Notes","directory":dir.path()}),
        )
        .await?;
    assert_eq!(linked["code_index_enabled"], true);
    assert_eq!(
        gateway.call("projects.get", json!({"id":id})).await?["directory"],
        json!(dir.path())
    );
    Ok(())
}
