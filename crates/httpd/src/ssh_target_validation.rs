//! Strict validation for SSH target (`user@host` / `host`) and hostname arguments
//! passed to OpenSSH subprocesses (`ssh -G`, `ssh-keyscan`).

const MAX_SSH_TARGET_LEN: usize = 255;

fn is_valid_ssh_host_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'[' | b']')
}

fn is_valid_ssh_user_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')
}

/// Validate a resolved hostname before passing it to `ssh-keyscan`.
pub(crate) fn validate_ssh_hostname(host: &str) -> crate::error::Result<String> {
    let host = host.trim();
    if host.is_empty()
        || host.len() > MAX_SSH_TARGET_LEN
        || host.starts_with('-')
        || !host.bytes().all(is_valid_ssh_host_char)
    {
        return Err(crate::Error::Ssh(
            "hostname must be a valid host or IP address without whitespace, control characters, or leading '-'"
                .into(),
        ));
    }
    Ok(host.to_string())
}

/// Validate an SSH target string (`host` or `user@host`), rejecting leading `-`
/// flags, whitespace, control characters, and shell metacharacters.
pub(crate) fn validate_ssh_target(target: &str) -> Result<&str, &'static str> {
    let target = target.trim();
    if target.is_empty() {
        return Err("target is required");
    }
    if target.starts_with('-') {
        return Err("target must be a user@host or hostname, not an ssh option");
    }
    if target.len() > MAX_SSH_TARGET_LEN {
        return Err("target exceeds maximum length");
    }
    let host = if let Some((user, host)) = target.split_once('@') {
        if user.is_empty() || !user.bytes().all(is_valid_ssh_user_char) || host.contains('@') {
            return Err("target contains invalid ssh user or host characters");
        }
        host
    } else {
        target
    };
    if host.is_empty() || host.starts_with('-') || !host.bytes().all(is_valid_ssh_host_char) {
        return Err("target contains invalid ssh host characters");
    }
    Ok(target)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn accepts_valid_targets_and_hosts() {
        for good in [
            "example.com",
            "deploy@10.0.0.1",
            "root@[::1]",
            "prod_box-1",
            "user.name@sub-1.example.com",
        ] {
            assert_eq!(validate_ssh_target(good).unwrap(), good);
        }
        for host in ["example.com", "10.0.0.1", "[::1]", "prod_box-1"] {
            assert_eq!(validate_ssh_hostname(host).unwrap(), host);
        }
    }

    #[test]
    fn rejects_option_injection_and_malformed_targets() {
        assert_eq!(
            validate_ssh_target("  -oProxyCommand=sh ").unwrap_err(),
            "target must be a user@host or hostname, not an ssh option"
        );
        for bad in [
            "",
            "   ",
            "user@-host",
            "host name",
            "host\n-oProxyCommand=id",
            "host\0evil",
            "user@host;id",
            "a@b@c",
            "@host",
            "user@",
            &"a".repeat(MAX_SSH_TARGET_LEN + 1),
        ] {
            assert!(validate_ssh_target(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn rejects_invalid_hostnames() {
        for bad in [
            "",
            "-oProxyCommand=id",
            "-H",
            "host with space",
            "host\nline2",
            "host;id",
            "user@host",
            &"h".repeat(MAX_SSH_TARGET_LEN + 1),
        ] {
            assert!(validate_ssh_hostname(bad).is_err(), "should reject {bad:?}");
        }
    }
}
