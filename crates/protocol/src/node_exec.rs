pub use moonkit_exec::{
    SAFE_ENV_ALLOWLIST, SAFE_ENV_PREFIX_ALLOWLIST, SYSTEM_EXEC_COMMAND, SystemExecReply,
    SystemExecRequest, filter_remote_env, is_safe_remote_env_key, is_valid_env_key,
};

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use {
        crate::{SystemExecReply, SystemExecRequest, filter_remote_env},
        serde_json::json,
        std::{collections::HashMap, time::Duration},
    };

    #[test]
    fn host_and_worker_match_v1_wire() {
        let env = HashMap::from([
            ("PATH".into(), "unsafe".into()),
            ("LC_ALL".into(), "C".into()),
        ]);
        let request = SystemExecRequest::for_host(
            "printf".into(),
            vec!["".into()],
            Some("sub"),
            Some(&env),
            Duration::from_secs(3),
        );
        let wire = json!({"program":"printf","args":[""],"cwd":"sub","env":{"LC_ALL":"C"},"timeoutMs":3000});
        assert_eq!(serde_json::to_value(&request).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<SystemExecRequest>(wire).unwrap(),
            request
        );
        assert_eq!(
            request.effective_timeout(Duration::ZERO),
            Duration::from_millis(1)
        );
        for value in [
            json!({"stdout":"","stderr":"bad","exitCode":-1}),
            json!({"error":"denied"}),
        ] {
            let reply: SystemExecReply = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(&reply).unwrap(), value);
            assert_eq!(SystemExecReply::from_gateway_result(&value), reply);
        }
        let mixed = json!({"stdout":"old","error":"ignored"});
        assert!(serde_json::from_value::<SystemExecReply>(mixed.clone()).is_err());
        assert_eq!(
            SystemExecReply::from_gateway_result(&mixed),
            SystemExecReply::Completed {
                stdout: "old".into(),
                stderr: String::new(),
                exit_code: 0
            }
        );
        assert!(
            serde_json::from_value::<SystemExecRequest>(json!({"argv":["pwd"],"timeoutMs":50}))
                .is_err()
        );
    }

    #[test]
    fn request_preserves_argument_boundaries() {
        let value = serde_json::json!({
            "program": "/usr/bin/printf",
            "args": ["a b", "; touch /tmp/nope", "$(id)", "*", "x&&y"],
            "timeoutMs": 1000,
        });

        let request: SystemExecRequest = serde_json::from_value(value).unwrap();
        assert_eq!(request.args, [
            "a b",
            "; touch /tmp/nope",
            "$(id)",
            "*",
            "x&&y"
        ]);
    }

    #[test]
    fn legacy_shell_command_is_rejected() {
        let value = serde_json::json!({
            "command": "echo hello; id",
            "timeoutMs": 1000,
        });

        assert!(serde_json::from_value::<SystemExecRequest>(value).is_err());
    }

    #[test]
    fn remote_environment_is_allowlisted() {
        let env = HashMap::from([
            ("TERM".into(), "xterm".into()),
            ("LC_ALL".into(), "C".into()),
            ("LC_$(id)".into(), "bad".into()),
            ("PATH".into(), "/tmp".into()),
            ("LD_PRELOAD".into(), "/tmp/evil.so".into()),
            ("NODE_OPTIONS".into(), "--require=/tmp/evil".into()),
        ]);

        let filtered = filter_remote_env(&env);
        assert_eq!(filtered.get("TERM").map(String::as_str), Some("xterm"));
        assert_eq!(filtered.get("LC_ALL").map(String::as_str), Some("C"));
        assert_eq!(filtered.len(), 2);
    }
}
