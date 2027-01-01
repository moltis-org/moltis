pub use moonkit_providers::{DiscoveredModel, catalog_to_discovered};
pub(crate) use moonkit_providers::{
    merge_discovered_with_fallback_catalog, merge_preferred_and_discovered_models,
};

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use {super::*, crate::ModelCapabilities};

    #[test]
    fn merge_discovered_with_fallback_keeps_discovered_when_non_empty() {
        let merged = merge_discovered_with_fallback_catalog(
            vec![
                DiscoveredModel::new("live-a", "Live A"),
                DiscoveredModel::new("live-b", "Live B"),
            ],
            vec![
                DiscoveredModel::new("live-a", "Fallback A"),
                DiscoveredModel::new("fallback-only", "Fallback Only"),
            ],
        );

        let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["live-a", "live-b"]);
    }

    #[test]
    fn merge_discovered_with_fallback_uses_fallback_when_discovered_empty() {
        let merged = merge_discovered_with_fallback_catalog(Vec::new(), vec![
            DiscoveredModel::new("fallback-a", "Fallback A"),
            DiscoveredModel::new("fallback-b", "Fallback B"),
        ]);

        let ids: Vec<&str> = merged.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["fallback-a", "fallback-b"]);
    }

    #[test]
    fn merge_discovered_with_fallback_preserves_responses_api_capability() {
        let live = DiscoveredModel::new("gpt-5.6-luna", "GPT-5.6 Luna")
            .with_capabilities(ModelCapabilities::infer("gpt-5.6-luna"));
        let mut fallback_capabilities = ModelCapabilities::infer("gpt-5.6-luna");
        fallback_capabilities.requires_responses_api = true;
        let fallback = DiscoveredModel::new("gpt-5.6-luna", "GPT-5.6 Luna (Fallback)")
            .with_capabilities(fallback_capabilities);

        let merged = merge_discovered_with_fallback_catalog(vec![live], vec![fallback]);
        let capabilities = merged[0].capabilities.expect("capabilities should merge");

        assert!(capabilities.requires_responses_api);
        assert_eq!(capabilities.context_window, 1_050_000);
    }
}
