//! Browser action types and request/response structures.

use std::{fmt, path::PathBuf};

use serde::{Deserialize, Serialize};

/// Browser action to perform.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum BrowserAction {
    /// Navigate to a URL.
    Navigate { url: String },

    /// Take a screenshot of the current page.
    Screenshot {
        #[serde(default)]
        full_page: bool,
        /// Optional: highlight element by ref before screenshot.
        #[serde(default)]
        highlight_ref: Option<u32>,
    },

    /// Get a DOM snapshot with numbered element references.
    Snapshot,

    /// Click an element by its reference number.
    Click { ref_: u32 },

    /// Type text into an element.
    Type { ref_: u32, text: String },

    /// Scroll the page or an element.
    Scroll {
        /// Element ref to scroll (None = viewport).
        #[serde(default)]
        ref_: Option<u32>,
        /// Horizontal scroll delta.
        #[serde(default)]
        x: i32,
        /// Vertical scroll delta.
        #[serde(default)]
        y: i32,
    },

    /// Execute JavaScript in the page context.
    Evaluate { code: String },

    /// Wait for an element to appear (by CSS selector or ref).
    Wait {
        #[serde(default)]
        selector: Option<String>,
        #[serde(default)]
        ref_: Option<u32>,
        #[serde(default = "default_wait_timeout_ms")]
        timeout_ms: u64,
    },

    /// Get the current page URL.
    GetUrl,

    /// Get the page title.
    GetTitle,

    /// Go back in history.
    Back,

    /// Go forward in history.
    Forward,

    /// Refresh the page.
    Refresh,

    /// Close the browser session.
    Close,
}

fn default_wait_timeout_ms() -> u64 {
    30000
}

/// Known Chromium-family browser engines we can launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserKind {
    Chrome,
    Chromium,
    Edge,
    Brave,
    Opera,
    Vivaldi,
    Arc,
    /// Obscura: lightweight Rust-based headless browser with CDP support.
    /// No pixel rendering (screenshots unavailable), but fast and low-memory.
    Obscura,
    /// Lightpanda: lightweight Zig-based headless browser with CDP support.
    /// No pixel rendering (screenshots unavailable), but fast and low-memory.
    Lightpanda,
    Custom,
}

impl BrowserKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Chromium => "chromium",
            Self::Edge => "edge",
            Self::Brave => "brave",
            Self::Opera => "opera",
            Self::Vivaldi => "vivaldi",
            Self::Arc => "arc",
            Self::Obscura => "obscura",
            Self::Lightpanda => "lightpanda",
            Self::Custom => "custom",
        }
    }

    /// Returns `true` when this browser kind is known to lack pixel rendering
    /// (and therefore cannot take screenshots).
    pub fn supports_screenshots(self) -> bool {
        !matches!(self, Self::Obscura | Self::Lightpanda)
    }
}

impl fmt::Display for BrowserKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Preferred browser for a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BrowserPreference {
    #[default]
    Auto,
    Chrome,
    Chromium,
    Edge,
    Brave,
    Opera,
    Vivaldi,
    Arc,
    Obscura,
    Lightpanda,
}

impl BrowserPreference {
    pub fn preferred_kind(self) -> Option<BrowserKind> {
        match self {
            Self::Auto => None,
            Self::Chrome => Some(BrowserKind::Chrome),
            Self::Chromium => Some(BrowserKind::Chromium),
            Self::Edge => Some(BrowserKind::Edge),
            Self::Brave => Some(BrowserKind::Brave),
            Self::Opera => Some(BrowserKind::Opera),
            Self::Vivaldi => Some(BrowserKind::Vivaldi),
            Self::Arc => Some(BrowserKind::Arc),
            Self::Obscura => Some(BrowserKind::Obscura),
            Self::Lightpanda => Some(BrowserKind::Lightpanda),
        }
    }
}

impl fmt::Display for BrowserPreference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.preferred_kind() {
            Some(kind) => kind.fmt(f),
            None => f.write_str("auto"),
        }
    }
}

impl fmt::Display for BrowserAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Navigate { url } => write!(f, "navigate({})", url),
            Self::Screenshot { full_page, .. } => {
                if *full_page {
                    write!(f, "screenshot(full_page)")
                } else {
                    write!(f, "screenshot")
                }
            },
            Self::Snapshot => write!(f, "snapshot"),
            Self::Click { ref_ } => write!(f, "click(ref={})", ref_),
            Self::Type { ref_, .. } => write!(f, "type(ref={})", ref_),
            Self::Scroll { ref_, x, y } => match ref_ {
                Some(r) => write!(f, "scroll(ref={}, x={}, y={})", r, x, y),
                None => write!(f, "scroll(x={}, y={})", x, y),
            },
            Self::Evaluate { .. } => write!(f, "evaluate"),
            Self::Wait { selector, ref_, .. } => match (selector, ref_) {
                (Some(s), _) => write!(f, "wait(selector={})", s),
                (_, Some(r)) => write!(f, "wait(ref={})", r),
                _ => write!(f, "wait"),
            },
            Self::GetUrl => write!(f, "get_url"),
            Self::GetTitle => write!(f, "get_title"),
            Self::Back => write!(f, "back"),
            Self::Forward => write!(f, "forward"),
            Self::Refresh => write!(f, "refresh"),
            Self::Close => write!(f, "close"),
        }
    }
}

/// Request to the browser service.
#[derive(Debug, Clone, Deserialize)]
pub struct BrowserRequest {
    /// Browser session ID (optional - creates new if missing).
    #[serde(default)]
    pub session_id: Option<String>,

    /// The action to perform.
    #[serde(flatten)]
    pub action: BrowserAction,

    /// Global timeout in milliseconds.
    #[serde(default = "default_timeout_ms")]
    pub timeout_ms: u64,

    /// Whether to run in sandbox mode (Docker container).
    /// If None, uses host mode (no sandbox).
    #[serde(default)]
    pub sandbox: Option<bool>,

    /// Optional browser preference for host mode.
    /// - "auto" (default): first detected installed browser
    /// - specific browser ("brave", "chrome", etc): use that browser
    #[serde(default)]
    pub browser: Option<BrowserPreference>,
}

fn default_timeout_ms() -> u64 {
    60000
}

/// Element reference in a DOM snapshot.
#[derive(Debug, Clone, Serialize)]
pub struct ElementRef {
    /// Unique reference number for this element.
    pub ref_: u32,
    /// Tag name (e.g., "button", "input", "a").
    pub tag: String,
    /// Element's role attribute or inferred role.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Visible text content (truncated).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Link href (for anchor elements).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// Input placeholder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    /// Input value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// aria-label attribute.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aria_label: Option<String>,
    /// Whether the element is visible in the viewport.
    pub visible: bool,
    /// Whether the element is interactive (clickable/editable).
    pub interactive: bool,
    /// Bounding box in viewport coordinates.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<ElementBounds>,
}

/// Bounding box for an element.
#[derive(Debug, Clone, Serialize)]
pub struct ElementBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// DOM snapshot with element references.
#[derive(Debug, Clone, Serialize)]
pub struct DomSnapshot {
    /// Current page URL.
    pub url: String,
    /// Page title.
    pub title: String,
    /// Page text content (body innerText, truncated).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Interactive elements with reference numbers.
    pub elements: Vec<ElementRef>,
    /// Viewport dimensions.
    pub viewport: ViewportSize,
    /// Total page scroll dimensions.
    pub scroll: ScrollDimensions,
}

/// Viewport size.
#[derive(Debug, Clone, Serialize)]
pub struct ViewportSize {
    pub width: u32,
    pub height: u32,
}

/// Scroll dimensions.
#[derive(Debug, Clone, Serialize)]
pub struct ScrollDimensions {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Response from a browser action.
#[derive(Debug, Clone, Serialize)]
pub struct BrowserResponse {
    /// Whether the action succeeded.
    pub success: bool,

    /// Session ID for this browser instance.
    pub session_id: String,

    /// Whether the browser is running in a sandboxed container.
    pub sandboxed: bool,

    /// Error message if action failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,

    /// Screenshot as base64 PNG (for screenshot action).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,

    /// Device scale factor used for the screenshot (for proper display sizing).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_scale: Option<f64>,

    /// DOM snapshot (for snapshot action).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<DomSnapshot>,

    /// JavaScript evaluation result (for evaluate action).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,

    /// Current URL (for navigate, get_url, etc.).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,

    /// Page title (for get_title, etc.).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,

    /// Duration of the action in milliseconds.
    pub duration_ms: u64,
}

impl BrowserResponse {
    pub fn success(session_id: String, duration_ms: u64, sandboxed: bool) -> Self {
        Self {
            success: true,
            session_id,
            sandboxed,
            error: None,
            screenshot: None,
            screenshot_scale: None,
            snapshot: None,
            result: None,
            url: None,
            title: None,
            duration_ms,
        }
    }

    pub fn error(session_id: String, error: impl Into<String>, duration_ms: u64) -> Self {
        Self {
            success: false,
            session_id,
            sandboxed: false,
            error: Some(error.into()),
            screenshot: None,
            screenshot_scale: None,
            snapshot: None,
            result: None,
            url: None,
            title: None,
            duration_ms,
        }
    }

    pub fn with_screenshot(mut self, screenshot: String, scale: f64) -> Self {
        self.screenshot = Some(screenshot);
        self.screenshot_scale = Some(scale);
        self
    }

    pub fn with_snapshot(mut self, snapshot: DomSnapshot) -> Self {
        self.snapshot = Some(snapshot);
        self
    }

    pub fn with_result(mut self, result: serde_json::Value) -> Self {
        self.result = Some(result);
        self
    }

    pub fn with_url(mut self, url: String) -> Self {
        self.url = Some(url);
        self
    }

    pub fn with_title(mut self, title: String) -> Self {
        self.title = Some(title);
        self
    }
}

/// Browser configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserConfig {
    /// Whether browser support is enabled.
    pub enabled: bool,
    /// Path to Chrome/Chromium binary (auto-detected if not set).
    pub chrome_path: Option<String>,
    /// Path to the Obscura binary (auto-detected from PATH if not set).
    /// Obscura is a lightweight Rust-based headless browser that supports CDP.
    pub obscura_path: Option<String>,
    /// Whether to launch Obscura with its anti-detection mode enabled.
    pub obscura_stealth: bool,
    /// Path to the Lightpanda binary (auto-detected from PATH if not set).
    /// Lightpanda is a lightweight Zig-based headless browser that supports CDP.
    pub lightpanda_path: Option<String>,
    /// Whether to run in headless mode.
    pub headless: bool,
    /// Default viewport width.
    pub viewport_width: u32,
    /// Default viewport height.
    pub viewport_height: u32,
    /// Device scale factor for HiDPI/Retina displays.
    pub device_scale_factor: f64,
    /// Maximum concurrent browser instances (0 = unlimited, limited by memory).
    pub max_instances: usize,
    /// System memory usage threshold (0-100) above which new instances are blocked.
    /// Default is 90 (block new instances when memory > 90% used).
    pub memory_limit_percent: u8,
    /// Instance idle timeout in seconds before closing.
    pub idle_timeout_secs: u64,
    /// Default navigation timeout in milliseconds.
    pub navigation_timeout_ms: u64,
    /// User agent string (uses default if not set).
    pub user_agent: Option<String>,
    /// Additional Chrome arguments.
    #[serde(default)]
    pub chrome_args: Vec<String>,
    /// Docker image to use for sandboxed browser.
    /// Sandbox mode is controlled per-session via the request, not globally.
    #[serde(default = "default_sandbox_image")]
    pub sandbox_image: String,
    /// Container name prefix for sandboxed browser instances.
    #[serde(default = "default_container_prefix")]
    pub container_prefix: String,
    /// Allowed domains for navigation.
    ///
    /// When empty, public `http`/`https` hosts are allowed while private,
    /// loopback, link-local, metadata, and IPv6-transition addresses are
    /// blocked by default to prevent SSRF. Set explicit entries (e.g.
    /// `"localhost"`, `"127.0.0.1"`, `"*.internal.corp"`) to override.
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    /// Total system RAM threshold (MB) below which memory-saving Chrome flags
    /// are injected automatically. Set to 0 to disable. Default: 2048.
    pub low_memory_threshold_mb: u64,
    /// Whether to persist the Chrome user profile across sessions.
    pub persist_profile: bool,
    /// Custom path for the persistent Chrome profile directory.
    pub profile_dir: Option<String>,
    /// Hostname or IP used to connect to the browser container.
    /// Default: "127.0.0.1". Set to e.g. "host.docker.internal" when
    /// Moltis runs inside Docker alongside a sibling browser container.
    pub container_host: String,
    /// Optional host-visible path for Moltis `data_dir()` when launching
    /// browser sandbox containers from inside another container.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_data_dir: Option<PathBuf>,
    /// Browserless container API compatibility mode (`v1` or `v2`).
    /// Must match the configured sandbox image.
    pub browserless_api_version: BrowserlessApiVersion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BrowserlessApiVersion {
    #[default]
    V1,
    V2,
}

impl fmt::Display for BrowserlessApiVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::V1 => f.write_str("v1"),
            Self::V2 => f.write_str("v2"),
        }
    }
}

fn default_sandbox_image() -> String {
    "docker.io/browserless/chrome".to_string()
}

fn default_container_prefix() -> String {
    "moltis-browser".to_string()
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            chrome_path: None,
            obscura_path: None,
            obscura_stealth: true,
            lightpanda_path: None,
            headless: true,
            viewport_width: 2560,
            viewport_height: 1440,
            device_scale_factor: 2.0,
            max_instances: 0, // 0 = unlimited, limited by memory
            memory_limit_percent: 90,
            idle_timeout_secs: 300,
            navigation_timeout_ms: 30000,
            user_agent: None,
            chrome_args: Vec::new(),
            sandbox_image: default_sandbox_image(),
            container_prefix: default_container_prefix(),
            allowed_domains: Vec::new(),
            low_memory_threshold_mb: 2048,
            persist_profile: true,
            profile_dir: None,
            container_host: "127.0.0.1".to_string(),
            host_data_dir: None,
            browserless_api_version: BrowserlessApiVersion::V1,
        }
    }
}

impl BrowserConfig {
    /// Resolve the effective Chrome profile directory, if profile persistence is enabled.
    ///
    /// Returns `Some(path)` when either `profile_dir` is set or `persist_profile` is true.
    /// Returns `None` when profiles should be ephemeral.
    #[must_use]
    pub fn resolved_profile_dir(&self) -> Option<PathBuf> {
        if let Some(ref dir) = self.profile_dir {
            Some(PathBuf::from(dir))
        } else if self.persist_profile {
            Some(moltis_config::data_dir().join("browser").join("profile"))
        } else {
            None
        }
    }
}

impl From<&moltis_config::schema::BrowserConfig> for BrowserConfig {
    fn from(cfg: &moltis_config::schema::BrowserConfig) -> Self {
        Self {
            enabled: cfg.enabled,
            chrome_path: cfg.chrome_path.clone(),
            obscura_path: cfg.obscura_path.clone(),
            obscura_stealth: cfg.obscura_stealth,
            lightpanda_path: cfg.lightpanda_path.clone(),
            headless: cfg.headless,
            viewport_width: cfg.viewport_width,
            viewport_height: cfg.viewport_height,
            device_scale_factor: cfg.device_scale_factor,
            max_instances: cfg.max_instances,
            memory_limit_percent: cfg.memory_limit_percent,
            idle_timeout_secs: cfg.idle_timeout_secs,
            navigation_timeout_ms: cfg.navigation_timeout_ms,
            user_agent: cfg.user_agent.clone(),
            chrome_args: cfg.chrome_args.clone(),
            sandbox_image: cfg.sandbox_image.clone(),
            container_prefix: default_container_prefix(),
            allowed_domains: cfg.allowed_domains.clone(),
            low_memory_threshold_mb: cfg.low_memory_threshold_mb,
            persist_profile: cfg.persist_profile,
            profile_dir: cfg.profile_dir.clone(),
            container_host: cfg.container_host.clone(),
            host_data_dir: None,
            browserless_api_version: match cfg.browserless_api_version {
                moltis_config::schema::BrowserlessApiVersion::V1 => BrowserlessApiVersion::V1,
                moltis_config::schema::BrowserlessApiVersion::V2 => BrowserlessApiVersion::V2,
            },
        }
    }
}

/// Returns `true` if a hostname is a well-known loopback, link-local, LAN, or
/// cloud-metadata name that should be blocked by default when no explicit
/// `allowed_domains` allowlist overrides it.
#[must_use]
pub fn is_blocked_internal_host(host: &str) -> bool {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "localhost"
            | "localhost.localdomain"
            | "ip6-localhost"
            | "ip6-loopback"
            | "metadata.google.internal"
            | "metadata.goog"
            | "instance-data"
            | "instance-data.ec2.internal"
    ) || normalized.ends_with(".localhost")
        || normalized.ends_with(".local")
        || normalized.ends_with(".internal")
}

fn normalize_host_for_allowlist(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

/// Check if a URL is allowed based on the allowed domains list and default
/// SSRF / scheme protections.
///
/// Always rejects invalid URLs and non-`http`/`https` schemes (such as
/// `file://`, `chrome://`, `javascript:`, `data:`).
///
/// When `allowed_domains` is empty, blocks loopback, private, link-local,
/// CGNAT, cloud-metadata, and IPv6-transition addresses/hostnames by default.
/// When `allowed_domains` is non-empty, only explicitly matching domains/hosts
/// are permitted (allowing operators to opt in to specific internal hosts).
pub fn is_domain_allowed(url: &str, allowed_domains: &[String]) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false; // Invalid URL, block it
    };

    if !matches!(parsed.scheme(), "http" | "https") {
        return false; // Block file://, chrome://, javascript:, data:, etc.
    }

    let Some(parsed_host) = parsed.host() else {
        return false; // No host, block it
    };

    if allowed_domains.is_empty() {
        return match parsed_host {
            url::Host::Ipv4(v4) => !moltis_common::ssrf::is_private_ip(&std::net::IpAddr::V4(v4)),
            url::Host::Ipv6(v6) => !moltis_common::ssrf::is_private_ip(&std::net::IpAddr::V6(v6)),
            url::Host::Domain(domain) => !is_blocked_internal_host(domain),
        };
    }

    let Some(host_str) = parsed.host_str() else {
        return false;
    };
    let host = normalize_host_for_allowlist(host_str);

    for raw_pattern in allowed_domains {
        let pattern = normalize_host_for_allowlist(raw_pattern);
        if pattern.is_empty() {
            continue;
        }
        if let Some(base) = pattern.strip_prefix("*.") {
            // Wildcard: *.example.com matches foo.example.com and example.com
            if host == base || host.ends_with(&format!(".{base}")) {
                return true;
            }
        } else if host == pattern {
            return true;
        }
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_domain_allowed_empty_list_allows_public_and_blocks_ssrf() {
        // Empty allowed_domains allows public http/https URLs...
        assert!(is_domain_allowed("https://example.com", &[]));
        assert!(is_domain_allowed("http://8.8.8.8/", &[]));

        // ...but blocks private/loopback/link-local/metadata/IPv6-transition URLs
        for blocked in [
            "http://127.0.0.1:18080/probe",
            "http://127.0.0.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://10.0.0.1/",
            "http://172.16.0.1/",
            "http://192.168.1.1/",
            "http://100.64.0.1/",
            "http://0.0.0.0/",
            "http://[::1]:8080/",
            "http://[fe80::1]/",
            "http://[fd00::1]/",
            "http://[::ffff:127.0.0.1]/",
            "http://[64:ff9b::a9fe:a9fe]/",
            "http://[2002:a9fe:a9fe::]/",
            "http://localhost:8080/",
            "http://sub.localhost/",
            "http://metadata.google.internal/computeMetadata/v1/",
            "http://metadata.goog/",
            "http://instance-data/",
            "http://printer.local/",
            "file:///etc/passwd",
            "chrome://settings",
            "chrome-extension://abcdef/index.html",
            "devtools://devtools/bundled/inspector.html",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "about:blank",
            "ftp://example.com/file",
        ] {
            assert!(
                !is_domain_allowed(blocked, &[]),
                "{blocked} should be blocked by default"
            );
        }
    }

    #[test]
    fn test_domain_allowed_explicit_allowlist_overrides_ssrf_but_keeps_scheme_guard() {
        let allowed = vec![
            "127.0.0.1".to_string(),
            "localhost".to_string(),
            "::1".to_string(),
        ];
        assert!(is_domain_allowed("http://127.0.0.1:18080/probe", &allowed));
        assert!(is_domain_allowed("http://localhost:3000/", &allowed));
        assert!(is_domain_allowed("http://[::1]:8080/", &allowed));
        assert!(!is_domain_allowed("http://169.254.169.254/", &allowed));
        // Dangerous schemes are never permitted even when an allowlist is set.
        assert!(!is_domain_allowed("file:///etc/passwd", &allowed));
        assert!(!is_domain_allowed("chrome://settings", &allowed));
    }

    #[test]
    fn test_domain_allowed_exact_match() {
        let allowed = vec!["example.com".to_string()];
        assert!(is_domain_allowed("https://example.com/path", &allowed));
        assert!(!is_domain_allowed("https://other.com", &allowed));
        assert!(!is_domain_allowed("https://sub.example.com", &allowed));
    }

    #[test]
    fn test_domain_allowed_wildcard() {
        let allowed = vec!["*.example.com".to_string()];
        assert!(is_domain_allowed("https://sub.example.com", &allowed));
        assert!(is_domain_allowed("https://foo.bar.example.com", &allowed));
        // Wildcard also matches the base domain
        assert!(is_domain_allowed("https://example.com", &allowed));
        assert!(!is_domain_allowed("https://notexample.com", &allowed));
    }

    #[test]
    fn test_domain_allowed_multiple() {
        let allowed = vec!["example.com".to_string(), "*.trusted.org".to_string()];
        assert!(is_domain_allowed("https://example.com", &allowed));
        assert!(is_domain_allowed("https://sub.trusted.org", &allowed));
        assert!(!is_domain_allowed("https://evil.com", &allowed));
    }

    #[test]
    fn test_domain_allowed_invalid_url() {
        let allowed = vec!["example.com".to_string()];
        assert!(!is_domain_allowed("not-a-url", &allowed));
        assert!(!is_domain_allowed("", &allowed));
    }

    #[test]
    fn test_browser_preference_default_is_auto() {
        assert_eq!(BrowserPreference::default(), BrowserPreference::Auto);
    }

    #[test]
    fn test_browser_preference_deserialize() {
        let value: BrowserPreference = match serde_json::from_str("\"brave\"") {
            Ok(value) => value,
            Err(error) => panic!("failed to deserialize browser preference: {error}"),
        };
        assert_eq!(value, BrowserPreference::Brave);
    }

    #[test]
    fn config_conversion_preserves_obscura_stealth_setting() {
        let source = moltis_config::schema::BrowserConfig {
            obscura_stealth: false,
            ..Default::default()
        };

        assert!(!BrowserConfig::from(&source).obscura_stealth);
    }

    #[test]
    fn renderless_browsers_do_not_support_screenshots() {
        assert!(!BrowserKind::Obscura.supports_screenshots());
        assert!(!BrowserKind::Lightpanda.supports_screenshots());
        assert!(BrowserKind::Chrome.supports_screenshots());
    }

    #[test]
    fn resolved_profile_dir_returns_path_by_default() {
        // Default config has persist_profile = true
        let config = BrowserConfig::default();
        let dir = config.resolved_profile_dir();
        assert!(dir.is_some());
        let path = dir.unwrap_or_default();
        assert!(path.ends_with("browser/profile"));
    }

    #[test]
    fn resolved_profile_dir_returns_none_when_disabled() {
        let config = BrowserConfig {
            persist_profile: false,
            ..BrowserConfig::default()
        };
        assert!(config.resolved_profile_dir().is_none());
    }

    #[test]
    fn resolved_profile_dir_uses_custom_path() {
        let config = BrowserConfig {
            profile_dir: Some("/custom/path".to_string()),
            ..BrowserConfig::default()
        };
        let dir = config.resolved_profile_dir();
        assert_eq!(dir, Some(PathBuf::from("/custom/path")));
    }

    #[test]
    fn resolved_profile_dir_custom_overrides_persist_flag() {
        let config = BrowserConfig {
            persist_profile: false,
            profile_dir: Some("/override".to_string()),
            ..BrowserConfig::default()
        };
        // profile_dir takes precedence, implicitly enabling persistence
        assert!(config.resolved_profile_dir().is_some());
    }
}
