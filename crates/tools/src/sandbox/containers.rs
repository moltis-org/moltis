//! Container image and container lifecycle management.

use std::collections::HashSet;

use {
    serde::{Deserialize, Serialize},
    sha2::{Digest, Sha256},
    tracing::warn,
};

#[cfg(any(target_os = "macos", test))]
use super::types::{APPLE_CONTAINER_SAFE_WORKDIR, ResourceLimits};
use {
    super::types::{
        GO_TOOL_INSTALLS, GOGCLI_MODULE_PATH, GOGCLI_VERSION, SANDBOX_HOME_DIR,
        canonical_sandbox_packages,
    },
    crate::error::{Error, Result},
};

/// Packages superseded by NodeSource's `nodejs` (which bundles npm).
/// Only filtered when `nodejs` is in the package list.
const NODESOURCE_SUPERSEDED_PACKAGES: &[&str] = &["npm"];

/// Packages installed from third-party repos that must be excluded from the
/// main `apt-get install` (they are installed by their own repo setup block).
const THIRD_PARTY_REPO_PACKAGES: &[&str] = &["gh"];

pub(crate) fn sandbox_image_dockerfile(base: &str, packages: &[String]) -> String {
    let canonical = canonical_sandbox_packages(packages);
    let has_nodejs = canonical.iter().any(|p| p == "nodejs");
    let has_gh = canonical.iter().any(|p| p == "gh");
    let pkg_list: Vec<&str> = canonical
        .iter()
        .map(String::as_str)
        .filter(|p| !has_nodejs || !NODESOURCE_SUPERSEDED_PACKAGES.contains(p))
        .filter(|p| !THIRD_PARTY_REPO_PACKAGES.contains(p))
        .collect();
    let pkg_str = pkg_list.join(" ");

    // If nodejs is requested, bootstrap curl+gnupg, add the NodeSource 22.x
    // repo, then let the main apt-get install pick up nodejs v22 (bundles npm).
    let nodesource_setup = if has_nodejs {
        "RUN apt-get update -qq \
&& apt-get install -y -qq curl gnupg \
&& install -m 0755 -d /etc/apt/keyrings \
&& curl -fsSL https://deb.nodesource.com/gpgkey/nodesource-repo.gpg.key \
   | gpg --dearmor -o /etc/apt/keyrings/nodesource.gpg \
&& echo \"deb [signed-by=/etc/apt/keyrings/nodesource.gpg] https://deb.nodesource.com/node_22.x nodistro main\" \
   > /etc/apt/sources.list.d/nodesource.list \
&& rm -rf /var/lib/apt/lists/*\n"
    } else {
        ""
    };

    // If gh (GitHub CLI) is requested, add the GitHub apt repository.
    let gh_setup = if has_gh {
        "RUN apt-get update -qq \
&& apt-get install -y -qq curl gnupg \
&& install -m 0755 -d /etc/apt/keyrings \
&& curl -fsSL https://cli.github.com/packages/githubcli-archive-keyring.gpg \
   -o /etc/apt/keyrings/githubcli-archive-keyring.gpg \
&& chmod go+r /etc/apt/keyrings/githubcli-archive-keyring.gpg \
&& echo \"deb [arch=$(dpkg --print-architecture) signed-by=/etc/apt/keyrings/githubcli-archive-keyring.gpg] https://cli.github.com/packages stable main\" \
   > /etc/apt/sources.list.d/github-cli.list \
&& apt-get update -qq && apt-get install -y -qq gh \
&& rm -rf /var/lib/apt/lists/*\n"
    } else {
        ""
    };

    // Build additional `go install` commands for bundled CLI tools.
    let extra_go_installs: String = GO_TOOL_INSTALLS
        .iter()
        .map(|(module, version, _bin)| {
            format!("        && GOBIN=/usr/local/bin go install {module}@{version} \\\n")
        })
        .collect();

    format!(
        "FROM {base}\n\
{nodesource_setup}\
{gh_setup}\
RUN apt-get update -qq && apt-get install -y -qq {pkg_str} \
    && mkdir -p {SANDBOX_HOME_DIR}\n\
RUN if command -v corepack >/dev/null 2>&1; then corepack enable; fi\n\
RUN if command -v go >/dev/null 2>&1; then \
        GOBIN=/usr/local/bin go install {GOGCLI_MODULE_PATH}@{GOGCLI_VERSION} \
        && ln -sf /usr/local/bin/gog /usr/local/bin/gogcli \\\n\
{extra_go_installs}\
        ; \
    fi\n\
RUN curl -fsSL https://mise.jdx.dev/install.sh | sh \
    && echo 'export PATH=\"$HOME/.local/bin:$PATH\"' >> /etc/profile.d/mise.sh\n\
ENV HOME={SANDBOX_HOME_DIR}\n\
ENV PATH={SANDBOX_HOME_DIR}/.local/bin:/root/.local/bin:$PATH\n\
WORKDIR {SANDBOX_HOME_DIR}\n"
    )
}

#[cfg(any(target_os = "macos", test))]
const APPLE_CONTAINER_FALLBACK_SLEEP_SECONDS: u64 = 2_147_483_647;

#[cfg(any(target_os = "macos", test))]
fn apple_container_wrap_shell_command(shell_command: String) -> String {
    format!("mkdir -p {SANDBOX_HOME_DIR} && {shell_command}")
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn apple_container_bootstrap_command() -> String {
    apple_container_wrap_shell_command(format!(
        "if command -v gnusleep >/dev/null 2>&1; then exec gnusleep infinity; else exec sleep {APPLE_CONTAINER_FALLBACK_SLEEP_SECONDS}; fi"
    ))
}

#[cfg(all(target_os = "macos", test))]
pub(crate) fn apple_container_run_args(
    name: &str,
    image: &str,
    tz: Option<&str>,
    volumes: &[String],
    resource_limits: &ResourceLimits,
) -> Result<Vec<String>> {
    apple_container_run_args_with_network(name, image, tz, volumes, resource_limits, &[], &[])
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn apple_container_run_args_with_network(
    name: &str,
    image: &str,
    tz: Option<&str>,
    volumes: &[String],
    resource_limits: &ResourceLimits,
    proxy_env: &[(String, String)],
    dns_servers: &[String],
) -> Result<Vec<String>> {
    validate_apple_container_resource_limits(resource_limits)?;

    let mut args = vec![
        "run".to_string(),
        "-d".to_string(),
        "--name".to_string(),
        name.to_string(),
        "--workdir".to_string(),
        APPLE_CONTAINER_SAFE_WORKDIR.to_string(),
    ];

    if let Some(tz) = tz {
        args.extend(["-e".to_string(), format!("TZ={tz}")]);
    }
    for (key, value) in proxy_env {
        args.extend(["-e".to_string(), format!("{key}={value}")]);
    }
    for dns in dns_servers {
        args.extend(["--dns".to_string(), dns.clone()]);
    }
    if let Some(ref memory) = resource_limits.memory_limit {
        args.extend(["--memory".to_string(), memory.clone()]);
    }
    if let Some(cpus) = resource_limits.cpu_quota {
        args.extend(["--cpus".to_string(), cpus.to_string()]);
    }
    if let Some(pids) = resource_limits.pids_max {
        args.extend(["--ulimit".to_string(), format!("nproc={pids}")]);
    }
    for volume in volumes {
        args.extend(["--volume".to_string(), volume.to_string()]);
    }

    args.push(image.to_string());
    args.extend([
        "sh".to_string(),
        "-c".to_string(),
        apple_container_bootstrap_command(),
    ]);
    Ok(args)
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn validate_apple_container_resource_limits(
    resource_limits: &ResourceLimits,
) -> Result<()> {
    let Some(cpus) = resource_limits.cpu_quota else {
        return Ok(());
    };
    let valid = cpus.is_finite()
        && cpus >= 1.0
        && cpus.fract() == 0.0
        && cpus.to_string().parse::<i64>().is_ok();
    if !valid {
        return Err(Error::message(format!(
            "Apple Container requires cpu_quota to be a positive whole number, got {cpus}"
        )));
    }
    Ok(())
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn apple_container_exec_args(name: &str, shell_command: String) -> Vec<String> {
    vec![
        "exec".to_string(),
        "--workdir".to_string(),
        APPLE_CONTAINER_SAFE_WORKDIR.to_string(),
        name.to_string(),
        "sh".to_string(),
        "-c".to_string(),
        apple_container_wrap_shell_command(shell_command),
    ]
}

pub(crate) fn container_exec_shell_args(
    cli: &str,
    container_name: &str,
    shell_command: String,
) -> Vec<String> {
    #[cfg(any(target_os = "macos", test))]
    if cli == "container" {
        return apple_container_exec_args(container_name, shell_command);
    }

    #[cfg(not(any(target_os = "macos", test)))]
    let _ = cli;

    vec![
        "exec".to_string(),
        container_name.to_string(),
        "sh".to_string(),
        "-c".to_string(),
        shell_command,
    ]
}

/// Compute the content-hash tag for a pre-built sandbox image.
/// Pure function — independent of any specific container CLI.
pub fn sandbox_image_tag(repo: &str, base: &str, packages: &[String]) -> String {
    let dockerfile = sandbox_image_dockerfile(base, packages);
    let digest = Sha256::digest(dockerfile.as_bytes());
    format!("{repo}:{digest:x}")
}

pub(crate) fn is_sandbox_image_tag(tag: &str) -> bool {
    let Some((repo, image_tag)) = tag.split_once(':') else {
        return false;
    };
    if repo.is_empty()
        || image_tag.is_empty()
        || repo.starts_with('-')
        || image_tag.starts_with('-')
        || !repo.ends_with("-sandbox")
    {
        return false;
    }
    repo.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
        && image_tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Return the deterministic image tag for the current sandbox config when the
/// requested image points to a local pre-built sandbox repository.
///
/// This allows recover-on-demand behavior when users delete local pre-built
/// images from the UI while Moltis is still running.
pub(crate) fn rebuildable_sandbox_image_tag(
    requested_image: &str,
    image_repo: &str,
    base_image: &str,
    packages: &[String],
) -> Option<String> {
    if packages.is_empty() {
        return None;
    }
    if !requested_image.starts_with(&format!("{image_repo}:")) {
        return None;
    }
    Some(sandbox_image_tag(image_repo, base_image, packages))
}

/// OCI-compatible CLI binaries that use Docker-format commands
/// (`image ls`, `ps`, `system df`, etc.).
pub(crate) const OCI_COMPATIBLE_CLIS: &[&str] = &["docker", "podman"];

const MAX_CONTAINER_NAME_LEN: usize = 128;
const MAX_IMAGE_REF_LEN: usize = 255;

/// Validate that a container name is a safe OCI / Apple Container identifier
/// (starts with ASCII alphanumeric, contains only `[A-Za-z0-9_.-]`, bounded length).
pub fn is_valid_container_name(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_CONTAINER_NAME_LEN {
        return false;
    }
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn validate_container_name(name: &str) -> Result<String> {
    if !is_valid_container_name(name) {
        return Err(Error::message(format!("invalid container name: {name}")));
    }
    Ok(name.to_string())
}

fn validate_image_ref(tag: &str) -> Result<String> {
    if tag.is_empty() || tag.len() > MAX_IMAGE_REF_LEN || tag.contains("..") {
        return Err(Error::message(format!("invalid image reference: {tag}")));
    }
    let mut bytes = tag.bytes();
    let valid = bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
        && bytes.all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/' | b':' | b'@')
        });
    if !valid {
        return Err(Error::message(format!("invalid image reference: {tag}")));
    }
    Ok(tag.to_string())
}

/// Check whether a container image exists locally.
/// `cli` is the container CLI binary (e.g. `"docker"`, `"podman"`, or `"container"`).
pub(crate) async fn sandbox_image_exists(cli: &str, tag: &str) -> bool {
    let Ok(validated_tag) = validate_image_ref(tag) else {
        return false;
    };
    tokio::process::Command::new(cli)
        .args(["image", "inspect", "--", &validated_tag])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .is_ok_and(|s| s.success())
}

/// Information about a locally cached sandbox image.
#[derive(Debug, Clone)]
pub struct SandboxImage {
    pub tag: String,
    pub size: String,
    pub created: String,
}

/// List all local `<instance>-sandbox:*` images across available container CLIs.
pub async fn list_sandbox_images() -> Result<Vec<SandboxImage>> {
    list_images_matching(is_sandbox_image_tag).await
}

pub async fn list_moltis_images(extra_repositories: &[String]) -> Result<Vec<SandboxImage>> {
    list_images_matching(|tag| {
        is_sandbox_image_tag(tag) || extra_repositories.iter().any(|repo| tag.starts_with(repo))
    })
    .await
}

async fn list_images_matching(matches_tag: impl Fn(&str) -> bool) -> Result<Vec<SandboxImage>> {
    let mut images = Vec::new();
    let mut seen = HashSet::new();

    // Docker/Podman: both support --format with Go templates.
    for cli in OCI_COMPATIBLE_CLIS {
        if !is_cli_available(cli) {
            continue;
        }
        let output = tokio::process::Command::new(cli)
            .args([
                "image",
                "ls",
                "--format",
                "{{.Repository}}:{{.Tag}}\t{{.Size}}\t{{.CreatedSince}}",
            ])
            .output()
            .await?;
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let parts: Vec<&str> = line.splitn(3, '\t').collect();
                if parts.len() != 3 {
                    continue;
                }
                // Podman prefixes local repos with "localhost/"; normalize.
                let tag = parts[0].strip_prefix("localhost/").unwrap_or(parts[0]);
                if matches_tag(tag) && seen.insert(tag.to_string()) {
                    images.push(SandboxImage {
                        tag: tag.to_string(),
                        size: parts[1].to_string(),
                        created: parts[2].to_string(),
                    });
                }
            }
        }
    }

    // Apple Container: fixed table output (NAME  TAG  DIGEST), no --format.
    // Parse the table, then use `image inspect` JSON for metadata.
    if is_cli_available("container") {
        let output = tokio::process::Command::new("container")
            .args(["image", "ls"])
            .output()
            .await?;
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines().skip(1) {
                // Columns are whitespace-separated: NAME TAG DIGEST
                let cols: Vec<&str> = line.split_whitespace().collect();
                if cols.len() >= 2 {
                    let tag = format!("{}:{}", cols[0], cols[1]);
                    if !matches_tag(&tag) {
                        continue;
                    }
                    if !seen.insert(tag.clone()) {
                        continue;
                    }
                    // Fetch size and created from inspect JSON.
                    let (size, created) = inspect_apple_container_image(&tag).await;
                    images.push(SandboxImage { tag, size, created });
                }
            }
        }
    }

    Ok(images)
}

/// Extract size and created timestamp from Apple Container `image inspect` JSON.
async fn inspect_apple_container_image(tag: &str) -> (String, String) {
    let fallback = ("—".to_string(), "—".to_string());
    let Ok(validated_tag) = validate_image_ref(tag) else {
        return fallback;
    };
    let output = tokio::process::Command::new("container")
        .args(["image", "inspect", "--", &validated_tag])
        .output()
        .await;
    let Ok(output) = output else {
        return fallback;
    };
    if !output.status.success() {
        return fallback;
    }
    let Ok(json): std::result::Result<serde_json::Value, _> =
        serde_json::from_slice(&output.stdout)
    else {
        return fallback;
    };
    let entry = json.as_array().and_then(|a| a.first());
    let Some(entry) = entry else {
        return fallback;
    };
    let created = entry
        .pointer("/index/annotations/org.opencontainers.image.created")
        .and_then(|v| v.as_str())
        .unwrap_or("—")
        .to_string();
    let size = entry
        .pointer("/variants/0/size")
        .and_then(|v| v.as_u64())
        .map(format_bytes)
        .unwrap_or_else(|| "—".to_string());
    (size, created)
}

/// Format a byte count as a human-readable string (e.g. "361 MB").
pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    if bytes >= GB {
        format!("{:.1} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.0} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.0} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} B")
    }
}

/// Remove a specific `<instance>-sandbox:*` image.
pub async fn remove_sandbox_image(tag: &str) -> Result<()> {
    if !is_sandbox_image_tag(tag) {
        return Err(Error::message(format!(
            "refusing to remove non-sandbox image: {tag}"
        )));
    }
    // Resolve against locally installed sandbox images reported by the runtime
    // instead of forwarding caller-supplied strings directly to container CLIs.
    let normalized_tag = tag.strip_prefix("localhost/").unwrap_or(tag);
    let Some(installed) = list_sandbox_images()
        .await?
        .into_iter()
        .find(|img| img.tag == normalized_tag)
    else {
        return Ok(());
    };
    remove_verified_sandbox_image(&installed.tag).await
}

async fn remove_verified_sandbox_image(tag: &str) -> Result<()> {
    let validated_tag = validate_image_ref(tag)?;
    // OCI-compatible CLIs (docker, podman) + Apple Container.
    let all_clis: Vec<&str> = OCI_COMPATIBLE_CLIS
        .iter()
        .copied()
        .chain(std::iter::once("container"))
        .collect();
    for cli in &all_clis {
        if !is_cli_available(cli) {
            continue;
        }
        if sandbox_image_exists(cli, &validated_tag).await {
            // Apple Container uses `image delete`, Docker/Podman use `image rm`.
            let subcmd = if *cli == "container" {
                "delete"
            } else {
                "rm"
            };
            let output = tokio::process::Command::new(cli)
                .args(["image", subcmd, "--", &validated_tag])
                .output()
                .await?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(Error::message(format!(
                    "{cli} image {subcmd} failed for {validated_tag}: {}",
                    stderr.trim()
                )));
            }
        }
    }
    Ok(())
}

/// Remove all local `<instance>-sandbox:*` images.
pub async fn clean_sandbox_images() -> Result<usize> {
    let images = list_sandbox_images().await?;
    let count = images.len();
    for img in &images {
        remove_verified_sandbox_image(&img.tag).await?;
    }
    Ok(count)
}

// ── Running container management ─────────────────────────────────────────────

/// State of a running/stopped container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContainerRunState {
    Running,
    Stopped,
    Exited,
    Unknown,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum AppleContainerState {
    Running,
    Stopped,
    Exited,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum AppleContainerStatus {
    Legacy(AppleContainerState),
    Current { state: AppleContainerState },
}

impl AppleContainerStatus {
    fn run_state(&self) -> ContainerRunState {
        match self {
            Self::Legacy(state) | Self::Current { state } => match state {
                AppleContainerState::Running => ContainerRunState::Running,
                AppleContainerState::Stopped => ContainerRunState::Stopped,
                AppleContainerState::Exited => ContainerRunState::Exited,
                AppleContainerState::Unknown => ContainerRunState::Unknown,
            },
        }
    }
}

fn apple_container_run_state(entry: &serde_json::Value) -> Option<ContainerRunState> {
    let status =
        serde_json::from_value::<AppleContainerStatus>(entry.get("status")?.clone()).ok()?;
    Some(status.run_state())
}

/// Which container backend manages this container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ContainerBackend {
    AppleContainer,
    Docker,
    Podman,
}

/// A container managed by moltis (running, stopped, or exited).
#[derive(Debug, Clone, Serialize)]
pub struct RunningContainer {
    pub name: String,
    pub image: String,
    pub state: ContainerRunState,
    pub backend: ContainerBackend,
    pub cpus: Option<u32>,
    pub memory_mb: Option<u64>,
    pub started: Option<String>,
    pub addr: Option<String>,
}

/// Containers that failed removal but are no longer truly present in the
/// runtime. These ghosts appear in `container list` after a failed
/// `container rm -f` and cannot be deleted until the daemon restarts.
/// Filtering them out of list results gives the UI a consistent view.
static ZOMBIE_CONTAINERS: std::sync::LazyLock<std::sync::RwLock<HashSet<String>>> =
    std::sync::LazyLock::new(|| std::sync::RwLock::new(HashSet::new()));

pub(crate) fn mark_zombie(name: &str) {
    if let Ok(mut set) = ZOMBIE_CONTAINERS.write() {
        set.insert(name.to_string());
    }
}

pub(crate) fn unmark_zombie(name: &str) {
    if let Ok(mut set) = ZOMBIE_CONTAINERS.write() {
        set.remove(name);
    }
}

pub(crate) fn clear_zombies() {
    if let Ok(mut set) = ZOMBIE_CONTAINERS.write() {
        set.clear();
    }
}

pub(crate) fn is_zombie(name: &str) -> bool {
    ZOMBIE_CONTAINERS
        .read()
        .map(|set| set.contains(name))
        .unwrap_or(false)
}

/// List all containers whose name starts with `container_prefix`.
///
/// Queries both Apple Container and Docker backends when available,
/// merging results with the appropriate backend label.
pub async fn list_running_containers(container_prefix: &str) -> Result<Vec<RunningContainer>> {
    list_running_containers_for_prefixes(&[container_prefix.to_string()]).await
}

struct ContainerListOutcome {
    containers: Vec<RunningContainer>,
    queried_any: bool,
    last_error: Option<String>,
}

fn resolve_managed_container_from_outcome(
    outcome: ContainerListOutcome,
    name: &str,
) -> Result<Option<String>> {
    if let Some(found) = outcome
        .containers
        .into_iter()
        .find(|container| container.name == name)
    {
        return Ok(Some(found.name));
    }
    if let Some(err) = outcome.last_error {
        return Err(Error::message(err));
    }
    if !outcome.queried_any {
        return Err(Error::message(
            "no container runtime available to list containers",
        ));
    }
    Ok(None)
}

pub async fn list_running_containers_for_prefixes(
    prefixes: &[String],
) -> Result<Vec<RunningContainer>> {
    Ok(list_running_containers_inner(prefixes).await.containers)
}

/// Look up a managed container name across available container runtimes.
///
/// Unlike [`list_running_containers_for_prefixes`], this returns an error when
/// the container is not found and any available container runtime failed to
/// list (or no container runtime was available), so callers never mistake a
/// daemon failure for a confirmed absence.
pub async fn find_managed_container_name(
    prefixes: &[String],
    name: &str,
) -> Result<Option<String>> {
    let outcome = list_running_containers_inner(prefixes).await;
    resolve_managed_container_from_outcome(outcome, name)
}

async fn list_running_containers_inner(prefixes: &[String]) -> ContainerListOutcome {
    let mut containers = Vec::new();
    let mut seen = HashSet::new();
    let mut queried_any = false;
    let mut last_error: Option<String> = None;

    // Apple Container: `container list --all --format json` outputs a JSON array.
    // Each element has nested fields: configuration.id, status,
    // configuration.image.reference, configuration.resources, networks[].
    if is_cli_available("container") {
        let output = tokio::process::Command::new("container")
            .args(["list", "--all", "--format", "json"])
            .output()
            .await;
        match output {
            Ok(output) if output.status.success() => {
                queried_any = true;
                let stdout = String::from_utf8_lossy(&output.stdout);
                let entries: Vec<serde_json::Value> =
                    serde_json::from_str(&stdout).unwrap_or_default();
                for entry in entries {
                    let name = entry
                        .pointer("/configuration/id")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    if !prefixes.iter().any(|prefix| {
                        super::container_name::has_apple_container_prefix(name, prefix)
                            || name.starts_with(prefix)
                    }) || !seen.insert(name.to_string())
                    {
                        continue;
                    }
                    let state =
                        apple_container_run_state(&entry).unwrap_or(ContainerRunState::Unknown);
                    let image = entry
                        .pointer("/configuration/image/reference")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let cpus = entry
                        .pointer("/configuration/resources/cpus")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as u32);
                    let memory_mb = entry
                        .pointer("/configuration/resources/memoryInBytes")
                        .and_then(|v| v.as_u64())
                        .map(|v| v / (1024 * 1024));
                    // startedDate is a Core Foundation absolute time (seconds since 2001-01-01).
                    // Store as unix timestamp string; the frontend formats for display.
                    let started = entry
                        .pointer("/status/startedDate")
                        .and_then(|v| v.as_str())
                        .map(String::from)
                        .or_else(|| {
                            entry
                                .get("startedDate")
                                .and_then(|v| v.as_f64())
                                .map(|cf_timestamp| {
                                    // Legacy CF absolute time epoch: 2001-01-01T00:00:00Z = 978307200 unix seconds.
                                    let unix_secs = cf_timestamp as i64 + 978_307_200;
                                    unix_secs.to_string()
                                })
                        });
                    let addr = entry
                        .pointer("/status/networks/0/ipv4Address")
                        .or_else(|| entry.pointer("/networks/0/ipv4Address"))
                        .and_then(|v| v.as_str())
                        .map(String::from);

                    containers.push(RunningContainer {
                        name: name.to_string(),
                        image,
                        state,
                        backend: ContainerBackend::AppleContainer,
                        cpus,
                        memory_mb,
                        started,
                        addr,
                    });
                }
            },
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                last_error = Some(format!("container list failed: {}", stderr.trim()));
            },
            Err(e) => {
                last_error = Some(format!("container list failed: {e}"));
            },
        }
    }

    // Docker/Podman: `<cli> ps -a --filter name=<prefix> --format json` outputs one JSON per line.
    for (cli, backend) in OCI_COMPATIBLE_CLIS
        .iter()
        .zip([ContainerBackend::Docker, ContainerBackend::Podman])
    {
        if !is_cli_available(cli) {
            continue;
        }
        let output = tokio::process::Command::new(cli)
            .args(["ps", "-a", "--format", "{{json .}}"])
            .output()
            .await;
        match output {
            Ok(output) if output.status.success() => {
                queried_any = true;
                let stdout = String::from_utf8_lossy(&output.stdout);
                for line in stdout.lines() {
                    let line = line.trim();
                    if line.is_empty() {
                        continue;
                    }
                    let Ok(json): std::result::Result<serde_json::Value, _> =
                        serde_json::from_str(line)
                    else {
                        continue;
                    };
                    let name = json
                        .get("Names")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    if !prefixes.iter().any(|prefix| name.starts_with(prefix))
                        || !seen.insert(name.to_string())
                    {
                        continue;
                    }
                    let state_str = json
                        .get("State")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let state = match state_str {
                        "running" => ContainerRunState::Running,
                        "exited" => ContainerRunState::Exited,
                        _ => ContainerRunState::Stopped,
                    };
                    let image = json
                        .get("Image")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let started = json
                        .get("CreatedAt")
                        .and_then(|v| v.as_str())
                        .map(String::from);

                    containers.push(RunningContainer {
                        name: name.to_string(),
                        image,
                        state,
                        backend,
                        cpus: None,
                        memory_mb: None,
                        started,
                        addr: None,
                    });
                }
            },
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                last_error = Some(format!("{cli} ps failed: {}", stderr.trim()));
            },
            Err(e) => {
                last_error = Some(format!("{cli} ps failed: {e}"));
            },
        }
    }

    containers.retain(|c| !is_zombie(&c.name));
    ContainerListOutcome {
        containers,
        queried_any,
        last_error,
    }
}

/// Disk usage summary from the container runtime.
#[derive(Debug, Clone, Serialize)]
pub struct ContainerDiskUsage {
    pub containers_total: u64,
    pub containers_active: u64,
    pub containers_size_bytes: u64,
    pub containers_reclaimable_bytes: u64,
    pub images_total: u64,
    pub images_active: u64,
    pub images_size_bytes: u64,
}

/// Query container runtime disk usage.
///
/// Uses `container system df --format json` for Apple Container,
/// falls back to `docker system df --format json` for Docker.
pub async fn container_disk_usage() -> Result<ContainerDiskUsage> {
    // Try Apple Container first.
    if is_cli_available("container") {
        let output = tokio::process::Command::new("container")
            .args(["system", "df", "--format", "json"])
            .output()
            .await;
        if let Ok(output) = output
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&stdout) {
                let c = json.get("containers").cloned().unwrap_or_default();
                let i = json.get("images").cloned().unwrap_or_default();
                return Ok(ContainerDiskUsage {
                    containers_total: c.get("total").and_then(|v| v.as_u64()).unwrap_or(0),
                    containers_active: c.get("active").and_then(|v| v.as_u64()).unwrap_or(0),
                    containers_size_bytes: c
                        .get("sizeInBytes")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    containers_reclaimable_bytes: c
                        .get("reclaimable")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0),
                    images_total: i.get("total").and_then(|v| v.as_u64()).unwrap_or(0),
                    images_active: i.get("active").and_then(|v| v.as_u64()).unwrap_or(0),
                    images_size_bytes: i.get("sizeInBytes").and_then(|v| v.as_u64()).unwrap_or(0),
                });
            }
        }
    }

    // Fallback: Docker/Podman `<cli> system df --format json` (one JSON per line per type).
    for cli in OCI_COMPATIBLE_CLIS {
        if !is_cli_available(cli) {
            continue;
        }
        let output = tokio::process::Command::new(cli)
            .args(["system", "df", "--format", "{{json .}}"])
            .output()
            .await;
        if let Ok(output) = output
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let mut usage = ContainerDiskUsage {
                containers_total: 0,
                containers_active: 0,
                containers_size_bytes: 0,
                containers_reclaimable_bytes: 0,
                images_total: 0,
                images_active: 0,
                images_size_bytes: 0,
            };
            for line in stdout.lines() {
                if let Ok(json) = serde_json::from_str::<serde_json::Value>(line.trim()) {
                    let rtype = json.get("Type").and_then(|v| v.as_str()).unwrap_or("");
                    let total = json.get("TotalCount").and_then(|v| v.as_u64()).unwrap_or(0);
                    let active = json.get("Active").and_then(|v| v.as_u64()).unwrap_or(0);
                    let size = json.get("Size").and_then(|v| v.as_u64()).unwrap_or(0);
                    let reclaimable = json
                        .get("Reclaimable")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    match rtype {
                        "Containers" => {
                            usage.containers_total = total;
                            usage.containers_active = active;
                            usage.containers_size_bytes = size;
                            usage.containers_reclaimable_bytes = reclaimable;
                        },
                        "Images" => {
                            usage.images_total = total;
                            usage.images_active = active;
                            usage.images_size_bytes = size;
                        },
                        _ => {},
                    }
                }
            }
            return Ok(usage);
        }
    }

    Err(Error::message("no container CLI available for disk usage"))
}

/// Remove all containers whose name starts with `container_prefix`.
///
/// Returns the number of containers removed.
pub async fn clean_all_containers(container_prefix: &str) -> Result<usize> {
    let containers = list_running_containers(container_prefix).await?;
    let mut removed = 0;
    for c in &containers {
        // Stop running containers first.
        if c.state == ContainerRunState::Running {
            let _ = stop_container(&c.name).await;
        }
        match remove_container(&c.name).await {
            Ok(()) => removed += 1,
            Err(e) => {
                warn!(name = %c.name, %e, "failed to remove container during clean all");
            },
        }
    }
    Ok(removed)
}

/// Stop a container by name. Detects the backend from the available CLIs.
///
/// Safety: callers must validate that `name` starts with the expected prefix
/// to prevent stopping arbitrary containers.
pub async fn stop_container(name: &str) -> Result<()> {
    let validated_name = validate_container_name(name)?;
    // Try Apple Container first, then Docker/Podman.
    if is_cli_available("container") {
        let output = tokio::process::Command::new("container")
            .args(["stop", "--", &validated_name])
            .output()
            .await;
        if let Ok(ref o) = output
            && o.status.success()
        {
            return Ok(());
        }
    }
    for cli in OCI_COMPATIBLE_CLIS {
        if !is_cli_available(cli) {
            continue;
        }
        let output = tokio::process::Command::new(cli)
            .args(["stop", "--", &validated_name])
            .output()
            .await?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(Error::message(format!(
                "{cli} stop failed for {validated_name}: {}",
                stderr.trim()
            )));
        }
        return Ok(());
    }
    Err(Error::message(format!(
        "no container CLI available to stop {validated_name}"
    )))
}

/// Remove a container by name (force). Detects the backend from available CLIs.
///
/// Safety: callers must validate that `name` starts with the expected prefix
/// to prevent removing arbitrary containers.
pub async fn remove_container(name: &str) -> Result<()> {
    let validated_name = validate_container_name(name)?;
    // Try Apple Container first, then Docker.
    if is_cli_available("container") {
        let output = tokio::process::Command::new("container")
            .args(["rm", "-f", "--", &validated_name])
            .output()
            .await;
        if let Ok(ref o) = output
            && o.status.success()
        {
            unmark_zombie(&validated_name);
            return Ok(());
        }

        // rm failed — inspect to classify the ghost container.
        let inspect = tokio::process::Command::new("container")
            .args(["inspect", "--format", "json", "--", &validated_name])
            .output()
            .await;
        match inspect {
            Ok(ref ins) if ins.status.success() => {
                let stdout = String::from_utf8_lossy(&ins.stdout);
                let status = apple_container_run_state_from_inspect(&stdout);
                if status == Some(ContainerRunState::Running) {
                    // Container is genuinely running — return the rm error.
                    let stderr = output
                        .as_ref()
                        .map(|o| String::from_utf8_lossy(&o.stderr).to_string())
                        .unwrap_or_default();
                    return Err(Error::message(format!(
                        "container rm failed for running container {validated_name}: {}",
                        stderr.trim()
                    )));
                }
                // Stopped/exited/unknown — ghost container, mark as zombie.
                tracing::warn!(
                    name = %validated_name,
                    ?status,
                    "container rm -f failed for stopped container, marking as zombie"
                );
                mark_zombie(&validated_name);
                return Ok(());
            },
            _ => {
                // Inspect failed (not found) — container is already gone,
                // mark as zombie so it's filtered from stale list results.
                mark_zombie(&validated_name);
                return Ok(());
            },
        }
    }
    for cli in OCI_COMPATIBLE_CLIS {
        if !is_cli_available(cli) {
            continue;
        }
        let output = tokio::process::Command::new(cli)
            .args(["rm", "-f", "--", &validated_name])
            .output()
            .await?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(Error::message(format!(
                "{cli} rm failed for {validated_name}: {}",
                stderr.trim()
            )));
        }
        unmark_zombie(&validated_name);
        return Ok(());
    }
    Err(Error::message(format!(
        "no container CLI available to remove {validated_name}"
    )))
}

/// Restart the container daemon. For Apple Container this runs
/// `container system stop` followed by `container system start`.
/// For Docker it runs `docker restart` on the Docker daemon socket
/// (equivalent to `systemctl restart docker` but works cross-platform).
///
/// This clears ghost containers and corrupted daemon state.
pub async fn restart_container_daemon() -> Result<()> {
    if is_cli_available("container") {
        let stop = tokio::process::Command::new("container")
            .args(["system", "stop"])
            .output()
            .await?;
        if !stop.status.success() {
            let stderr = String::from_utf8_lossy(&stop.stderr);
            return Err(Error::message(format!(
                "container system stop failed: {}",
                stderr.trim()
            )));
        }
        let start = tokio::process::Command::new("container")
            .args(["system", "start"])
            .output()
            .await?;
        if !start.status.success() {
            let stderr = String::from_utf8_lossy(&start.stderr);
            return Err(Error::message(format!(
                "container system start failed: {}",
                stderr.trim()
            )));
        }
        clear_zombies();
        return Ok(());
    }
    // Docker/Podman: best-effort prune of stopped containers.
    for cli in OCI_COMPATIBLE_CLIS {
        if !is_cli_available(cli) {
            continue;
        }
        let _ = tokio::process::Command::new(cli)
            .args(["container", "prune", "-f"])
            .output()
            .await;
        return Ok(());
    }
    Err(Error::message(
        "no container CLI available to restart daemon",
    ))
}

pub(crate) fn apple_container_run_state_from_inspect(stdout: &str) -> Option<ContainerRunState> {
    let inspect = stdout.trim();
    if inspect.is_empty() || inspect == "[]" {
        return None;
    }

    let entries = serde_json::from_str::<Vec<serde_json::Value>>(inspect).ok()?;
    entries.first().and_then(apple_container_run_state)
}

pub(crate) fn is_apple_container_service_error(stderr: &str) -> bool {
    stderr.contains("XPC connection error") || stderr.contains("Connection invalid")
}

pub(crate) fn is_apple_container_exists_error(stderr: &str) -> bool {
    stderr.contains("already exists") || stderr.contains("exists: \"container with id")
}

pub(crate) fn is_apple_container_daemon_stale_error(text: &str) -> bool {
    // Both patterns are required — `NSPOSIXErrorDomain` alone can appear in
    // benign log-fetching errors (Code=2 "No such file or directory") when a
    // container vanishes. The stale-daemon signature is specifically EINVAL:
    // `NSPOSIXErrorDomain Code=22 "Invalid argument"`.
    text.contains("NSPOSIXErrorDomain") && text.contains("Invalid argument")
}

pub(crate) fn is_apple_container_corruption_error(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    is_apple_container_service_error(stderr)
        || is_apple_container_exists_error(stderr)
        || is_apple_container_daemon_stale_error(stderr)
        || lower.contains("failed to bootstrap container")
        || lower.contains("config.json")
        || lower.contains("vm never booted")
}

pub(crate) fn should_use_docker_backend(
    docker_cli_available: bool,
    docker_daemon_available: bool,
) -> bool {
    docker_cli_available && docker_daemon_available
}

pub(crate) fn is_docker_daemon_available() -> bool {
    std::process::Command::new("docker")
        .args(["info", "--format", "{{.ServerVersion}}"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Check whether a CLI tool is available on PATH.
pub fn is_cli_available(name: &str) -> bool {
    std::process::Command::new(name)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Return the name of the container CLI to use for OCI image operations
/// (`docker run`, `docker build`, etc.).
///
/// Prefers `podman` (daemonless) when available, falls back to `docker`.
/// The result is cached after the first call.
pub fn container_cli() -> &'static str {
    static CLI: std::sync::OnceLock<&str> = std::sync::OnceLock::new();
    CLI.get_or_init(|| {
        if is_cli_available("podman") {
            "podman"
        } else {
            "docker"
        }
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod validation_tests {
    use super::*;

    #[test]
    fn container_name_validation_accepts_valid_and_rejects_flags_and_control_chars() {
        for good in ["moltis-sandbox-1", "a.b_c-1", "moltis-browser-abc123"] {
            assert!(is_valid_container_name(good), "should accept {good:?}");
            assert_eq!(validate_container_name(good).unwrap(), good);
        }
        for bad in [
            "",
            "-f",
            "--all",
            "moltis-sandbox --force",
            "moltis-sandbox\n-f",
            "moltis-sandbox;id",
            "moltis/sandbox",
            &"a".repeat(MAX_CONTAINER_NAME_LEN + 1),
        ] {
            assert!(!is_valid_container_name(bad), "should reject {bad:?}");
            assert!(validate_container_name(bad).is_err());
        }
    }

    #[test]
    fn image_ref_validation_accepts_valid_and_rejects_flags_and_traversal() {
        for good in [
            "ubuntu:25.10",
            "moltis-sandbox:abc123",
            "ghcr.io/moltis-org/sandbox:v1.0",
            "localhost:5000/moltis-sandbox@sha256:deadbeef",
        ] {
            assert_eq!(validate_image_ref(good).unwrap(), good);
        }
        for bad in [
            "",
            "-f",
            "--format={{.ID}}",
            "ubuntu:25.10 --force",
            "ubuntu:25.10\n-f",
            "repo/../escape:latest",
            &"a".repeat(MAX_IMAGE_REF_LEN + 1),
        ] {
            assert!(validate_image_ref(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[tokio::test]
    async fn container_commands_reject_invalid_identifiers_before_exec() {
        assert!(stop_container("--all").await.is_err());
        assert!(stop_container("moltis-sandbox --all").await.is_err());
        assert!(remove_container("-f").await.is_err());
        assert!(remove_container("moltis-sandbox;id").await.is_err());
        assert!(!sandbox_image_exists("docker", "--help").await);
    }

    fn dummy_container(name: &str) -> RunningContainer {
        RunningContainer {
            name: name.to_string(),
            image: "ubuntu:25.10".to_string(),
            state: ContainerRunState::Running,
            backend: ContainerBackend::Docker,
            cpus: None,
            memory_mb: None,
            started: None,
            addr: None,
        }
    }

    #[test]
    fn resolve_managed_container_errors_on_partial_or_total_runtime_failure() {
        // Confirmed absent: at least one runtime succeeded and zero runtimes failed.
        assert_eq!(
            resolve_managed_container_from_outcome(
                ContainerListOutcome {
                    containers: vec![],
                    queried_any: true,
                    last_error: None,
                },
                "moltis-sandbox-1",
            )
            .unwrap(),
            None
        );

        // Partial runtime failure (e.g. podman succeeded with empty list while docker failed):
        // must NOT report confirmed absence.
        let partial_err = resolve_managed_container_from_outcome(
            ContainerListOutcome {
                containers: vec![],
                queried_any: true,
                last_error: Some("docker ps failed: Cannot connect to the Docker daemon".into()),
            },
            "moltis-sandbox-1",
        )
        .unwrap_err();
        assert!(partial_err.to_string().contains("docker ps failed"));

        // No runtime available at all.
        assert!(
            resolve_managed_container_from_outcome(
                ContainerListOutcome {
                    containers: vec![],
                    queried_any: false,
                    last_error: None,
                },
                "moltis-sandbox-1",
            )
            .is_err()
        );

        // Container found on a healthy runtime succeeds even if another runtime errored.
        assert_eq!(
            resolve_managed_container_from_outcome(
                ContainerListOutcome {
                    containers: vec![dummy_container("moltis-sandbox-1")],
                    queried_any: true,
                    last_error: Some("podman ps failed: unavailable".into()),
                },
                "moltis-sandbox-1",
            )
            .unwrap()
            .as_deref(),
            Some("moltis-sandbox-1")
        );
    }
}
