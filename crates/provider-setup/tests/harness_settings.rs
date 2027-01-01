//! Offline public settings contract, including the config-only entries and local alias.
use std::{collections::BTreeSet, sync::Arc};

use {
    moltis_config::schema::{KNOWN_PROVIDER_NAMES, ProviderEntry, ProvidersConfig},
    moltis_provider_setup::{KeyStore, LiveProviderSetupService, known_providers},
    moltis_providers::ProviderRegistry,
    moltis_service_traits::ProviderSetupService,
    serde_json::json,
    tokio::sync::RwLock,
};

#[test]
fn settings_cover_configured_providers() {
    let mut expected: BTreeSet<_> = KNOWN_PROVIDER_NAMES.iter().copied().collect();
    let mut shared = BTreeSet::new();
    for descriptor in moonkit_provider_setup::known_providers() {
        assert!(
            shared.insert(descriptor.name),
            "duplicate {}",
            descriptor.name
        );
    }
    assert_eq!(
        moonkit_provider_setup::known_provider("local"),
        moonkit_provider_setup::known_provider("local-llm")
    );
    shared.insert("local");
    assert_eq!(shared, expected);
    // Config alias, two runtime-only services, and a compile-time backend.
    for name in ["local", "deepinfra", "alibaba-coding"] {
        assert!(expected.remove(name));
    }
    if !cfg!(feature = "local-llm") {
        assert!(expected.remove("local-llm"));
    }
    let mut actual = BTreeSet::new();
    for descriptor in known_providers() {
        assert!(
            actual.insert(descriptor.name),
            "duplicate {}",
            descriptor.name
        );
    }
    assert_eq!(actual, expected);
}

#[test]
fn legacy_provider_names_resolve_to_the_same_settings() {
    for (alias, expected) in [
        (" Claude ", "anthropic"),
        ("google_gemini", "gemini"),
        ("grok", "xai"),
        ("local", "local-llm"),
        ("z.ai", "zai"),
        ("zhipu-code", "zai-code"),
        ("dashscope-coding", "alibaba-coding"),
        ("near-ai-cloud", "nearai"),
        ("custom-loopback", "custom-loopback"),
    ] {
        let original = moltis_config::normalize_provider_name(alias);
        assert_eq!(original.as_deref(), Some(expected), "{alias}");
        assert_eq!(
            moonkit_provider_setup::normalize_provider_name(alias),
            original,
            "{alias}"
        );
    }
}

#[test]
fn provider_settings_preserve_aliases_and_wire_options() -> Result<(), serde_json::Error> {
    let settings = json!({
        "enabled":false, "base_url":"http://127.0.0.1:9999/v1", "alias":"work",
        "stream_transport":"auto", "wire_api":"responses", "tool_mode":"text",
        "models":["fixture-chat"], "strict_tools":false, "fetch_models":false,
        "policy":{"allow":["read"],"deny":["exec"],"profile":null},
        "cache_retention":"long", "idle_timeout_secs":30, "probe_timeout_secs":45,
        "model_overrides":{"fixture-chat":{"context_window":8192}}
    });
    let mut legacy = settings.clone();
    legacy["url"] = legacy["base_url"].take();
    if let Some(object) = legacy.as_object_mut() {
        object.remove("base_url");
    }
    let input = json!({"offered":["local-llm"], "local":legacy,"show_legacy_models":true});
    let config: ProvidersConfig = serde_json::from_value(input.clone())?;
    let shared: moonkit_llm::ProvidersConfig = serde_json::from_value(input)?;
    assert_eq!(
        serde_json::to_value(&config)?,
        serde_json::to_value(&shared)?
    );
    assert_eq!(
        shared.is_enabled("local-llm"),
        config.is_enabled("local-llm")
    );
    assert_eq!(serde_json::to_value(shared.get("local-llm"))?, settings);
    assert!(config.show_legacy_models);
    assert!(!config.is_enabled("local-llm"));
    assert!(!config.is_enabled("openai"));
    assert_eq!(serde_json::to_value(config.get("local-llm"))?, settings);
    Ok(())
}

#[tokio::test]
async fn saved_custom_settings_reach_picker_without_credentials()
-> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    moltis_config::set_config_dir(dir.path().to_owned());
    moltis_config::set_data_dir(dir.path().to_owned());
    let store = KeyStore::new();
    let name = "custom-loopback";
    let endpoint = "http://127.0.0.1:9999/v1";
    let key = "fixture-never-in-picker";
    store.save_config(name, Some(key.into()), Some(endpoint.into()), None)?;
    store.save_config(
        name,
        None,
        None,
        Some(vec![
            format!("{name}::fixture-chat@reasoning-high"),
            "fixture-chat".into(),
            "  ".into(),
            "other".into(),
        ]),
    )?;
    assert_eq!(store.load(name).as_deref(), Some(key));

    // Explicitly disable built-ins to prevent discovery of real user accounts.
    let config = ProvidersConfig {
        offered: vec!["openai".into(), "anthropic".into()],
        providers: KNOWN_PROVIDER_NAMES
            .iter()
            .map(|id| {
                (id.to_string(), ProviderEntry {
                    enabled: false,
                    ..Default::default()
                })
            })
            .collect(),
        ..Default::default()
    };
    let service = LiveProviderSetupService::new(
        Arc::new(RwLock::new(ProviderRegistry::empty())),
        config,
        None,
    );
    let snapshot = service.available().await?;
    assert!(!snapshot.to_string().contains(key));
    let rows = snapshot.as_array().ok_or("missing settings rows")?;
    let names: Vec<_> = rows.iter().filter_map(|row| row["name"].as_str()).collect();
    assert_eq!(names, ["openai", "anthropic", name]);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row["uiOrder"], index);
        assert!(row.get("apiKey").is_none());
    }
    let custom = rows.last().ok_or("missing custom provider")?;
    assert_eq!(custom["isCustom"], true);
    assert_eq!(custom["configured"], true);
    assert_eq!(custom["baseUrl"], endpoint);
    assert_eq!(custom["model"], "fixture-chat");
    assert_eq!(custom["models"], json!(["fixture-chat", "other"]));
    store.remove(name)?;
    let snapshot = service.available().await?;
    assert!(
        !snapshot
            .as_array()
            .is_some_and(|rows| rows.iter().any(|row| row["name"] == name))
    );
    assert_eq!(store.load(name), None);
    Ok(())
}

#[test]
fn custom_model_instances_keep_their_settings() -> Result<(), Box<dyn std::error::Error>> {
    let mut config: ProvidersConfig = serde_json::from_value(json!({
        "offered":["custom-a","custom-b"],
        "custom-a":{"base_url":"http://127.0.0.1:3001/v1","api_key":"fixture","models":["shared"],
            "tool_mode":"native","model_overrides":{"shared":{"context_window":8192}}},
        "custom-b":{"base_url":"http://127.0.0.1:3002/v1","api_key":"fixture","models":["shared"],
            "tool_mode":"off","probe_timeout_secs":67},
        "custom-disabled":{"base_url":"http://127.0.0.1:3003/v1","api_key":"fixture",
            "models":["shared"],"enabled":false},
        "custom-keyless":{"base_url":"http://127.0.0.1:3004/v1","models":["shared"]}
    }))?;
    // Subscription discovery is independent of the offered list.
    for name in KNOWN_PROVIDER_NAMES {
        config.providers.entry((*name).into()).or_default().enabled = false;
    }
    let registry = ProviderRegistry::from_config_with_static_catalogs(
        &config,
        &Default::default(),
        [("shared".to_owned(), 65536)].into(),
    );
    let a = registry.get("custom-a::shared").ok_or("missing custom-a")?;
    let b = registry.get("custom-b::shared").ok_or("missing custom-b")?;
    assert_eq!(a.name(), "custom-a");
    assert_eq!(b.name(), "custom-b");
    assert!(a.supports_tools());
    assert!(!b.supports_tools());
    assert_eq!(a.context_window(), 8192);
    assert_eq!(b.context_window(), 65536);
    assert_eq!(b.probe_timeout().as_secs(), 67);
    let registered: BTreeSet<_> = registry
        .list_models()
        .iter()
        .map(|model| model.id.as_str())
        .collect();
    assert_eq!(
        registered,
        BTreeSet::from(["custom-a::shared", "custom-b::shared"])
    );
    Ok(())
}
