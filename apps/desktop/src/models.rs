//! Group daemon model entries by base model and separate `@reasoning-*` effort variants.
//!
//! `models.list` emits each reasoning-capable model once as a base entry and once per
//! `@reasoning-<level>` variant. Grouping those variants under their base model keeps
//! the desktop model picker compact while letting the user pick reasoning effort
//! independently beside it.

use std::{borrow::Cow, collections::HashMap};

use moltis_client::protocol::client_api::ModelEntry;

/// Separator between a base model ID and its reasoning effort tag.
pub const REASONING_SEP: &str = "@reasoning-";

/// Canonical ordering for standard reasoning effort levels.
const STANDARD_EFFORTS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// Split a model ID into `(base_id, optional effort tag)`.
///
/// Examples:
/// - `"deepseek::deepseek-flash@reasoning-high"` -> `("deepseek::deepseek-flash", Some("high"))`
/// - `"deepseek::deepseek-flash"` -> `("deepseek::deepseek-flash", None)`
#[must_use]
pub fn split_reasoning_suffix(model_id: &str) -> (&str, Option<&str>) {
    match model_id.rsplit_once(REASONING_SEP) {
        Some((base, effort)) if !base.is_empty() && !effort.is_empty() => (base, Some(effort)),
        _ => (model_id, None),
    }
}

/// Returns `true` if `model_id` is a `@reasoning-*` virtual variant.
#[must_use]
pub fn is_reasoning_variant(model_id: &str) -> bool {
    split_reasoning_suffix(model_id).1.is_some()
}

/// Build the effective model ID sent to the daemon from a base ID and optional effort.
#[must_use]
pub fn with_reasoning_effort(base_id: &str, effort: Option<&str>) -> String {
    match effort.filter(|effort| !effort.is_empty()) {
        Some(effort) => format!("{base_id}{REASONING_SEP}{effort}"),
        None => base_id.to_string(),
    }
}

/// Human-readable label for a reasoning effort level (`None` means off).
#[must_use]
pub fn effort_label(effort: Option<&str>) -> Cow<'_, str> {
    match effort.filter(|effort| !effort.is_empty()) {
        None => Cow::Borrowed("Off"),
        Some("minimal") => Cow::Borrowed("Minimal"),
        Some("low") => Cow::Borrowed("Low"),
        Some("medium") => Cow::Borrowed("Medium"),
        Some("high") => Cow::Borrowed("High"),
        Some("xhigh") => Cow::Borrowed("Extra High"),
        Some("max") => Cow::Borrowed("Max"),
        Some(other) => Cow::Borrowed(other),
    }
}

/// A base model with its grouped reasoning effort variants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelGroup {
    /// Base model ID (without any `@reasoning-*` suffix).
    pub id: String,
    /// Provider name.
    pub provider: String,
    /// Display name for the base model.
    pub display_name: String,
    /// Whether the plain base model (reasoning off) is present and selectable.
    pub has_base: bool,
    /// Available reasoning effort tags (e.g. `["minimal", "low", "medium", "high", "xhigh", "max"]`).
    pub efforts: Vec<String>,
    /// Whether the base model or any of its variants is preferred.
    pub preferred: bool,
}

impl ModelGroup {
    /// Whether this model exposes selectable reasoning effort levels.
    #[must_use]
    pub fn supports_reasoning(&self) -> bool {
        !self.efforts.is_empty()
    }

    /// Whether `effort` is supported by this model group.
    #[must_use]
    pub fn supports_effort(&self, effort: &str) -> bool {
        self.efforts.iter().any(|candidate| candidate == effort)
    }

    /// Resolve the effective model ID when selecting this base model while
    /// `current_effort` is active.
    #[must_use]
    pub fn select_model_id(&self, current_effort: Option<&str>) -> String {
        if let Some(effort) = current_effort.filter(|effort| self.supports_effort(effort)) {
            return with_reasoning_effort(&self.id, Some(effort));
        }
        if self.has_base {
            return self.id.clone();
        }
        if let Some(first) = self.efforts.first() {
            return with_reasoning_effort(&self.id, Some(first));
        }
        self.id.clone()
    }
}

/// Group flat `models.list` entries so each base model appears once with its
/// reasoning efforts attached.
#[must_use]
pub fn group_models(models: &[ModelEntry]) -> Vec<ModelGroup> {
    let mut groups: Vec<ModelGroup> = Vec::new();
    let mut index_by_base: HashMap<String, usize> = HashMap::new();
    let mut supports_reasoning_flags: Vec<bool> = Vec::new();

    for entry in models {
        let (base_id, effort) = split_reasoning_suffix(&entry.id);
        let group_idx = if let Some(&idx) = index_by_base.get(base_id) {
            idx
        } else {
            let idx = groups.len();
            let display_name = match effort {
                Some(tag) => strip_reasoning_display_suffix(entry.name(), tag),
                None => entry.name().to_string(),
            };
            groups.push(ModelGroup {
                id: base_id.to_string(),
                provider: entry.provider.clone(),
                display_name,
                has_base: effort.is_none(),
                efforts: Vec::new(),
                preferred: entry.preferred,
            });
            supports_reasoning_flags.push(entry.supports_reasoning);
            index_by_base.insert(base_id.to_string(), idx);
            idx
        };

        let group = &mut groups[group_idx];
        group.preferred |= entry.preferred;
        supports_reasoning_flags[group_idx] |= entry.supports_reasoning;

        match effort {
            None => {
                group.has_base = true;
                group.display_name = entry.name().to_string();
                if group.provider.is_empty() && !entry.provider.is_empty() {
                    group.provider.clone_from(&entry.provider);
                }
            },
            Some(tag) => {
                if !group.efforts.iter().any(|existing| existing == tag) {
                    group.efforts.push(tag.to_string());
                }
            },
        }
    }

    for (group, supports_reasoning) in groups.iter_mut().zip(supports_reasoning_flags) {
        if group.efforts.is_empty() && supports_reasoning {
            group
                .efforts
                .extend(STANDARD_EFFORTS.iter().map(|tag| (*tag).to_string()));
        } else if group.efforts.len() > 1 {
            group
                .efforts
                .sort_by(|a, b| effort_sort_key(a).cmp(&effort_sort_key(b)));
        }
    }

    groups
}

/// Choose the initial model ID when `models.list` arrives and none is selected yet.
#[must_use]
pub fn default_model_id(models: &[ModelEntry]) -> Option<String> {
    models
        .iter()
        .find(|model| model.preferred)
        .or_else(|| models.iter().find(|model| !is_reasoning_variant(&model.id)))
        .or_else(|| models.first())
        .map(|model| model.id.clone())
}

/// Display name for the model picker trigger button (always the base model name).
#[must_use]
pub fn selected_model_name(groups: &[ModelGroup], current_model: Option<&str>) -> String {
    let Some(current) = current_model else {
        return "Default model".to_string();
    };
    let (base_id, _) = split_reasoning_suffix(current);
    groups
        .iter()
        .find(|group| group.id == base_id)
        .map_or_else(|| base_id.to_string(), |group| group.display_name.clone())
}

/// Display label for an assistant message's model attribution.
#[must_use]
pub fn message_model_label(models: &[ModelEntry], model_id: &str) -> String {
    if let Some(exact) = models.iter().find(|model| model.id == model_id) {
        return exact.name().to_string();
    }
    let (base_id, effort) = split_reasoning_suffix(model_id);
    if let Some(tag) = effort
        && let Some(base) = models.iter().find(|model| model.id == base_id)
    {
        return format!("{} ({})", base.name(), effort_label(Some(tag)));
    }
    model_id.to_string()
}

fn effort_sort_key(tag: &str) -> (usize, &str) {
    let rank = STANDARD_EFFORTS
        .iter()
        .position(|known| *known == tag)
        .unwrap_or(STANDARD_EFFORTS.len());
    (rank, tag)
}

fn strip_reasoning_display_suffix(display_name: &str, effort: &str) -> String {
    let expected = format!(" ({effort} reasoning)");
    let name_len = display_name.len();
    let suffix_len = expected.len();
    if name_len > suffix_len
        && display_name.is_char_boundary(name_len - suffix_len)
        && display_name[name_len - suffix_len..].eq_ignore_ascii_case(&expected)
    {
        return display_name[..name_len - suffix_len].to_string();
    }
    display_name.to_string()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn entry(id: &str, provider: &str, name: &str, reasoning: bool, preferred: bool) -> ModelEntry {
        ModelEntry {
            id: id.into(),
            provider: provider.into(),
            display_name: Some(name.into()),
            supports_tools: true,
            supports_vision: false,
            supports_reasoning: reasoning,
            preferred,
            recommended: false,
        }
    }

    fn with_variants(
        base_id: &str,
        provider: &str,
        name: &str,
        preferred: bool,
    ) -> Vec<ModelEntry> {
        let mut items = vec![entry(base_id, provider, name, true, preferred)];
        for effort in STANDARD_EFFORTS {
            items.push(entry(
                &format!("{base_id}{REASONING_SEP}{effort}"),
                provider,
                &format!("{name} ({effort} reasoning)"),
                true,
                false,
            ));
        }
        items
    }

    #[test]
    fn split_and_compose_reasoning_suffix() {
        assert_eq!(
            split_reasoning_suffix("deepseek::deepseek-flash@reasoning-high"),
            ("deepseek::deepseek-flash", Some("high"))
        );
        assert_eq!(
            split_reasoning_suffix("deepseek::deepseek-flash"),
            ("deepseek::deepseek-flash", None)
        );
        assert_eq!(
            split_reasoning_suffix("@reasoning-high"),
            ("@reasoning-high", None)
        );
        assert_eq!(
            split_reasoning_suffix("deepseek::deepseek-flash@reasoning-"),
            ("deepseek::deepseek-flash@reasoning-", None)
        );
        assert!(is_reasoning_variant("o3@reasoning-low"));
        assert!(!is_reasoning_variant("o3"));
        assert_eq!(
            with_reasoning_effort("deepseek::deepseek-flash", Some("max")),
            "deepseek::deepseek-flash@reasoning-max"
        );
        assert_eq!(
            with_reasoning_effort("deepseek::deepseek-flash", None),
            "deepseek::deepseek-flash"
        );
        assert_eq!(
            with_reasoning_effort("deepseek::deepseek-flash", Some("")),
            "deepseek::deepseek-flash"
        );
    }

    #[test]
    fn group_models_collapses_reasoning_variants_into_one_entry_per_model() {
        let mut raw = Vec::new();
        raw.extend(with_variants(
            "deepseek::deepseek-flash",
            "deepseek",
            "DeepSeek V4.1 Flash",
            true,
        ));
        raw.push(entry("openai::gpt-4o", "openai", "GPT-4o", false, false));
        raw.extend(with_variants(
            "anthropic::claude-opus-4-6",
            "anthropic",
            "Claude Opus 4.6",
            false,
        ));

        let groups = group_models(&raw);
        assert_eq!(groups.len(), 3);

        assert_eq!(groups[0].id, "deepseek::deepseek-flash");
        assert_eq!(groups[0].display_name, "DeepSeek V4.1 Flash");
        assert_eq!(groups[0].provider, "deepseek");
        assert!(groups[0].has_base);
        assert!(groups[0].preferred);
        assert!(groups[0].supports_reasoning());
        assert_eq!(groups[0].efforts, [
            "minimal", "low", "medium", "high", "xhigh", "max"
        ]);

        assert_eq!(groups[1].id, "openai::gpt-4o");
        assert!(!groups[1].supports_reasoning());
        assert!(groups[1].efforts.is_empty());

        assert_eq!(groups[2].id, "anthropic::claude-opus-4-6");
        assert!(groups[2].supports_reasoning());
        assert_eq!(groups[2].efforts.len(), 6);
    }

    #[test]
    fn group_models_handles_variant_sorted_before_base() {
        let raw = vec![
            entry(
                "deepseek::deepseek-flash@reasoning-high",
                "deepseek",
                "DeepSeek Flash (high reasoning)",
                true,
                true,
            ),
            entry(
                "deepseek::deepseek-flash",
                "deepseek",
                "DeepSeek Flash",
                true,
                false,
            ),
            entry(
                "deepseek::deepseek-flash@reasoning-low",
                "deepseek",
                "DeepSeek Flash (low reasoning)",
                true,
                false,
            ),
        ];

        let groups = group_models(&raw);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, "deepseek::deepseek-flash");
        assert_eq!(groups[0].display_name, "DeepSeek Flash");
        assert!(groups[0].has_base);
        assert!(groups[0].preferred);
        assert_eq!(groups[0].efforts, ["low", "high"]);
    }

    #[test]
    fn group_models_handles_variant_only_entries_without_base() {
        let raw = vec![
            entry(
                "deepseek::deepseek-flash@reasoning-max",
                "deepseek",
                "DeepSeek Flash (max reasoning)",
                true,
                false,
            ),
            entry(
                "deepseek::deepseek-flash@reasoning-low",
                "deepseek",
                "DeepSeek Flash (low reasoning)",
                true,
                false,
            ),
        ];

        let groups = group_models(&raw);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].id, "deepseek::deepseek-flash");
        assert_eq!(groups[0].display_name, "DeepSeek Flash");
        assert!(!groups[0].has_base);
        assert_eq!(groups[0].efforts, ["low", "max"]);
        assert_eq!(
            groups[0].select_model_id(None),
            "deepseek::deepseek-flash@reasoning-low"
        );
        assert_eq!(
            groups[0].select_model_id(Some("max")),
            "deepseek::deepseek-flash@reasoning-max"
        );
    }

    #[test]
    fn group_models_populates_standard_efforts_when_base_supports_reasoning_without_variants() {
        let raw = vec![entry(
            "deepseek::deepseek-flash",
            "deepseek",
            "DeepSeek Flash",
            true,
            false,
        )];

        let groups = group_models(&raw);
        assert_eq!(groups.len(), 1);
        assert!(groups[0].supports_reasoning());
        assert_eq!(groups[0].efforts, STANDARD_EFFORTS);
    }

    #[test]
    fn select_model_id_preserves_supported_effort_and_drops_unsupported() {
        let reasoning_group = ModelGroup {
            id: "deepseek::deepseek-flash".into(),
            provider: "deepseek".into(),
            display_name: "DeepSeek Flash".into(),
            has_base: true,
            efforts: vec!["low".into(), "high".into(), "max".into()],
            preferred: false,
        };
        let plain_group = ModelGroup {
            id: "openai::gpt-4o".into(),
            provider: "openai".into(),
            display_name: "GPT-4o".into(),
            has_base: true,
            efforts: Vec::new(),
            preferred: false,
        };

        assert_eq!(
            reasoning_group.select_model_id(Some("high")),
            "deepseek::deepseek-flash@reasoning-high"
        );
        assert_eq!(
            reasoning_group.select_model_id(Some("medium")),
            "deepseek::deepseek-flash"
        );
        assert_eq!(
            reasoning_group.select_model_id(None),
            "deepseek::deepseek-flash"
        );
        assert_eq!(plain_group.select_model_id(Some("high")), "openai::gpt-4o");
    }

    #[test]
    fn default_model_id_prefers_preferred_then_first_base() {
        let variant_first = vec![
            entry(
                "deepseek::deepseek-flash@reasoning-high",
                "deepseek",
                "DeepSeek Flash (high reasoning)",
                true,
                false,
            ),
            entry(
                "deepseek::deepseek-flash",
                "deepseek",
                "DeepSeek Flash",
                true,
                false,
            ),
        ];
        assert_eq!(
            default_model_id(&variant_first).as_deref(),
            Some("deepseek::deepseek-flash")
        );

        let preferred_variant = vec![
            entry("openai::gpt-4o", "openai", "GPT-4o", false, false),
            entry(
                "deepseek::deepseek-flash@reasoning-max",
                "deepseek",
                "DeepSeek Flash (max reasoning)",
                true,
                true,
            ),
        ];
        assert_eq!(
            default_model_id(&preferred_variant).as_deref(),
            Some("deepseek::deepseek-flash@reasoning-max")
        );
    }

    #[test]
    fn labels_format_base_and_efforts_cleanly() {
        let raw = vec![entry(
            "deepseek::deepseek-flash",
            "deepseek",
            "DeepSeek Flash",
            true,
            false,
        )];
        let groups = group_models(&raw);

        assert_eq!(selected_model_name(&groups, None), "Default model");
        assert_eq!(
            selected_model_name(&groups, Some("deepseek::deepseek-flash@reasoning-max")),
            "DeepSeek Flash"
        );
        assert_eq!(
            message_model_label(&raw, "deepseek::deepseek-flash@reasoning-max"),
            "DeepSeek Flash (Max)"
        );
        assert_eq!(effort_label(None), "Off");
        assert_eq!(effort_label(Some("minimal")), "Minimal");
        assert_eq!(effort_label(Some("low")), "Low");
        assert_eq!(effort_label(Some("medium")), "Medium");
        assert_eq!(effort_label(Some("high")), "High");
        assert_eq!(effort_label(Some("xhigh")), "Extra High");
        assert_eq!(effort_label(Some("max")), "Max");
        assert_eq!(effort_label(Some("custom")), "custom");
    }
}
