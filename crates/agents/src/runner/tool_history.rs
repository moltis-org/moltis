//! One gateway turn's private tool metadata. The shared runner deliberately
//! omits signatures from dispatch, hooks and public events. Capture them
//! directly from the Moltis stream for the session writer alone.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use {
    crate::model::HistoryScope,
    serde_json::{Map, Value},
};

struct Entry {
    scope: HistoryScope,
    name: String,
    metadata: Map<String, Value>,
}

#[derive(Clone, Default)]
pub struct ToolHistory(Arc<Mutex<HashMap<String, Entry>>>);

impl ToolHistory {
    #[cfg(feature = "moonkit-runner")]
    pub(super) fn begin_request(&self) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    #[cfg(feature = "moonkit-runner")]
    pub(super) fn record(
        &self,
        scope: HistoryScope,
        id: &str,
        name: &str,
        metadata: &Map<String, Value>,
    ) {
        let mut entries = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        entries.insert(id.to_owned(), Entry {
            scope,
            name: name.to_owned(),
            metadata: metadata.clone(),
        });
    }

    /// Consume at the synchronous tool-start callback, before a queued
    /// event can be overtaken by another request or destination.
    pub fn take(&self, scope: HistoryScope, id: &str, name: &str) -> Option<Map<String, Value>> {
        let entry = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id)?;
        (entry.scope == scope && entry.name == name).then_some(entry.metadata)
    }
}

#[cfg(all(test, feature = "moonkit-runner"))]
mod tests {
    use super::*;

    #[test]
    fn metadata_is_one_shot_and_scoped_to_the_request_and_tool() {
        let history = ToolHistory::default();
        let scope = HistoryScope::default();
        let other = HistoryScope::default();
        let fields = Map::from_iter([("thought_signature".into(), Value::from("private"))]);
        let record = || history.record(scope, "id", "exec", &fields);
        record();
        assert!(history.take(other, "id", "exec").is_none());
        assert!(history.take(scope, "id", "exec").is_none());
        record();
        assert!(history.take(scope, "id", "read").is_none());
        record();
        history.begin_request();
        assert!(history.take(scope, "id", "exec").is_none());
        record();
        assert_eq!(history.take(scope, "id", "exec").as_ref(), Some(&fields));
        assert!(history.take(scope, "id", "exec").is_none());
    }
}
