//! Browser instance pool management.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use {
    chromiumoxide::{
        Browser, BrowserConfig as CdpBrowserConfig, Page,
        cdp::browser_protocol::emulation::SetDeviceMetricsOverrideParams, handler::HandlerConfig,
    },
    futures::StreamExt,
    sysinfo::System,
    tokio::sync::{Mutex, RwLock},
    tracing::{debug, info, warn},
    url::Url,
};

use crate::{
    browserless::session_timeout_ms as browserless_session_timeout_ms,
    container::BrowserContainer,
    error::Error,
    types::{BrowserConfig, BrowserKind, BrowserPreference, BrowserlessApiVersion},
};

pub(crate) const MAX_BROWSER_INSTANCE_LIFETIME: Duration = Duration::from_secs(30 * 60);

/// Get current system memory usage as a percentage (0-100).
fn get_memory_usage_percent() -> u8 {
    let mut sys = System::new();
    sys.refresh_memory();

    let total = sys.total_memory();
    if total == 0 {
        return 0;
    }

    let used = sys.used_memory();
    let percent = (used as f64 / total as f64 * 100.0) as u8;
    percent.min(100)
}

/// Returns memory-saving Chrome flags when `total_mb` is below `threshold_mb`.
///
/// Returns an empty slice when the threshold is 0 (disabled) or when the system
/// has enough memory.
#[must_use]
pub(crate) fn low_memory_chrome_args(total_mb: u64, threshold_mb: u64) -> &'static [&'static str] {
    if threshold_mb == 0 || total_mb >= threshold_mb {
        return &[];
    }
    &[
        "--single-process",
        "--renderer-process-limit=1",
        "--js-flags=--max-old-space-size=128",
    ]
}

/// Build websocket connection candidates based on Browserless API version.
///
/// - v1 (default): connect only to the base URL.
/// - v2: when URL path is root (`/`), also try `/chrome` and `/chromium`.
fn websocket_connect_candidates(
    base_ws_url: &str,
    browserless_api_version: BrowserlessApiVersion,
) -> Vec<String> {
    let mut candidates = vec![base_ws_url.to_string()];
    if browserless_api_version != BrowserlessApiVersion::V2 {
        return candidates;
    }

    let Ok(parsed) = Url::parse(base_ws_url) else {
        return candidates;
    };
    if parsed.path() != "/" {
        return candidates;
    }

    for suffix in ["/chrome", "/chromium"] {
        let mut with_suffix = parsed.clone();
        with_suffix.set_path(suffix);
        let candidate = with_suffix.to_string();
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }

    candidates
}

/// A pooled browser instance with one or more pages.
struct BrowserInstance {
    browser: Browser,
    pages: HashMap<String, Page>,
    last_used: Instant,
    /// When this instance was first created. Used to enforce a hard TTL that
    /// prevents Chromium memory leaks from accumulating in long-lived instances.
    created_at: Instant,
    /// Whether this instance is running in sandbox mode.
    #[allow(dead_code)]
    sandboxed: bool,
    /// Container for sandboxed instances (None for host browser).
    #[allow(dead_code)]
    container: Option<BrowserContainer>,
    /// Child process for lightweight sidecar instances. Killed on drop.
    #[allow(dead_code)]
    child_process: Option<tokio::process::Child>,
    /// The browser kind used for this instance.
    kind: Option<BrowserKind>,
    /// Per-instance SSRF proxy credentials (set for container browsers so CDP
    /// `Fetch.authRequired` answers `407 Proxy Authentication Required`).
    proxy_credentials: Option<crate::ssrf_proxy::ProxyCredentials>,
}

/// Pool of browser instances for reuse.
pub struct BrowserPool {
    config: BrowserConfig,
    instances: RwLock<HashMap<String, Arc<Mutex<BrowserInstance>>>>,
    /// Localhost SSRF-enforcing HTTP/CONNECT proxy that resolves DNS once,
    /// validates every target IP, and connects directly to validated
    /// `SocketAddr`s so host browsers cannot suffer DNS-rebinding TOCTOU races.
    ssrf_proxy: tokio::sync::OnceCell<crate::ssrf_proxy::BrowserSsrfProxy>,
    /// Container-reachable SSRF proxy (bound to `0.0.0.0:0` with a local/private
    /// peer IP check) for sandboxed Docker/Podman/Apple Container browsers.
    container_ssrf_proxy: tokio::sync::OnceCell<crate::ssrf_proxy::BrowserSsrfProxy>,
    #[cfg(feature = "metrics")]
    active_count: std::sync::atomic::AtomicUsize,
}

impl BrowserPool {
    /// Create a new browser pool with the given configuration.
    pub fn new(config: BrowserConfig) -> Self {
        Self {
            config,
            instances: RwLock::new(HashMap::new()),
            ssrf_proxy: tokio::sync::OnceCell::new(),
            container_ssrf_proxy: tokio::sync::OnceCell::new(),
            #[cfg(feature = "metrics")]
            active_count: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Lazily start and return the URL of the pool's localhost SSRF proxy.
    #[tracing::instrument(level = "debug", skip(self))]
    async fn ssrf_proxy_url(&self) -> Result<String, Error> {
        let allowed = self.config.allowed_domains.clone();
        let proxy = self
            .ssrf_proxy
            .get_or_try_init(|| crate::ssrf_proxy::BrowserSsrfProxy::start(allowed))
            .await?;
        Ok(proxy.proxy_url())
    }

    /// Lazily start and return the listening port and credentials of the
    /// container-reachable SSRF proxy.
    #[tracing::instrument(level = "debug", skip(self))]
    async fn container_ssrf_proxy_info(
        &self,
    ) -> Result<(u16, Option<crate::ssrf_proxy::ProxyCredentials>), Error> {
        let allowed = self.config.allowed_domains.clone();
        let proxy = self
            .container_ssrf_proxy
            .get_or_try_init(|| crate::ssrf_proxy::BrowserSsrfProxy::start_for_containers(allowed))
            .await?;
        Ok((proxy.port(), proxy.credentials()))
    }

    /// Get or create a browser instance for the given session ID.
    /// Returns the session ID for the browser instance.
    ///
    /// The `sandbox` parameter determines whether to run the browser in a
    /// Docker container (true) or on the host (false). This is set when
    /// creating a new session and cannot be changed for existing sessions.
    pub async fn get_or_create(
        &self,
        session_id: Option<&str>,
        sandbox: bool,
        browser: Option<BrowserPreference>,
    ) -> Result<String, Error> {
        // Treat empty string as None (generate new session ID)
        let session_id = session_id.filter(|s| !s.is_empty());

        // Check if we have an existing instance
        if let Some(sid) = session_id {
            let instances = self.instances.read().await;
            if instances.contains_key(sid) {
                debug!(session_id = sid, "reusing existing browser instance");
                return Ok(sid.to_string());
            }
        }

        // Check pool capacity using memory-based limits
        {
            // If max_instances is set (> 0), enforce it as a hard limit
            if self.config.max_instances > 0 {
                let instances = self.instances.read().await;
                if instances.len() >= self.config.max_instances {
                    drop(instances);
                    self.cleanup_idle().await;

                    let instances = self.instances.read().await;
                    if instances.len() >= self.config.max_instances {
                        return Err(Error::PoolExhausted);
                    }
                }
            }

            // Check memory usage - block new instances if above threshold
            let memory_percent = get_memory_usage_percent();
            if memory_percent >= self.config.memory_limit_percent {
                // Try to clean up idle instances first
                self.cleanup_idle().await;

                // Re-check memory after cleanup
                let memory_after = get_memory_usage_percent();
                if memory_after >= self.config.memory_limit_percent {
                    warn!(
                        memory_usage = memory_after,
                        threshold = self.config.memory_limit_percent,
                        "blocking new browser instance due to high memory usage"
                    );
                    return Err(Error::PoolExhausted);
                }
            }
        }

        // Create new instance
        let sid = session_id
            .map(String::from)
            .unwrap_or_else(generate_session_id);

        let instance = self.launch_browser(&sid, sandbox, browser).await?;
        let instance = Arc::new(Mutex::new(instance));

        {
            let mut instances = self.instances.write().await;
            instances.insert(sid.clone(), instance);
        }

        #[cfg(feature = "metrics")]
        {
            self.active_count
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            moltis_metrics::gauge!(moltis_metrics::browser::INSTANCES_ACTIVE)
                .set(self.active_count.load(std::sync::atomic::Ordering::Relaxed) as f64);
            moltis_metrics::counter!(moltis_metrics::browser::INSTANCES_CREATED_TOTAL).increment(1);
        }

        let mode = if sandbox {
            "sandboxed"
        } else {
            "host"
        };
        info!(session_id = sid, mode, "launched new browser instance");
        Ok(sid)
    }

    /// Get the page for a session, creating one if needed.
    pub async fn get_page(&self, session_id: &str) -> Result<Page, Error> {
        let instances = self.instances.read().await;
        let instance = instances.get(session_id).ok_or(Error::ElementNotFound(0))?;

        let mut inst = instance.lock().await;
        inst.last_used = Instant::now();

        // Get or create the main page
        if let Some(page) = inst.pages.get("main") {
            debug!(session_id, "reusing existing page");
            return Ok(page.clone());
        }

        // Create a new page
        let page = inst
            .browser
            .new_page("about:blank")
            .await
            .map_err(|e| Error::LaunchFailed(e.to_string()))?;

        // Install pre-request CDP Fetch interception before any navigation so
        // HTTP redirects, link clicks, JS navigations, and subresources are
        // validated against the URL/SSRF policy before transmission. Always
        // fail closed so no browser engine can navigate without pre-request
        // interception.
        crate::request_guard::install_request_interceptor(
            &page,
            self.config.allowed_domains.clone(),
            session_id,
            inst.proxy_credentials.clone(),
        )
        .await?;

        // Explicitly set viewport on page to ensure it matches config
        // (browser-level viewport may not always be applied to new pages)
        let viewport_cmd = SetDeviceMetricsOverrideParams::builder()
            .width(self.config.viewport_width)
            .height(self.config.viewport_height)
            .device_scale_factor(self.config.device_scale_factor)
            .mobile(false)
            .build()
            .map_err(|e| Error::Cdp(format!("invalid viewport params: {e}")))?;

        if let Err(e) = page.execute(viewport_cmd).await {
            warn!(session_id, error = %e, "failed to set page viewport");
        }

        info!(
            session_id,
            viewport_width = self.config.viewport_width,
            viewport_height = self.config.viewport_height,
            device_scale_factor = self.config.device_scale_factor,
            "created new page with viewport"
        );

        inst.pages.insert("main".to_string(), page.clone());
        Ok(page)
    }

    /// Close a specific browser session.
    pub async fn close_session(&self, session_id: &str) -> Result<(), Error> {
        let instance = {
            let mut instances = self.instances.write().await;
            instances.remove(session_id)
        };

        if let Some(instance) = instance {
            let inst = instance.lock().await;
            // Pages are closed when browser is dropped
            drop(inst);

            #[cfg(feature = "metrics")]
            {
                self.active_count
                    .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                moltis_metrics::gauge!(moltis_metrics::browser::INSTANCES_ACTIVE)
                    .set(self.active_count.load(std::sync::atomic::Ordering::Relaxed) as f64);
                moltis_metrics::counter!(moltis_metrics::browser::INSTANCES_DESTROYED_TOTAL)
                    .increment(1);
            }

            info!(session_id, "closed browser session");
        }

        Ok(())
    }

    /// Clean up idle browser instances and instances that have exceeded the
    /// hard TTL ([`MAX_BROWSER_INSTANCE_LIFETIME`]). The TTL prevents Chromium
    /// memory leaks from accumulating in long-lived browser instances.
    pub async fn cleanup_idle(&self) {
        let idle_timeout = Duration::from_secs(self.config.idle_timeout_secs);
        let now = Instant::now();

        let mut to_remove = Vec::new();

        {
            let instances = self.instances.read().await;
            for (sid, instance) in instances.iter() {
                if let Ok(inst) = instance.try_lock() {
                    let idle = now.duration_since(inst.last_used) > idle_timeout;
                    let expired =
                        now.duration_since(inst.created_at) > MAX_BROWSER_INSTANCE_LIFETIME;
                    if idle || expired {
                        if expired {
                            info!(
                                session_id = sid,
                                age_secs = inst.created_at.elapsed().as_secs(),
                                "browser instance exceeded max lifetime"
                            );
                        }
                        to_remove.push(sid.clone());
                    }
                }
            }
        }

        if to_remove.is_empty() {
            return;
        }

        info!(
            count = to_remove.len(),
            sessions = ?to_remove,
            "cleaning up browser sessions"
        );

        for sid in to_remove {
            if let Err(e) = self.close_session(&sid).await {
                warn!(session_id = sid, error = %e, "failed to close session");
            }
        }
    }

    /// Shut down all browser instances.
    pub async fn shutdown(&self) {
        let sessions: Vec<String> = {
            let instances = self.instances.read().await;
            instances.keys().cloned().collect()
        };

        for sid in sessions {
            let _ = self.close_session(&sid).await;
        }

        info!("browser pool shut down");
    }

    /// Get the number of active instances.
    pub async fn active_count(&self) -> usize {
        self.instances.read().await.len()
    }

    /// Get the browser kind for a session, if known.
    pub async fn browser_kind(&self, session_id: &str) -> Option<BrowserKind> {
        let instances = self.instances.read().await;
        let instance = instances.get(session_id)?;
        let inst = instance.lock().await;
        inst.kind
    }

    /// Launch a new browser instance.
    async fn launch_browser(
        &self,
        session_id: &str,
        sandbox: bool,
        browser: Option<BrowserPreference>,
    ) -> Result<BrowserInstance, Error> {
        if let Some(spec) = browser.and_then(sidecar_browser_spec) {
            return self.launch_sidecar_browser(session_id, spec).await;
        }

        if sandbox {
            self.launch_sandboxed_browser(session_id).await
        } else {
            self.launch_host_browser(session_id, browser).await
        }
    }

    /// Launch a browser inside a container (sandboxed mode).
    #[tracing::instrument(skip(self))]
    async fn launch_sandboxed_browser(&self, session_id: &str) -> Result<BrowserInstance, Error> {
        use crate::container;

        // Start the container-reachable SSRF proxy so containerized Chromium
        // resolves DNS and dials upstream targets strictly through our
        // authenticated, DNS-pinning validator (closes DNS rebinding and
        // popup/OOPIF gaps without exposing an unauthenticated LAN proxy).
        let (ssrf_proxy_port, proxy_credentials) = self.container_ssrf_proxy_info().await?;

        // All container operations (CLI checks, image pulls, container start +
        // readiness polling) use synchronous `std::process::Command` and
        // `std::thread::sleep`.  Run them on the blocking thread-pool so they
        // don't stall the tokio event loop.
        let image = self.config.sandbox_image.clone();
        let prefix = self.config.container_prefix.clone();
        let vw = self.config.viewport_width;
        let vh = self.config.viewport_height;
        let low_mem = self.config.low_memory_threshold_mb;
        let session_timeout_ms = browserless_session_timeout_ms(
            self.config.idle_timeout_secs,
            self.config.navigation_timeout_ms,
            MAX_BROWSER_INSTANCE_LIFETIME.as_secs(),
        );
        let profile_dir = sandbox_profile_dir(self.config.resolved_profile_dir(), session_id);
        let host_data_dir = self.config.host_data_dir.clone();
        let container_host = self.config.container_host.clone();
        let browserless_api_version = self.config.browserless_api_version;

        info!(
            session_id,
            image = %image,
            container_host = %container_host,
            profile_dir = ?profile_dir,
            session_timeout_ms,
            browserless_api_version = %browserless_api_version,
            "launching sandboxed browser container"
        );

        let container = tokio::task::spawn_blocking(move || {
            // Check container runtime availability (Docker, Podman, or Apple Container)
            if !container::is_container_available() {
                return Err(Error::LaunchFailed(
                    "No container runtime available for sandboxed browser. \
                     Please install Docker, Podman, or Apple Container."
                        .to_string(),
                ));
            }

            // Ensure the container image is available
            let t_image = Instant::now();
            container::ensure_image(&image)
                .map_err(|e| Error::LaunchFailed(format!("failed to ensure browser image: {e}")))?;
            info!(
                elapsed_ms = t_image.elapsed().as_millis() as u64,
                "browser container image ready"
            );

            // Create profile directory on host if needed.
            // The directory must be world-writable (0o777) because the browserless/chrome
            // container runs Chrome as uid 999 (`chrome` user), which differs from the
            // host uid that owns this directory. Without open permissions the bind-mounted
            // volume is not writable and Chrome crashes on startup.
            // This is safe: the directory is Moltis-managed (~/.moltis/browser/profile/)
            // and contains only ephemeral Chrome profile data (cache, cookies, local
            // storage). It is not a system directory and has no security-sensitive content.
            if let Some(ref dir) = profile_dir {
                match std::fs::create_dir_all(dir) {
                    Err(e) => warn!(
                        path = %dir.display(),
                        error = %e,
                        "failed to create browser profile directory for container"
                    ),
                    Ok(()) => set_container_dir_permissions(dir),
                }
            }

            // Start the container (includes readiness polling)
            BrowserContainer::start_with_options(&container::ContainerStartOptions {
                image: &image,
                container_prefix: &prefix,
                viewport_width: vw,
                viewport_height: vh,
                low_memory_threshold_mb: low_mem,
                session_timeout_ms,
                profile_dir: profile_dir.as_deref(),
                host_data_dir: host_data_dir.as_deref(),
                container_host: &container_host,
                browserless_api_version,
                ssrf_proxy_port: Some(ssrf_proxy_port),
            })
            .map_err(|e| Error::LaunchFailed(format!("failed to start browser container: {e}")))
        })
        .await
        .map_err(|e| Error::LaunchFailed(format!("container launch task panicked: {e}")))??;

        let ws_url = container.websocket_url();
        info!(
            session_id,
            container_id = container.id(),
            ws_url,
            "connecting to sandboxed browser"
        );

        let ws_candidates =
            websocket_connect_candidates(&ws_url, self.config.browserless_api_version);
        let mut last_error = String::new();
        let mut connected = None;
        for candidate in &ws_candidates {
            let attempt_config = HandlerConfig {
                request_timeout: Duration::from_millis(self.config.navigation_timeout_ms),
                viewport: Some(chromiumoxide::handler::viewport::Viewport {
                    width: self.config.viewport_width,
                    height: self.config.viewport_height,
                    device_scale_factor: Some(self.config.device_scale_factor),
                    emulating_mobile: false,
                    is_landscape: true,
                    has_touch: false,
                }),
                ..Default::default()
            };

            match Browser::connect_with_config(candidate, attempt_config).await {
                Ok(pair) => {
                    if candidate != &ws_url {
                        info!(
                            session_id,
                            original_ws_url = ws_url,
                            ws_url = candidate,
                            browserless_api_version = %self.config.browserless_api_version,
                            "sandboxed browser connected using fallback websocket path"
                        );
                    }
                    connected = Some(pair);
                    break;
                },
                Err(e) => {
                    last_error = e.to_string();
                    debug!(
                        session_id,
                        ws_url = candidate,
                        browserless_api_version = %self.config.browserless_api_version,
                        error = %last_error,
                        "sandboxed browser websocket candidate failed, trying next"
                    );
                },
            }
        }

        let (browser, mut handler) = connected.ok_or_else(|| {
            Error::LaunchFailed(format!(
                "failed to connect to containerized browser at {} (candidates: {}): {}",
                ws_url,
                ws_candidates.join(", "),
                last_error
            ))
        })?;

        // Spawn handler to process browser events
        let session_id_clone = session_id.to_string();
        tokio::spawn(async move {
            while let Some(event) = handler.next().await {
                debug!(session_id = session_id_clone, ?event, "browser event");
            }
            // Handler exits when connection closes - this is normal for idle sessions
            debug!(
                session_id = session_id_clone,
                "sandboxed browser event handler exited (connection closed)"
            );
        });

        info!(session_id, "sandboxed browser connected successfully");

        Ok(BrowserInstance {
            browser,
            pages: HashMap::new(),
            last_used: Instant::now(),
            created_at: Instant::now(),
            sandboxed: true,
            container: Some(container),
            child_process: None,
            kind: None,
            proxy_credentials,
        })
    }

    /// Launch a browser on the host (non-sandboxed mode).
    async fn launch_host_browser(
        &self,
        session_id: &str,
        browser: Option<BrowserPreference>,
    ) -> Result<BrowserInstance, Error> {
        let requested_browser = browser.unwrap_or_default();

        // Detect all installed browser candidates.
        let mut detection = crate::detect::detect_browser(self.config.chrome_path.as_deref());
        let mut install_attempt: Option<crate::detect::AutoInstallResult> = None;

        // Auto-install is always on: if none are installed, try to install one.
        if detection.browsers.is_empty() {
            let result = crate::detect::auto_install_browser(requested_browser).await;
            if result.attempted && result.installed {
                info!(details = %result.details, "auto-installed browser on host");
            } else if result.attempted {
                warn!(details = %result.details, "browser auto-install failed");
            } else {
                warn!(
                    details = %result.details,
                    "browser auto-install skipped (installer unavailable)"
                );
            }
            install_attempt = Some(result);
            detection = crate::detect::detect_browser(self.config.chrome_path.as_deref());
        }

        if detection.browsers.is_empty() {
            let mut message = format!("No compatible browser found. {}", detection.install_hint);
            if let Some(attempt) = install_attempt
                && attempt.attempted
            {
                message.push_str("\n\nAuto-install attempt:\n");
                message.push_str(&attempt.details);
            }
            return Err(Error::LaunchFailed(message));
        }

        let selected =
            match crate::detect::pick_browser(&detection.browsers, Some(requested_browser)) {
                Some(browser) => browser,
                None => {
                    let installed = crate::detect::installed_browser_labels(&detection.browsers);
                    let installed_list = if installed.is_empty() {
                        "none".to_string()
                    } else {
                        installed.join(", ")
                    };
                    return Err(Error::LaunchFailed(format!(
                        "requested browser '{}' is not installed. Installed browsers: {}",
                        requested_browser, installed_list
                    )));
                },
            };

        let mut builder = CdpBrowserConfig::builder();

        // with_head() shows the browser window (non-headless mode)
        // By default chromiumoxide runs headless, so we only call with_head() when NOT headless
        if !self.config.headless {
            builder = builder.with_head();
        }

        info!(
            session_id,
            viewport_width = self.config.viewport_width,
            viewport_height = self.config.viewport_height,
            device_scale_factor = self.config.device_scale_factor,
            headless = self.config.headless,
            "configuring browser viewport"
        );

        builder = builder
            .viewport(chromiumoxide::handler::viewport::Viewport {
                width: self.config.viewport_width,
                height: self.config.viewport_height,
                device_scale_factor: Some(self.config.device_scale_factor),
                emulating_mobile: false,
                is_landscape: true,
                has_touch: false,
            })
            .request_timeout(Duration::from_millis(self.config.navigation_timeout_ms));

        // User agent can be set via Chrome arg instead of builder method
        if let Some(ref ua) = self.config.user_agent {
            builder = builder.arg(format!("--user-agent={ua}"));
        }
        builder = builder.chrome_executable(selected.path.clone());

        let mut has_custom_proxy = false;
        for arg in &self.config.chrome_args {
            if arg.starts_with("--proxy-server") {
                has_custom_proxy = true;
            }
            builder = builder.arg(arg);
        }

        // Route all host browser connections through the local SSRF-enforcing
        // proxy (including loopback via `<-loopback>`) so DNS is resolved and
        // pinned once per connection, closing DNS-rebinding TOCTOU races.
        if !has_custom_proxy {
            let proxy_url = self.ssrf_proxy_url().await?;
            builder = builder
                .arg(format!("--proxy-server={proxy_url}"))
                .arg("--proxy-bypass-list=<-loopback>");
        }

        // Set persistent profile directory if configured
        if let Some(ref profile_path) = self.config.resolved_profile_dir() {
            if let Err(e) = std::fs::create_dir_all(profile_path) {
                warn!(
                    path = %profile_path.display(),
                    error = %e,
                    "failed to create browser profile directory, falling back to ephemeral"
                );
            } else {
                info!(
                    path = %profile_path.display(),
                    "using persistent browser profile"
                );
                builder = builder.user_data_dir(profile_path);
            }
        }

        // Additional security/sandbox args for headless
        builder = builder
            .arg("--disable-gpu")
            .arg("--disable-dev-shm-usage")
            .arg("--disable-software-rasterizer")
            .arg("--no-sandbox")
            .arg("--disable-setuid-sandbox");

        // Auto-inject low-memory flags on constrained systems
        if self.config.low_memory_threshold_mb > 0 {
            let mut sys = System::new();
            sys.refresh_memory();
            let total_mb = sys.total_memory() / (1024 * 1024);
            let extra = low_memory_chrome_args(total_mb, self.config.low_memory_threshold_mb);
            if !extra.is_empty() {
                info!(
                    total_mb,
                    threshold = self.config.low_memory_threshold_mb,
                    "low memory detected, adding constrained Chrome flags"
                );
                for arg in extra {
                    builder = builder.arg(*arg);
                }
            }
        }

        let config = builder
            .build()
            .map_err(|e| Error::LaunchFailed(format!("failed to build browser config: {e}")))?;

        let (browser, mut handler) = Browser::launch(config).await.map_err(|e| {
            // Include install instructions in launch failure messages
            let install_hint = crate::detect::install_instructions();
            Error::LaunchFailed(format!("browser launch failed: {e}\n\n{install_hint}"))
        })?;

        info!(
            session_id,
            browser = %selected.kind,
            path = %selected.path.display(),
            "launched host browser executable"
        );

        // Spawn handler to process browser events
        let session_id_clone = session_id.to_string();
        tokio::spawn(async move {
            while let Some(event) = handler.next().await {
                debug!(session_id = session_id_clone, ?event, "browser event");
            }
        });

        Ok(BrowserInstance {
            browser,
            pages: HashMap::new(),
            last_used: Instant::now(),
            created_at: Instant::now(),
            sandboxed: false,
            container: None,
            child_process: None,
            kind: Some(selected.kind),
            proxy_credentials: None,
        })
    }

    /// Launch a lightweight headless browser as a sidecar process and connect via CDP.
    ///
    /// Uses a retry loop to handle TOCTOU races on port selection: if a
    /// picked port is stolen between bind-to-0 and browser startup, we try
    /// again with a fresh port (up to [`SIDECAR_PORT_RETRIES`] times).
    async fn launch_sidecar_browser(
        &self,
        session_id: &str,
        spec: SidecarBrowserSpec,
    ) -> Result<BrowserInstance, Error> {
        let browser_path = spec.detect(&self.config).ok_or_else(|| {
            Error::LaunchFailed(format!(
                "{} binary not found. Install it from {} or set \
                 [tools.browser] {} in config.",
                spec.display_name, spec.install_url, spec.config_key
            ))
        })?;

        let mut last_error = String::new();

        for attempt in 0..SIDECAR_PORT_RETRIES {
            // Pick a random port for the CDP server.
            let port = pick_available_port().ok_or_else(|| {
                Error::LaunchFailed(format!(
                    "no available TCP port for {} CDP server",
                    spec.display_name
                ))
            })?;

            info!(
                session_id,
                port,
                attempt,
                browser = %spec.kind,
                path = %browser_path.display(),
                "launching browser sidecar"
            );

            match self
                .try_launch_sidecar(session_id, spec, &browser_path, port)
                .await
            {
                Ok(instance) => return Ok(instance),
                Err(e) => {
                    warn!(
                        session_id,
                        port,
                        attempt,
                        error = %e,
                        browser = %spec.kind,
                        "browser sidecar launch attempt failed, retrying with new port"
                    );
                    last_error = e.to_string();
                },
            }
        }

        Err(Error::LaunchFailed(format!(
            "{} failed to start after {SIDECAR_PORT_RETRIES} attempts: {last_error}",
            spec.display_name
        )))
    }

    /// Single attempt to spawn a sidecar browser on a given port and connect via CDP.
    #[tracing::instrument(level = "debug", skip(self, browser_path))]
    async fn try_launch_sidecar(
        &self,
        session_id: &str,
        spec: SidecarBrowserSpec,
        browser_path: &std::path::Path,
        port: u16,
    ) -> Result<BrowserInstance, Error> {
        let proxy_url = self.ssrf_proxy_url().await?;
        let serve_args = spec.serve_args(&self.config, port, &proxy_url)?;
        let mut command = tokio::process::Command::new(browser_path);
        command
            .arg("serve")
            .env("HTTP_PROXY", &proxy_url)
            .env("HTTPS_PROXY", &proxy_url)
            .env("ALL_PROXY", &proxy_url)
            .env("http_proxy", &proxy_url)
            .env("https_proxy", &proxy_url)
            .env("all_proxy", &proxy_url)
            .env("OBSCURA_PROXY", &proxy_url)
            .env("NO_PROXY", "")
            .env("no_proxy", "")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        for arg in serve_args {
            command.arg(arg);
        }
        let mut child = command.spawn().map_err(|e| {
            Error::LaunchFailed(format!(
                "failed to spawn {} at {}: {e}",
                spec.display_name,
                browser_path.display()
            ))
        })?;

        // Poll until the CDP endpoint is ready (or the process exits).
        let ws_url = spec.websocket_url(port);
        let addr: std::net::SocketAddr = ([127, 0, 0, 1], port).into();
        let deadline = Instant::now() + Duration::from_secs(10);

        loop {
            // Check that the child hasn't exited.
            if let Ok(Some(status)) = child.try_wait() {
                let stderr = drain_child_stderr(&mut child).await;
                if !stderr.is_empty() {
                    warn!(
                        session_id,
                        port,
                        stderr,
                        browser = %spec.kind,
                        "browser sidecar stderr before exit"
                    );
                }
                return Err(Error::LaunchFailed(format!(
                    "{} exited immediately with status {status}: {stderr}",
                    spec.display_name
                )));
            }

            // Try a TCP connect to see if the server is listening.
            if tokio::time::timeout(
                Duration::from_millis(200),
                tokio::net::TcpStream::connect(addr),
            )
            .await
            .is_ok_and(|r| r.is_ok())
            {
                break;
            }

            if Instant::now() >= deadline {
                let stderr = drain_child_stderr(&mut child).await;
                if !stderr.is_empty() {
                    warn!(
                        session_id,
                        port,
                        stderr,
                        browser = %spec.kind,
                        "browser sidecar stderr at timeout"
                    );
                }
                let _ = child.kill().await;
                return Err(Error::LaunchFailed(format!(
                    "{} CDP server did not become ready within 10 seconds: {stderr}",
                    spec.display_name
                )));
            }

            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        // Connect via CDP using the existing chromiumoxide client.
        let handler_config = HandlerConfig {
            request_timeout: Duration::from_millis(self.config.navigation_timeout_ms),
            viewport: Some(chromiumoxide::handler::viewport::Viewport {
                width: self.config.viewport_width,
                height: self.config.viewport_height,
                device_scale_factor: Some(self.config.device_scale_factor),
                emulating_mobile: false,
                is_landscape: true,
                has_touch: false,
            }),
            ..Default::default()
        };

        let (browser, mut handler) = Browser::connect_with_config(&ws_url, handler_config)
            .await
            .map_err(|e| {
                Error::LaunchFailed(format!(
                    "failed to connect to {} CDP at {ws_url}: {e}",
                    spec.display_name
                ))
            })?;

        // Spawn handler to process browser events.
        let session_id_clone = session_id.to_string();
        tokio::spawn(async move {
            while let Some(event) = handler.next().await {
                debug!(
                    session_id = session_id_clone,
                    ?event,
                    browser = %spec.kind,
                    "sidecar browser event"
                );
            }
            debug!(
                session_id = session_id_clone,
                browser = %spec.kind,
                "sidecar browser event handler exited"
            );
        });

        info!(
            session_id,
            port,
            browser = %spec.kind,
            "browser sidecar connected via CDP"
        );

        Ok(BrowserInstance {
            browser,
            pages: HashMap::new(),
            last_used: Instant::now(),
            created_at: Instant::now(),
            sandboxed: false,
            container: None,
            child_process: Some(child),
            kind: Some(spec.kind),
            proxy_credentials: None,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct SidecarBrowserSpec {
    kind: BrowserKind,
    display_name: &'static str,
    config_key: &'static str,
    install_url: &'static str,
}

impl SidecarBrowserSpec {
    fn detect(self, config: &BrowserConfig) -> Option<PathBuf> {
        match self.kind {
            BrowserKind::Obscura => crate::detect::detect_obscura(config.obscura_path.as_deref()),
            BrowserKind::Lightpanda => {
                crate::detect::detect_lightpanda(config.lightpanda_path.as_deref())
            },
            _ => None,
        }
    }

    fn serve_args(
        self,
        config: &BrowserConfig,
        port: u16,
        proxy_url: &str,
    ) -> Result<Vec<String>, Error> {
        match self.kind {
            BrowserKind::Obscura => {
                let mut args = Vec::with_capacity(5);
                if config.obscura_stealth {
                    args.push("--stealth".to_string());
                }
                args.extend([
                    "--port".to_string(),
                    port.to_string(),
                    "--proxy".to_string(),
                    proxy_url.to_string(),
                ]);
                Ok(args)
            },
            BrowserKind::Lightpanda => Ok(vec![
                "--host".to_string(),
                "127.0.0.1".to_string(),
                "--port".to_string(),
                port.to_string(),
                "--http_proxy".to_string(),
                proxy_url.to_string(),
            ]),
            other => Err(Error::LaunchFailed(format!(
                "sidecar browser {other} does not support process-level SSRF proxy enforcement"
            ))),
        }
    }

    fn websocket_url(self, port: u16) -> String {
        match self.kind {
            BrowserKind::Obscura => format!("ws://127.0.0.1:{port}/devtools/browser"),
            BrowserKind::Lightpanda => format!("ws://127.0.0.1:{port}"),
            _ => format!("ws://127.0.0.1:{port}"),
        }
    }
}

fn sidecar_browser_spec(preference: BrowserPreference) -> Option<SidecarBrowserSpec> {
    match preference {
        BrowserPreference::Obscura => Some(SidecarBrowserSpec {
            kind: BrowserKind::Obscura,
            display_name: "Obscura",
            config_key: "obscura_path",
            install_url: "https://github.com/h4ckf0r0day/obscura",
        }),
        BrowserPreference::Lightpanda => Some(SidecarBrowserSpec {
            kind: BrowserKind::Lightpanda,
            display_name: "Lightpanda",
            config_key: "lightpanda_path",
            install_url: "https://github.com/lightpanda-io/browser",
        }),
        _ => None,
    }
}

/// Maximum number of port-selection retries when launching a sidecar browser.
const SIDECAR_PORT_RETRIES: usize = 3;

/// Find an available TCP port by binding to port 0.
fn pick_available_port() -> Option<u16> {
    std::net::TcpListener::bind("127.0.0.1:0")
        .ok()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port())
}

/// Read whatever stderr the child has produced so far (non-blocking).
async fn drain_child_stderr(child: &mut tokio::process::Child) -> String {
    use tokio::io::AsyncReadExt;

    let Some(stderr) = child.stderr.as_mut() else {
        return String::new();
    };
    let mut output = Vec::with_capacity(4096);
    let mut chunk = [0; 4096];

    loop {
        match tokio::time::timeout(Duration::from_millis(10), stderr.read(&mut chunk)).await {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(read)) => {
                output.extend_from_slice(&chunk[..read]);
                if output.len() >= 64 * 1024 {
                    break;
                }
            },
            Ok(Err(error)) => {
                warn!(%error, "failed to drain browser sidecar stderr");
                break;
            },
        }
    }

    String::from_utf8_lossy(&output).trim().to_string()
}

impl Drop for BrowserPool {
    fn drop(&mut self) {
        let instances = self.instances.get_mut();
        let count = instances.len();
        if count > 0 {
            info!(
                count,
                "browser pool dropping, stopping remaining containers"
            );
        }
    }
}

/// Generate a random session ID.
fn generate_session_id() -> String {
    use rand::RngExt;
    let mut rng = rand::rng();
    let id: u64 = rng.random();
    format!("browser-{:016x}", id)
}

/// Sanitize a session identifier to a filesystem-safe single path segment.
fn sanitize_session_component(session_id: &str) -> String {
    let sanitized: String = session_id
        .chars()
        .map(|ch| match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' => ch,
            _ => '_',
        })
        .collect();

    if sanitized.is_empty() {
        return "session".to_string();
    }

    sanitized
}

/// Derive a per-session sandbox profile directory from a configured profile root.
fn sandbox_profile_dir(profile_root: Option<PathBuf>, session_id: &str) -> Option<PathBuf> {
    profile_root.map(|root| {
        root.join("sandbox")
            .join(sanitize_session_component(session_id))
    })
}

/// Make a directory world-accessible so container processes (which run as a
/// different uid, e.g. uid 999 in browserless/chrome) can read and write it.
///
/// On Unix this sets mode `0o777`. On non-Unix platforms this is a no-op
/// because container runtimes there (e.g. Apple Container) handle permission
/// mapping differently.
#[cfg(unix)]
fn set_container_dir_permissions(dir: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Err(e) = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o777)) {
        warn!(
            path = %dir.display(),
            error = %e,
            "failed to set browser profile directory permissions"
        );
    }
}

#[cfg(not(unix))]
fn set_container_dir_permissions(_dir: &std::path::Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_session_id() {
        let id1 = generate_session_id();
        let id2 = generate_session_id();
        assert_ne!(id1, id2);
        assert!(id1.starts_with("browser-"));
    }

    #[test]
    fn sanitize_session_component_replaces_unsafe_chars() {
        let sanitized = sanitize_session_component("discord:moltis:1476434288646815864");
        assert_eq!(sanitized, "discord_moltis_1476434288646815864");
    }

    #[test]
    fn sandbox_profile_dir_is_namespaced_by_session() {
        let base = PathBuf::from("/tmp/moltis-profile");
        let path = sandbox_profile_dir(Some(base), "browser-abc123");
        assert_eq!(
            path,
            Some(PathBuf::from("/tmp/moltis-profile/sandbox/browser-abc123"))
        );
    }

    #[test]
    fn sandbox_profile_dir_none_when_profile_disabled() {
        assert!(sandbox_profile_dir(None, "browser-abc123").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn set_container_dir_permissions_makes_world_writable() -> Result<(), Box<dyn std::error::Error>>
    {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("browser-profile");
        std::fs::create_dir_all(&dir)?;

        set_container_dir_permissions(&dir);

        let mode = std::fs::metadata(&dir)?.permissions().mode();
        assert_eq!(mode & 0o777, 0o777, "directory should be world-writable");
        Ok(())
    }

    fn test_config() -> BrowserConfig {
        BrowserConfig {
            idle_timeout_secs: 60,
            ..BrowserConfig::default()
        }
    }

    #[tokio::test]
    async fn cleanup_idle_empty_pool_returns_early() {
        let pool = BrowserPool::new(test_config());
        // Should not panic — hits the early-return guard.
        pool.cleanup_idle().await;
        assert_eq!(pool.active_count().await, 0);
    }

    #[tokio::test]
    async fn shutdown_empty_pool_is_noop() {
        let pool = BrowserPool::new(test_config());
        pool.shutdown().await;
        assert_eq!(pool.active_count().await, 0);
    }

    #[tokio::test]
    async fn active_count_starts_at_zero() {
        let pool = BrowserPool::new(test_config());
        assert_eq!(pool.active_count().await, 0);
    }

    #[tokio::test]
    async fn close_session_missing_is_ok() {
        let pool = BrowserPool::new(test_config());
        // Closing a non-existent session should succeed (no-op).
        let result = pool.close_session("nonexistent").await;
        assert!(result.is_ok());
    }

    #[test]
    fn drop_empty_pool_does_not_panic() {
        let pool = BrowserPool::new(test_config());
        drop(pool);
    }

    #[test]
    fn low_memory_args_injected_below_threshold() {
        let args = low_memory_chrome_args(1024, 2048);
        assert_eq!(args.len(), 3);
        assert!(args.contains(&"--single-process"));
        assert!(args.contains(&"--renderer-process-limit=1"));
        assert!(args.contains(&"--js-flags=--max-old-space-size=128"));
    }

    #[test]
    fn low_memory_args_empty_at_or_above_threshold() {
        assert!(low_memory_chrome_args(2048, 2048).is_empty());
        assert!(low_memory_chrome_args(4096, 2048).is_empty());
    }

    #[test]
    fn low_memory_args_disabled_when_threshold_zero() {
        assert!(low_memory_chrome_args(512, 0).is_empty());
    }

    #[test]
    fn lightpanda_sidecar_uses_host_port_proxy_args_and_root_ws_endpoint() {
        let spec = sidecar_browser_spec(BrowserPreference::Lightpanda)
            .unwrap_or_else(|| panic!("expected Lightpanda sidecar spec"));

        assert_eq!(
            spec.serve_args(&test_config(), 9222, "http://127.0.0.1:45678")
                .unwrap_or_else(|e| panic!("serve_args: {e}")),
            vec![
                "--host".to_string(),
                "127.0.0.1".to_string(),
                "--port".to_string(),
                "9222".to_string(),
                "--http_proxy".to_string(),
                "http://127.0.0.1:45678".to_string(),
            ]
        );
        assert_eq!(spec.websocket_url(9222), "ws://127.0.0.1:9222");
    }

    #[test]
    fn obscura_sidecar_enables_stealth_proxy_and_uses_browser_ws_endpoint() {
        let spec = sidecar_browser_spec(BrowserPreference::Obscura)
            .unwrap_or_else(|| panic!("expected Obscura sidecar spec"));

        assert_eq!(
            spec.serve_args(&test_config(), 9222, "http://127.0.0.1:45678")
                .unwrap_or_else(|e| panic!("serve_args: {e}")),
            vec![
                "--stealth".to_string(),
                "--port".to_string(),
                "9222".to_string(),
                "--proxy".to_string(),
                "http://127.0.0.1:45678".to_string(),
            ]
        );
        assert_eq!(
            spec.websocket_url(9222),
            "ws://127.0.0.1:9222/devtools/browser"
        );
    }

    #[test]
    fn obscura_sidecar_allows_stealth_to_be_disabled() {
        let spec = sidecar_browser_spec(BrowserPreference::Obscura)
            .unwrap_or_else(|| panic!("expected Obscura sidecar spec"));
        let config = BrowserConfig {
            obscura_stealth: false,
            ..test_config()
        };

        assert_eq!(
            spec.serve_args(&config, 9222, "http://127.0.0.1:45678")
                .unwrap_or_else(|e| panic!("serve_args: {e}")),
            vec![
                "--port".to_string(),
                "9222".to_string(),
                "--proxy".to_string(),
                "http://127.0.0.1:45678".to_string(),
            ]
        );
    }

    #[test]
    fn websocket_candidates_v1_uses_base_url_only() {
        let candidates = websocket_connect_candidates(
            "ws://browser-host.local:45029/",
            BrowserlessApiVersion::V1,
        );
        assert_eq!(candidates, vec![
            "ws://browser-host.local:45029/".to_string()
        ]);
    }

    #[test]
    fn websocket_candidates_v2_adds_browser_paths_for_root() {
        let candidates = websocket_connect_candidates(
            "ws://browser-host.local:45029/",
            BrowserlessApiVersion::V2,
        );
        assert_eq!(candidates, vec![
            "ws://browser-host.local:45029/".to_string(),
            "ws://browser-host.local:45029/chrome".to_string(),
            "ws://browser-host.local:45029/chromium".to_string()
        ]);
    }

    #[test]
    fn websocket_candidates_v2_preserves_launch_query() {
        let candidates = websocket_connect_candidates(
            "ws://browser-host.local:45029/?launch=encoded-options",
            BrowserlessApiVersion::V2,
        );
        assert_eq!(candidates, vec![
            "ws://browser-host.local:45029/?launch=encoded-options".to_string(),
            "ws://browser-host.local:45029/chrome?launch=encoded-options".to_string(),
            "ws://browser-host.local:45029/chromium?launch=encoded-options".to_string()
        ]);
    }

    #[test]
    fn websocket_candidates_v2_keeps_explicit_path() {
        let candidates = websocket_connect_candidates(
            "ws://browser-host.local:45029/chrome",
            BrowserlessApiVersion::V2,
        );
        assert_eq!(candidates, vec![
            "ws://browser-host.local:45029/chrome".to_string()
        ]);
    }
}
