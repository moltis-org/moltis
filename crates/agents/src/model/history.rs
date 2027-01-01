//! Persisted reasoning and wire tool metadata belong to a concrete client.
//! Registry names can outlive both accounts and endpoints.
use std::collections::HashSet;

use {serde_json::Value, uuid::Uuid};

use super::LlmProvider;

const FIELD: &str = "_moltis_history_scope";

/// A nonsecret, random label for one immutable provider configuration.
/// Only forks that retain both account and destination may copy it. Never
/// recover a client's identity from a session row or from credential bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryScope(Uuid);

impl Default for HistoryScope {
    fn default() -> Self {
        Self(Uuid::new_v4())
    }
}

impl HistoryScope {
    pub fn stamp(self, row: &mut Value) {
        row[FIELD] = self.0.to_string().into();
    }

    fn matches(self, row: &Value) -> bool {
        row[FIELD].as_str().and_then(|v| Uuid::parse_str(v).ok()) == Some(self.0)
    }
}

pub(super) enum Replay<'a> {
    Local,
    Portable,
    Destination(&'a dyn LlmProvider),
}

impl Replay<'_> {
    pub(super) fn allows_private(&self, row: &Value) -> bool {
        match self {
            Self::Local => true,
            Self::Portable => false,
            Self::Destination(provider) => {
                provider
                    .history_scope()
                    .is_some_and(|scope| scope.matches(row))
                    && (row["role"] != "assistant"
                        || (row["provider"] == provider.name() && row["model"] == provider.id()))
            },
        }
    }
}

/// Preserve stable prompt prefixes and avoid colliding with a retained ID
/// when a transcript contains turns from several destinations.
pub(super) fn portable_ids(values: &[Value]) -> impl FnMut() -> String + '_ {
    let mut reserved = None;
    let mut serial = 0usize;
    move || {
        let ids = reserved.get_or_insert_with(|| {
            values
                .iter()
                .filter_map(|row| row["tool_calls"].as_array())
                .flatten()
                .filter_map(|call| call["id"].as_str())
                .collect::<HashSet<_>>()
        });
        loop {
            serial += 1;
            let id = format!("call_moltis_{serial}");
            if !ids.contains(id.as_str()) {
                return id;
            }
        }
    }
}
