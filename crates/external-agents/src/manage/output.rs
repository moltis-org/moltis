//! Parsing of untrusted login CLI output: ANSI stripping, sign-in URL
//! extraction against a per-agent host allowlist, and device codes.

use crate::manage::catalog::AgentId;

/// Strips ANSI CSI/OSC escape sequences and control characters.
#[must_use]
pub fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek() {
                Some('[') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                },
                Some(']') => {
                    chars.next();
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                },
                _ => {},
            }
        } else if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

/// Official sign-in domains per agent. Terminal output is untrusted, so URLs
/// outside these domains are never surfaced as tappable links.
fn allowed_auth_domains(agent: AgentId) -> &'static [&'static str] {
    match agent {
        AgentId::Claude => &["claude.ai", "claude.com", "anthropic.com"],
        AgentId::Codex => &["openai.com", "chatgpt.com"],
        AgentId::Copilot => &["github.com"],
        AgentId::Gemini | AgentId::Antigravity => &["accounts.google.com", "google.com"],
        AgentId::Muse => &["muse.ai"],
        AgentId::Kimi => &["kimi.com", "moonshot.cn", "moonshot.ai"],
        AgentId::Opencode | AgentId::Pi => &[
            "opencode.ai",
            "claude.ai",
            "anthropic.com",
            "openai.com",
            "chatgpt.com",
            "github.com",
            "accounts.google.com",
        ],
        AgentId::Augment
        | AgentId::Kiro
        | AgentId::Openclaw
        | AgentId::Openhands
        | AgentId::MinimaxCode
        | AgentId::Stakpak
        | AgentId::FastAgent => &[],
    }
}

/// True iff `candidate` is an HTTPS URL without userinfo or custom port whose
/// host is an exact or subdomain match of `agent`'s allowed domains.
#[must_use]
pub fn is_allowed_auth_url(agent: AgentId, candidate: &str) -> bool {
    let Some(rest) = candidate.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains(['@', '\\', '%']) {
        return false;
    }
    let host = match authority.split_once(':') {
        Some((host, "443")) => host,
        Some(_) => return false,
        None => authority,
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || !host.is_ascii() {
        return false;
    }
    allowed_auth_domains(agent).iter().any(|allowed| {
        host == *allowed
            || host
                .strip_suffix(allowed)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

/// Extracts the first allowlisted `https://` URL on `line`.
#[must_use]
pub fn extract_url_for_agent(agent: AgentId, line: &str) -> Option<String> {
    let mut rest = line;
    while let Some(start) = rest.find("https://") {
        let tail = &rest[start..];
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')'))
            .unwrap_or(tail.len());
        let candidate = tail[..end].trim_end_matches(['.', ',', ';']);
        if is_allowed_auth_url(agent, candidate) {
            return Some(candidate.to_owned());
        }
        rest = &tail[end.max("https://".len())..];
    }
    None
}

/// Extracts a device authorization user code like `ABCD-1234` or `WDJB-MJHT`.
#[must_use]
pub fn extract_device_code(line: &str) -> Option<String> {
    line.split_whitespace().find_map(|raw| {
        let token = raw.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
        let (left, right) = token.split_once('-')?;
        let part_ok = |part: &str| {
            (4..=5).contains(&part.len())
                && part
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        };
        let has_letter = token.chars().any(|c| c.is_ascii_uppercase());
        (!right.contains('-') && part_ok(left) && part_ok(right) && has_letter)
            .then(|| token.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_csi_osc_and_controls() {
        assert_eq!(strip_ansi("\x1b[1;32mhello\x1b[0m"), "hello");
        assert_eq!(
            strip_ansi("\x1b]8;;https://evil.example\x07link\x1b]8;;\x07"),
            "link"
        );
        assert_eq!(strip_ansi("\x1b]0;title\x1b\\text"), "text");
        assert_eq!(strip_ansi("a\rb\x07c\td"), "abc\td");
    }

    #[test]
    fn allowlist_accepts_official_hosts() {
        assert!(is_allowed_auth_url(
            AgentId::Claude,
            "https://claude.ai/oauth/authorize?code=true"
        ));
        assert!(is_allowed_auth_url(
            AgentId::Claude,
            "https://console.anthropic.com/oauth"
        ));
        assert!(is_allowed_auth_url(
            AgentId::Codex,
            "https://auth.openai.com/codex/device"
        ));
        assert!(is_allowed_auth_url(
            AgentId::Copilot,
            "https://github.com/login/device"
        ));
        assert!(is_allowed_auth_url(
            AgentId::Gemini,
            "https://accounts.google.com:443/o/oauth2/v2/auth"
        ));
        assert!(is_allowed_auth_url(AgentId::Claude, "https://claude.ai./x"));
    }

    #[test]
    fn allowlist_rejects_lookalikes_and_tricks() {
        for url in [
            "http://claude.ai/oauth",
            "https://claude.ai.evil.com/oauth",
            "https://evilclaude.ai/oauth",
            "https://notanthropic.com/",
            "https://claude.ai@evil.com/",
            "https://user:pass@claude.ai/",
            "https://claude.ai:8443/",
            "https://claude.ai\\@evil.com/",
            "https://claude%2eai/",
            "https://clаude.ai/",
            "https:///claude.ai",
            "https://",
            "javascript:alert(1)//claude.ai",
        ] {
            assert!(!is_allowed_auth_url(AgentId::Claude, url), "{url}");
        }
        assert!(!is_allowed_auth_url(
            AgentId::Codex,
            "https://claude.ai/oauth"
        ));
        assert!(!is_allowed_auth_url(
            AgentId::Kiro,
            "https://github.com/login/device"
        ));
    }

    #[test]
    fn antigravity_and_muse_allowlists() {
        assert!(is_allowed_auth_url(
            AgentId::Antigravity,
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=x"
        ));
        assert!(!is_allowed_auth_url(
            AgentId::Antigravity,
            "https://accounts.google.com.evil.io/"
        ));
        assert!(!is_allowed_auth_url(
            AgentId::Antigravity,
            "https://muse.ai/login"
        ));
        assert!(is_allowed_auth_url(
            AgentId::Muse,
            "https://app.muse.ai/device"
        ));
        assert!(is_allowed_auth_url(AgentId::Muse, "https://muse.ai/login"));
        assert!(!is_allowed_auth_url(
            AgentId::Muse,
            "https://amuse.ai/login"
        ));
        assert!(!is_allowed_auth_url(
            AgentId::Muse,
            "https://muse.ai.example/"
        ));
        assert!(!is_allowed_auth_url(
            AgentId::Muse,
            "https://accounts.google.com/"
        ));
    }

    #[test]
    fn extracts_first_allowed_url_skipping_others() {
        let line = "Visit https://evil.com/phish or open https://github.com/login/device.";
        assert_eq!(
            extract_url_for_agent(AgentId::Copilot, line).as_deref(),
            Some("https://github.com/login/device")
        );
        let line = "Browse to <https://claude.ai/oauth/authorize?x=1&y=2>";
        assert_eq!(
            extract_url_for_agent(AgentId::Claude, line).as_deref(),
            Some("https://claude.ai/oauth/authorize?x=1&y=2")
        );
        assert_eq!(
            extract_url_for_agent(AgentId::Claude, "https://evil.com https://x.io"),
            None
        );
        assert_eq!(extract_url_for_agent(AgentId::Claude, "no url"), None);
    }

    #[test]
    fn extracts_device_codes() {
        assert_eq!(
            extract_device_code("Enter code: WDJB-MJHT").as_deref(),
            Some("WDJB-MJHT")
        );
        assert_eq!(
            extract_device_code("one-time code (ABCD-1234).").as_deref(),
            Some("ABCD-1234")
        );
        assert_eq!(
            extract_device_code("code ABCDE-12345").as_deref(),
            Some("ABCDE-12345")
        );
        assert_eq!(extract_device_code("1234-5678"), None);
        assert_eq!(extract_device_code("abcd-efgh"), None);
        assert_eq!(extract_device_code("AB-CD"), None);
        assert_eq!(extract_device_code("ABCD-EFGH-IJKL"), None);
        assert_eq!(extract_device_code("re-run the command"), None);
    }
}
