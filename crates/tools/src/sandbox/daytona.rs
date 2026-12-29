//! Daytona Sandbox backend — cloud sandboxes via the Daytona API.
//!
//! Each session gets an ephemeral Daytona sandbox. Commands run via the
//! toolbox REST API, files transfer via multipart upload and raw download.
//! The sandbox is deleted on cleanup.
//!
//! Requires `DAYTONA_API_KEY` and optionally `DAYTONA_API_URL`.

use std::{collections::HashMap, sync::Arc, time::Duration};

use {
    async_trait::async_trait,
    moonkit_daytona as daytona,
    secrecy::{ExposeSecret, Secret},
    tokio::sync::{RwLock, Semaphore},
    tracing::{debug, info, warn},
};

use crate::{
    error::{Error, Result},
    exec::{ExecOpts, ExecResult},
    sandbox::{
        file_system::SandboxReadResult,
        types::{Sandbox, SandboxConfig, SandboxId},
    },
};

/// Default Daytona API URL.
const DEFAULT_API_URL: &str = "https://app.daytona.io/api";

/// Default workspace directory inside Daytona sandboxes.
const DAYTONA_WORKSPACE: &str = "/home/daytona";

/// Generic workspace path used by the shared sandbox tool contract.
const GENERIC_WORKSPACE: &str = "/home/sandbox";
const GENERIC_WORKSPACE_PREFIX: &str = "/home/sandbox/";

/// State of a live Daytona sandbox session.
struct DaytonaSession {
    sandbox_id: String,
    toolbox_base_url: String,
    workspace_dir: String,
}

/// Daytona Sandbox backend configuration.
#[derive(Debug, Clone)]
pub struct DaytonaSandboxConfig {
    pub api_key: Secret<String>,
    pub api_url: String,
    pub target: Option<String>,
    pub image: Option<String>,
    pub language: Option<String>,
}

impl Default for DaytonaSandboxConfig {
    fn default() -> Self {
        Self {
            api_key: Secret::new(String::new()),
            api_url: DEFAULT_API_URL.into(),
            target: None,
            image: None,
            language: None,
        }
    }
}

/// Daytona Sandbox backend.
pub struct DaytonaSandbox {
    #[allow(dead_code)]
    config: SandboxConfig,
    daytona: DaytonaSandboxConfig,
    client: reqwest::Client,
    active: RwLock<HashMap<String, DaytonaSession>>,
    creation_permits: RwLock<HashMap<String, Arc<Semaphore>>>,
}

impl DaytonaSandbox {
    pub fn new(config: SandboxConfig, daytona: DaytonaSandboxConfig) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(300))
            .build()
            .unwrap_or_default();
        Self {
            config,
            daytona,
            client,
            active: RwLock::new(HashMap::new()),
            creation_permits: RwLock::new(HashMap::new()),
        }
    }

    async fn creation_permit(&self, id: &SandboxId) -> Arc<Semaphore> {
        if let Some(permit) = self.creation_permits.read().await.get(&id.key).cloned() {
            return permit;
        }
        let mut permits = self.creation_permits.write().await;
        permits
            .entry(id.key.clone())
            .or_insert_with(|| Arc::new(Semaphore::new(1)))
            .clone()
    }

    async fn existing_creation_permit(&self, id: &SandboxId) -> Option<Arc<Semaphore>> {
        self.creation_permits.read().await.get(&id.key).cloned()
    }

    fn translate_working_dir(working_dir: Option<&str>, workspace_dir: &str) -> String {
        match working_dir {
            Some(path) if path == GENERIC_WORKSPACE => workspace_dir.to_string(),
            Some(path) if path.starts_with(GENERIC_WORKSPACE_PREFIX) => {
                format!("{workspace_dir}{}", &path[GENERIC_WORKSPACE.len()..])
            },
            Some(path) => path.to_string(),
            None => workspace_dir.to_string(),
        }
    }

    fn env_object(env: &[(String, String)]) -> serde_json::Map<String, serde_json::Value> {
        env.iter()
            .map(|(key, value)| (key.clone(), serde_json::Value::String(value.clone())))
            .collect()
    }

    fn wrapped_command(command: &str, stderr_file: &str) -> String {
        use base64::Engine;

        let encoded = base64::engine::general_purpose::STANDARD.encode(command.as_bytes());
        let encoded = shell_words::quote(&encoded);
        let stderr_file = shell_words::quote(stderr_file);

        format!(
            "decoded=$(mktemp /tmp/moltis-cmd.XXXXXX) || exit 125; \
             printf %s {encoded} | base64 -d > \"$decoded\"; status=$?; \
             if [ \"$status\" -ne 0 ]; then rm -f \"$decoded\"; exit \"$status\"; fi; \
             sh \"$decoded\" 2>{stderr_file}; status=$?; \
             rm -f \"$decoded\"; exit \"$status\""
        )
    }

    fn toolbox_base_url(
        api_url: &str,
        sandbox_id: &str,
        toolbox_proxy_url: Option<&str>,
    ) -> Result<String> {
        let Some(toolbox_proxy_url) = toolbox_proxy_url else {
            return Ok(format!("{api_url}/toolbox/{sandbox_id}/toolbox"));
        };

        let api = url::Url::parse(api_url)
            .map_err(|e| Error::message(format!("daytona: invalid API URL: {e}")))?;
        let proxy = url::Url::parse(toolbox_proxy_url)
            .map_err(|e| Error::message(format!("daytona: invalid toolbox proxy URL: {e}")))?;
        if proxy.scheme() != "https" {
            return Err(Error::message("daytona: toolbox proxy URL must use https"));
        }

        let api_host = api
            .host_str()
            .ok_or_else(|| Error::message("daytona: API URL is missing a host"))?;
        let proxy_host = proxy
            .host_str()
            .ok_or_else(|| Error::message("daytona: toolbox proxy URL is missing a host"))?;
        if !Self::is_allowed_toolbox_proxy_host(api_host, proxy_host) {
            return Err(Error::message(format!(
                "daytona: toolbox proxy host {proxy_host} is not trusted for API host {api_host}"
            )));
        }

        Ok(format!(
            "{}/{}",
            toolbox_proxy_url.trim_end_matches('/'),
            sandbox_id
        ))
    }

    fn is_allowed_toolbox_proxy_host(api_host: &str, proxy_host: &str) -> bool {
        let api_host = api_host.trim_end_matches('.').to_ascii_lowercase();
        let proxy_host = proxy_host.trim_end_matches('.').to_ascii_lowercase();

        proxy_host == api_host
            || proxy_host.ends_with(&format!(".{api_host}"))
            || (api_host == "app.daytona.io"
                && proxy_host.starts_with("proxy.")
                && proxy_host.ends_with(".daytona.io"))
    }

    fn request<T>(&self, operation: &daytona::Request<T>) -> reqwest::RequestBuilder {
        let method = match operation.method() {
            daytona::Method::Get => reqwest::Method::GET,
            daytona::Method::Post => reqwest::Method::POST,
            daytona::Method::Delete => reqwest::Method::DELETE,
        };
        let url = format!("{}{}", self.daytona.api_url, operation.path());
        let request = self
            .client
            .request(method, url)
            .bearer_auth(self.daytona.api_key.expose_secret())
            .header("X-Daytona-Source", "moltis");
        match operation.body() {
            Some(body) => request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(body.to_vec()),
            None => request,
        }
    }

    /// Build an authenticated request to the sandbox toolbox proxy.
    fn toolbox_request(
        &self,
        method: reqwest::Method,
        toolbox_base_url: &str,
        path: &str,
    ) -> reqwest::RequestBuilder {
        let url = format!("{toolbox_base_url}{path}");
        self.client
            .request(method, &url)
            .bearer_auth(self.daytona.api_key.expose_secret())
            .header("X-Daytona-Source", "moltis")
    }

    fn create_request(&self) -> Result<daytona::Request<daytona::Created>> {
        daytona::Image {
            image: self.daytona.image.as_deref(),
            target: self.daytona.target.as_deref(),
            language: self.daytona.language.as_deref(),
        }
        .request()
        .map_err(|e| Error::message(format!("daytona: invalid create request: {e}")))
    }

    async fn finish_creation(
        &self,
        operation: &daytona::Request<daytona::Created>,
        status: u16,
        body: &[u8],
    ) -> Result<(String, String, String)> {
        let created = operation
            .decode(status, body)
            .map_err(|error| match error {
                daytona::Error::MissingId => {
                    Error::message("daytona: missing id in create response")
                },
                _ => Error::message(format!("daytona: invalid create response: {error}")),
            })?;
        let id = daytona::SandboxId::new(&created.id)
            .map_err(|e| Error::message(format!("daytona: {e}")))?;
        match Self::toolbox_base_url(
            &self.daytona.api_url,
            id.as_str(),
            created.toolbox_proxy_url.as_deref(),
        ) {
            Ok(url) => Ok((created.id, url, created.workspace_dir)),
            Err(proxy_error) => {
                // Creation succeeded, but normal cleanup only sees registered sessions.
                if let Err(error) = self.delete_sandbox(id.as_str()).await {
                    warn!(daytona_id = id.as_str(), %error, "daytona: failed to delete sandbox after rejecting toolbox proxy");
                }
                Err(proxy_error)
            },
        }
    }

    /// Create a Daytona sandbox, returning (sandbox_id, toolbox_base_url, workspace_dir).
    async fn create_sandbox(&self) -> Result<(String, String, String)> {
        let operation = self.create_request()?;
        let resp = self
            .request(&operation)
            .timeout(Duration::from_secs(120))
            .send()
            .await
            .map_err(|e| Error::message(format!("daytona: failed to create sandbox: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::message(format!(
                "daytona: create sandbox failed (HTTP {status}): {text}"
            )));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| Error::message(format!("daytona: invalid create response: {e}")))?;
        self.finish_creation(&operation, status.as_u16(), &bytes)
            .await
    }

    /// Run a command via the toolbox API.
    async fn run_command(
        &self,
        toolbox_base_url: &str,
        command: &str,
        cwd: &str,
        opts: &ExecOpts,
    ) -> Result<ExecResult> {
        // The Daytona toolbox API combines stdout and stderr in the `result`
        // field. To separate them, wrap the command to redirect stderr to a
        // temp file, then read it back in a second call.
        let stderr_file = format!("/tmp/moltis-stderr-{}", uuid::Uuid::new_v4());
        // Base64-encode the command to avoid any shell metacharacter issues
        // (braces, parentheses, quotes, etc.) in the wrapper.
        let wrapped = Self::wrapped_command(command, &stderr_file);
        let timeout_secs = opts.timeout.as_secs().max(1);
        let mut body = serde_json::json!({
            "command": wrapped,
            "cwd": cwd,
            "timeout": timeout_secs,
        });
        if !opts.env.is_empty() {
            // Daytona's toolbox ExecuteRequest schema names command environment variables `envs`.
            body["envs"] = serde_json::Value::Object(Self::env_object(&opts.env));
        }

        let resp = self
            .toolbox_request(reqwest::Method::POST, toolbox_base_url, "/process/execute")
            .timeout(opts.timeout + Duration::from_secs(10))
            .json(&body)
            .send()
            .await
            .map_err(|e| Error::message(format!("daytona: command request failed: {e}")))?;

        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::message(format!(
                "daytona: command failed (HTTP {status}): {text}"
            )));
        }

        let data: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| Error::message(format!("daytona: invalid command response: {e}")))?;

        let exit_code = data["exitCode"].as_i64().unwrap_or(-1) as i32;
        let mut stdout = data["result"].as_str().unwrap_or("").to_string();

        // Retrieve stderr from the temp file.
        let stderr_body = serde_json::json!({
            "command": format!("cat {stderr_file} 2>/dev/null; rm -f {stderr_file}"),
            "cwd": "/",
            "timeout": 5,
        });
        let mut stderr = String::new();
        if let Ok(resp) = self
            .toolbox_request(reqwest::Method::POST, toolbox_base_url, "/process/execute")
            .timeout(Duration::from_secs(10))
            .json(&stderr_body)
            .send()
            .await
            && let Ok(data) = resp.json::<serde_json::Value>().await
        {
            stderr = data["result"].as_str().unwrap_or("").to_string();
        }

        stdout.truncate(stdout.floor_char_boundary(opts.max_output_bytes));
        stderr.truncate(stderr.floor_char_boundary(opts.max_output_bytes));

        Ok(ExecResult {
            stdout,
            stderr,
            exit_code,
        })
    }

    /// Upload a file to the sandbox via the toolbox API.
    async fn upload_file(&self, toolbox_base_url: &str, path: &str, content: &[u8]) -> Result<()> {
        let file_name: String = std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();
        let part = reqwest::multipart::Part::bytes(content.to_vec())
            .file_name(file_name)
            .mime_str("application/octet-stream")
            .map_err(|e| Error::message(format!("daytona: mime error: {e}")))?;

        let form = reqwest::multipart::Form::new().part("file", part);

        let resp = self
            .toolbox_request(reqwest::Method::POST, toolbox_base_url, "/files/upload")
            .query(&[("path", path)])
            .multipart(form)
            .send()
            .await
            .map_err(|e| Error::message(format!("daytona: file upload failed: {e}")))?;

        if !resp.status().is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::message(format!(
                "daytona: file upload failed: {text}"
            )));
        }

        Ok(())
    }

    /// Download a file from the sandbox via the toolbox API.
    async fn download_file(&self, toolbox_base_url: &str, path: &str) -> Result<Option<Vec<u8>>> {
        let resp = self
            .toolbox_request(reqwest::Method::GET, toolbox_base_url, "/files/download")
            .query(&[("path", path)])
            .send()
            .await
            .map_err(|e| Error::message(format!("daytona: file download failed: {e}")))?;

        if resp.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }

        if !resp.status().is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(Error::message(format!(
                "daytona: file download failed: {text}"
            )));
        }

        let bytes = resp
            .bytes()
            .await
            .map_err(|e| Error::message(format!("daytona: failed to read file bytes: {e}")))?;

        Ok(Some(bytes.to_vec()))
    }

    fn delete_request(sandbox_id: &str) -> Result<daytona::Request<()>> {
        let id = daytona::SandboxId::new(sandbox_id)
            .map_err(|e| Error::message(format!("daytona: {e}")))?;
        Ok(id.delete(daytona::Missing::BodyNotFound))
    }

    async fn delete_sandbox(&self, sandbox_id: &str) -> Result<()> {
        let operation = Self::delete_request(sandbox_id)?;
        let resp = self
            .request(&operation)
            .send()
            .await
            .map_err(|e| Error::message(format!("daytona: delete request failed: {e}")))?;
        let status = resp.status();
        let text = if status.is_success() {
            String::new()
        } else {
            resp.text().await.unwrap_or_default()
        };
        operation
            .decode(status.as_u16(), text.as_bytes())
            .map_err(|_| Error::message(format!("daytona: delete sandbox failed: {text}")))
    }

    /// Get the session state for a sandbox, or None.
    async fn session_state(&self, id: &SandboxId) -> Option<(String, String, String)> {
        self.active.read().await.get(&id.key).map(|s| {
            (
                s.sandbox_id.clone(),
                s.toolbox_base_url.clone(),
                s.workspace_dir.clone(),
            )
        })
    }
}

#[async_trait]
impl Sandbox for DaytonaSandbox {
    fn backend_name(&self) -> &'static str {
        "daytona"
    }

    fn is_real(&self) -> bool {
        true
    }

    fn provides_fs_isolation(&self) -> bool {
        true
    }

    fn is_isolated(&self) -> bool {
        true
    }

    fn workspace_dir(&self) -> &str {
        DAYTONA_WORKSPACE
    }

    async fn workspace_dir_for(&self, id: &SandboxId) -> String {
        self.session_state(id)
            .await
            .map(|(_, _, workspace_dir)| workspace_dir)
            .unwrap_or_else(|| DAYTONA_WORKSPACE.to_string())
    }

    async fn ensure_ready(&self, id: &SandboxId, _image_override: Option<&str>) -> Result<()> {
        if self.session_state(id).await.is_some() {
            return Ok(());
        }
        let permit = self.creation_permit(id).await;
        let _permit = permit
            .acquire_owned()
            .await
            .map_err(|e| Error::message(format!("daytona: sandbox creation permit closed: {e}")))?;
        if self.session_state(id).await.is_some() {
            return Ok(());
        }

        info!(%id, "daytona: creating sandbox");

        let (sandbox_id, toolbox_base_url, workspace_dir) = self.create_sandbox().await?;

        info!(%id, daytona_id = sandbox_id, workspace = workspace_dir, "daytona: sandbox ready");

        self.active
            .write()
            .await
            .insert(id.key.clone(), DaytonaSession {
                sandbox_id,
                toolbox_base_url,
                workspace_dir,
            });

        Ok(())
    }

    async fn exec(&self, id: &SandboxId, command: &str, opts: &ExecOpts) -> Result<ExecResult> {
        let (_, toolbox_base_url, workspace_dir) = self
            .session_state(id)
            .await
            .ok_or_else(|| Error::message(format!("daytona: no active sandbox for {id}")))?;

        // Map the generic /home/sandbox to the actual Daytona workspace dir.
        let cwd = Self::translate_working_dir(
            opts.working_dir.as_ref().and_then(|p| p.to_str()),
            &workspace_dir,
        );

        self.run_command(&toolbox_base_url, command, &cwd, opts)
            .await
    }

    async fn read_file(
        &self,
        id: &SandboxId,
        file_path: &str,
        max_bytes: u64,
    ) -> Result<SandboxReadResult> {
        let (_, toolbox_base_url, _) = self
            .session_state(id)
            .await
            .ok_or_else(|| Error::message(format!("daytona: no active sandbox for {id}")))?;

        match self.download_file(&toolbox_base_url, file_path).await? {
            None => Ok(SandboxReadResult::NotFound),
            Some(bytes) => {
                if bytes.len() as u64 > max_bytes {
                    Ok(SandboxReadResult::TooLarge(bytes.len() as u64))
                } else {
                    Ok(SandboxReadResult::Ok(bytes))
                }
            },
        }
    }

    async fn write_file(
        &self,
        id: &SandboxId,
        file_path: &str,
        content: &[u8],
    ) -> Result<Option<serde_json::Value>> {
        let (_, toolbox_base_url, _) = self
            .session_state(id)
            .await
            .ok_or_else(|| Error::message(format!("daytona: no active sandbox for {id}")))?;

        // Ensure parent directory exists.
        if let Some(parent) = std::path::Path::new(file_path).parent()
            && let Some(parent_str) = parent.to_str()
        {
            let mkdir_opts = ExecOpts {
                timeout: Duration::from_secs(10),
                ..Default::default()
            };
            let _ = self
                .run_command(
                    &toolbox_base_url,
                    &format!("mkdir -p '{}'", parent_str.replace('\'', "'\\''")),
                    "/",
                    &mkdir_opts,
                )
                .await;
        }

        self.upload_file(&toolbox_base_url, file_path, content)
            .await?;

        Ok(None)
    }

    async fn cleanup(&self, id: &SandboxId) -> Result<()> {
        let permit = self.existing_creation_permit(id).await;
        let _permit = match permit {
            Some(permit) => Some(permit.acquire_owned().await.map_err(|e| {
                Error::message(format!("daytona: sandbox creation permit closed: {e}"))
            })?),
            None => None,
        };
        let session = self.active.write().await.remove(&id.key);
        self.creation_permits.write().await.remove(&id.key);
        if let Some(session) = session {
            debug!(%id, daytona_id = session.sandbox_id, "daytona: deleting sandbox");
            if let Err(e) = self.delete_sandbox(&session.sandbox_id).await {
                warn!(%id, error = %e, "daytona: sandbox deletion failed during cleanup");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use crate::{
        exec::ExecOpts,
        sandbox::{
            daytona::{DaytonaSandbox, DaytonaSandboxConfig},
            types::{Sandbox, SandboxConfig, SandboxId},
        },
    };

    #[tokio::test]
    async fn image_wire_and_untrusted_receipts() {
        let sandbox = DaytonaSandbox::new(SandboxConfig::default(), DaytonaSandboxConfig {
            api_url: "http://127.0.0.1:0/api".into(),
            image: Some("rust".into()),
            target: Some("us".into()),
            language: Some("python".into()),
            ..Default::default()
        });
        let op = sandbox.create_request().unwrap();
        let request = sandbox.request(&op).build().unwrap();
        assert_eq!(request.method(), reqwest::Method::POST);
        assert_eq!(request.url().as_str(), "http://127.0.0.1:0/api/sandbox");
        assert_eq!(request.headers()["X-Daytona-Source"], "moltis");
        assert_eq!(request.headers()["content-type"], "application/json");
        let body: serde_json::Value =
            serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"image":"rust","target":"us","labels":{"code-toolbox-language":"python"}})
        );
        let created = async |body: &[u8]| sandbox.finish_creation(&op, 201, body).await;
        assert_eq!(
            created(br#"{"id":"s-1"}"#).await.unwrap(),
            (
                "s-1".into(),
                "http://127.0.0.1:0/api/toolbox/s-1/toolbox".into(),
                "/home/daytona".into()
            )
        );
        assert_eq!(
            created(br#"{"id":"a","info":{"projectDir":false,"homeDir":"home"}}"#)
                .await
                .unwrap()
                .2,
            "home"
        );
        assert_eq!(
            created(br#"{"id":"a","info":{"projectDir":"proj","homeDir":"home"}}"#)
                .await
                .unwrap()
                .2,
            "proj"
        );
        for invalid in ["{}", "null", "bad", r#"{"id":5}"#, r#"{"id":"../x"}"#] {
            assert!(created(invalid.as_bytes()).await.is_err());
        }
        assert!(
            sandbox
                .finish_creation(&op, 403, br#"{"id":"a"}"#)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn rejected_proxy_deletes_only_the_new_sandbox_and_keeps_the_original_error() {
        use tokio::{
            io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
            net::TcpListener,
            time::{Duration, timeout},
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut sandbox = DaytonaSandbox::new(SandboxConfig::default(), DaytonaSandboxConfig {
            api_url: format!("http://{}/api", listener.local_addr().unwrap()),
            ..Default::default()
        });
        sandbox.client = reqwest::Client::builder().no_proxy().build().unwrap();
        let op = sandbox.create_request().unwrap();
        for (proxy, expected, status) in [
            ("https://evil.example", "not trusted", "204 No Content"),
            ("malformed", "invalid toolbox proxy URL", "403 Forbidden"),
        ] {
            let receipt =
                serde_json::to_vec(&serde_json::json!({"id":"new-1","toolboxProxyUrl":proxy}))
                    .unwrap();
            let receive_delete = async {
                let (socket, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(socket);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                assert_eq!(line, "DELETE /api/sandbox/new-1 HTTP/1.1\r\n");
                while line != "\r\n" {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                }
                let response =
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                reader
                    .get_mut()
                    .write_all(response.as_bytes())
                    .await
                    .unwrap();
            };
            let (result, ()) = timeout(Duration::from_secs(5), async {
                tokio::join!(sandbox.finish_creation(&op, 201, &receipt), receive_delete)
            })
            .await
            .unwrap();
            let error = result.unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn delete_preserves_body_based_absence_policy() {
        let op = DaytonaSandbox::delete_request("s_1").unwrap();
        assert_eq!(op.path(), "/sandbox/s_1");
        assert_eq!(op.method(), moonkit_daytona::Method::Delete);
        assert!(op.body().is_none());
        assert!(op.decode(204, b"").is_ok());
        assert!(op.decode(409, b"sandbox not found").is_ok());
        assert!(op.decode(404, b"Not Found").is_err());
        assert!(op.decode(403, b"denied").is_err());
        assert!(DaytonaSandbox::delete_request("s%2F1").is_err());
    }

    #[test]
    fn test_daytona_sandbox_backend_name() {
        let sandbox =
            DaytonaSandbox::new(SandboxConfig::default(), DaytonaSandboxConfig::default());
        assert_eq!(sandbox.backend_name(), "daytona");
        assert!(sandbox.is_real());
        assert!(sandbox.provides_fs_isolation());
        assert!(sandbox.is_isolated());
    }

    #[tokio::test]
    async fn test_daytona_config_defaults() {
        let config = DaytonaSandboxConfig::default();
        assert_eq!(config.api_url, "https://app.daytona.io/api");
        assert!(config.target.is_none());
        assert!(config.image.is_none());
        assert!(config.language.is_none());
        let sandbox = DaytonaSandbox::new(SandboxConfig::default(), config);
        let op = sandbox.create_request().unwrap();
        assert_eq!(op.body(), Some(b"{}".as_slice()));
        assert!(
            sandbox
                .finish_creation(&op, 200, b"{}")
                .await
                .unwrap_err()
                .to_string()
                .contains("missing id in create response")
        );
    }

    #[test]
    fn test_translate_working_dir_preserves_workspace_subdirectory() {
        assert_eq!(
            DaytonaSandbox::translate_working_dir(
                Some("/home/sandbox/myproject/src"),
                "/workspace/custom",
            ),
            "/workspace/custom/myproject/src"
        );
        assert_eq!(
            DaytonaSandbox::translate_working_dir(Some("/home/sandbox"), "/workspace/custom"),
            "/workspace/custom"
        );
        assert_eq!(
            DaytonaSandbox::translate_working_dir(Some("/tmp/build"), "/workspace/custom"),
            "/tmp/build"
        );
        assert_eq!(
            DaytonaSandbox::translate_working_dir(None, "/workspace/custom"),
            "/workspace/custom"
        );
    }

    #[test]
    fn test_env_object_includes_exec_env() {
        let env = DaytonaSandbox::env_object(&[
            ("API_TOKEN".to_string(), "secret-value".to_string()),
            ("SESSION_ID".to_string(), "abc123".to_string()),
        ]);

        assert_eq!(
            env.get("API_TOKEN").and_then(serde_json::Value::as_str),
            Some("secret-value")
        );
        assert_eq!(
            env.get("SESSION_ID").and_then(serde_json::Value::as_str),
            Some("abc123")
        );
    }

    #[test]
    fn test_toolbox_base_url_prefers_proxy_url() {
        assert_eq!(
            DaytonaSandbox::toolbox_base_url(
                "https://app.daytona.io/api",
                "sandbox-123",
                Some("https://proxy.app-eu.daytona.io/toolbox/"),
            )
            .unwrap(),
            "https://proxy.app-eu.daytona.io/toolbox/sandbox-123"
        );
        assert_eq!(
            DaytonaSandbox::toolbox_base_url("https://app.daytona.io/api", "sandbox-123", None)
                .unwrap(),
            "https://app.daytona.io/api/toolbox/sandbox-123/toolbox"
        );
    }

    #[test]
    fn test_toolbox_base_url_rejects_untrusted_proxy_url() {
        let err = DaytonaSandbox::toolbox_base_url(
            "https://app.daytona.io/api",
            "sandbox-123",
            Some("https://attacker.example/toolbox/"),
        )
        .unwrap_err();

        assert!(err.to_string().contains("not trusted"));
    }

    #[test]
    fn test_toolbox_base_url_rejects_insecure_proxy_url() {
        let err = DaytonaSandbox::toolbox_base_url(
            "https://app.daytona.io/api",
            "sandbox-123",
            Some("http://proxy.app-eu.daytona.io/toolbox/"),
        )
        .unwrap_err();

        assert!(err.to_string().contains("must use https"));
    }

    #[test]
    fn test_wrapped_command_guards_base64_decode_failure() {
        let wrapped = DaytonaSandbox::wrapped_command("echo '; } weird'", "/tmp/stderr.log");

        assert!(wrapped.contains("base64 -d > \"$decoded\"; status=$?;"));
        assert!(wrapped.contains("if [ \"$status\" -ne 0 ]; then"));
        assert!(wrapped.contains("sh \"$decoded\" 2>/tmp/stderr.log"));
        assert!(!wrapped.contains("eval"));
    }

    #[tokio::test]
    async fn test_no_active_sandbox_returns_error() {
        let sandbox =
            DaytonaSandbox::new(SandboxConfig::default(), DaytonaSandboxConfig::default());
        let id = SandboxId {
            scope: crate::sandbox::types::SandboxScope::Session,
            key: "test".into(),
        };
        let opts = ExecOpts::default();
        let result = sandbox.exec(&id, "echo hello", &opts).await;
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("no active sandbox")
        );
    }
}
