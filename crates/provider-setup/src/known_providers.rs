pub use moonkit_provider_setup::{AuthType, KnownProvider};

/// Preserve the Moltis picker and its local inference feature gate. The shared
/// catalog also covers providers that Moltis currently only exposes via config.
pub fn known_providers() -> Vec<KnownProvider> {
    let mut providers = moonkit_provider_setup::known_providers();
    providers.retain(|provider| {
        !matches!(provider.name, "deepinfra" | "alibaba-coding")
            && (cfg!(feature = "local-llm") || provider.name != "local-llm")
    });
    providers
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_providers_have_valid_auth_types() {
        for p in known_providers() {
            assert!(
                p.auth_type == AuthType::ApiKey
                    || p.auth_type == AuthType::Oauth
                    || p.auth_type == AuthType::Local,
                "invalid auth type for {}: {}",
                p.name,
                p.auth_type
            );
        }
    }

    #[test]
    fn api_key_providers_have_env_key() {
        for p in known_providers() {
            if p.auth_type == AuthType::ApiKey {
                assert!(
                    p.env_key.is_some(),
                    "api-key provider {} missing env_key",
                    p.name
                );
            }
        }
    }

    #[test]
    fn oauth_providers_have_no_env_key() {
        for p in known_providers() {
            if p.auth_type == AuthType::Oauth {
                assert!(
                    p.env_key.is_none(),
                    "oauth provider {} should not have env_key",
                    p.name
                );
            }
        }
    }

    #[test]
    fn local_providers_have_no_env_key() {
        for p in known_providers() {
            if p.auth_type == AuthType::Local {
                assert!(
                    p.env_key.is_none(),
                    "local provider {} should not have env_key",
                    p.name
                );
            }
        }
    }

    #[test]
    fn known_provider_names_unique() {
        let providers = known_providers();
        let mut names: Vec<&str> = providers.iter().map(|p| p.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), providers.len());
    }

    #[test]
    fn known_providers_include_new_providers() {
        let providers = known_providers();
        let names: Vec<&str> = providers.iter().map(|p| p.name).collect();
        // All new OpenAI-compatible providers
        assert!(names.contains(&"mistral"), "missing mistral");
        assert!(names.contains(&"openrouter"), "missing openrouter");
        assert!(names.contains(&"cerebras"), "missing cerebras");
        assert!(names.contains(&"minimax"), "missing minimax");
        assert!(names.contains(&"moonshot"), "missing moonshot");
        assert!(names.contains(&"zai"), "missing zai");
        assert!(names.contains(&"zai-code"), "missing zai-code");
        assert!(names.contains(&"kimi-code"), "missing kimi-code");
        assert!(names.contains(&"venice"), "missing venice");
        assert!(names.contains(&"nearai"), "missing nearai");
        assert!(names.contains(&"ollama"), "missing ollama");
        assert!(names.contains(&"lmstudio"), "missing lmstudio");
        // OAuth providers
        assert!(names.contains(&"github-copilot"), "missing github-copilot");
    }

    #[test]
    fn lmstudio_is_local_only_with_optional_key() {
        let providers = known_providers();
        let lmstudio = providers
            .iter()
            .find(|p| p.name == "lmstudio")
            .expect("lmstudio not in known_providers");
        assert_eq!(lmstudio.auth_type, AuthType::ApiKey);
        assert!(
            lmstudio.key_optional,
            "lmstudio runs locally and must not require an API key"
        );
        assert!(
            lmstudio.is_local_only(),
            "lmstudio must be filtered out of cloud deployments"
        );
        assert_eq!(lmstudio.env_key, Some("LMSTUDIO_API_KEY"));
        assert_eq!(
            lmstudio.default_base_url,
            Some("http://127.0.0.1:1234/v1"),
            "lmstudio default base URL must match LM Studio's default server port"
        );
    }

    #[test]
    fn is_local_only_is_superset_of_legacy_check() {
        for p in known_providers() {
            let legacy = p.auth_type == AuthType::Local || p.name == "ollama";
            let typed = p.is_local_only();
            assert!(
                typed || !legacy,
                "{}: legacy says local but typed disagrees",
                p.name
            );
        }
    }

    #[test]
    fn github_copilot_is_oauth_provider() {
        let providers = known_providers();
        let copilot = providers
            .iter()
            .find(|p| p.name == "github-copilot")
            .expect("github-copilot not in known_providers");
        assert_eq!(copilot.auth_type, AuthType::Oauth);
        assert!(copilot.env_key.is_none());
    }

    #[test]
    fn new_api_key_providers_have_correct_env_keys() {
        let expected = [
            ("mistral", "MISTRAL_API_KEY"),
            ("openrouter", "OPENROUTER_API_KEY"),
            ("cerebras", "CEREBRAS_API_KEY"),
            ("minimax", "MINIMAX_API_KEY"),
            ("moonshot", "MOONSHOT_API_KEY"),
            ("zai", "Z_API_KEY"),
            ("zai-code", "Z_CODE_API_KEY"),
            ("kimi-code", "KIMI_API_KEY"),
            ("venice", "VENICE_API_KEY"),
            ("nearai", "NEARAI_API_KEY"),
            ("ollama", "OLLAMA_API_KEY"),
            ("lmstudio", "LMSTUDIO_API_KEY"),
        ];
        let providers = known_providers();
        for (name, env_key) in expected {
            let provider = providers
                .iter()
                .find(|p| p.name == name)
                .unwrap_or_else(|| panic!("missing provider: {name}"));
            assert_eq!(provider.env_key, Some(env_key), "wrong env_key for {name}");
            assert_eq!(provider.auth_type, AuthType::ApiKey);
        }
    }
}
