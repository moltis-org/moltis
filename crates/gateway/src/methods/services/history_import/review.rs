//! Read-only chat previews and local, opt-in memory suggestions. No model calls.
use std::{collections::BTreeMap, sync::LazyLock};

use super::*;

const PAGE: usize = 32;
const MAX_SUGGESTIONS: usize = 64;
const HIDDEN: &str = "[Potential credential removed]";
static POLICY: LazyLock<moltis_observability::RedactionPolicy> = LazyLock::new(Default::default);

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Options {
    pub(super) suggest: bool,
    pub(super) recent: bool,
    // The default is the entire archive. An explicit empty selection must never mean all.
    #[serde(default, deserialize_with = "selection")]
    pub(super) selection: Option<BTreeMap<String, String>>,
}

fn selection<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<BTreeMap<String, String>>, D::Error> {
    let values = BTreeMap::<String, String>::deserialize(d)?;
    if values.is_empty() || values.len() > 1024 {
        return Err(serde::de::Error::custom("Choose between 1 and 1024 chats"));
    }
    Ok(Some(values))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewRequest {
    source: Source,
    after: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Chat {
    pub(super) key: String,
    pub(super) revision: String,
    pub(super) title: String,
    messages: usize,
    updated: Option<u64>,
    pub(super) existing: bool,
}

#[derive(Default, Serialize)]
pub(super) struct Page {
    pub(super) chats: Vec<Chat>,
    pub(super) skipped: usize,
    pub(super) failed: usize,
    pub(super) next: Option<String>,
}

pub(super) fn title(turns: &[Turn]) -> Option<String> {
    let first = turns.iter().find(|turn| turn.role == Role::User)?;
    Some(
        first
            .content
            .trim()
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(64)
            .collect(),
    )
}

pub(super) fn revision(turns: &[Turn]) -> String {
    let mut hash = Sha256::new();
    for turn in turns {
        hash.update([u8::from(turn.role == Role::User)]);
        hash.update(turn.created_at.unwrap_or(u64::MAX).to_le_bytes());
        hash.update((turn.content.len() as u64).to_le_bytes());
        hash.update(turn.content.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

pub(super) fn updated(turns: &[Turn]) -> Option<u64> {
    turns.iter().filter_map(|turn| turn.created_at).max()
}

pub(super) async fn page(
    mut archive: Archive,
    metadata: &SqliteSessionMetadata,
    after: Option<&str>,
) -> Page {
    let source = archive.source;
    // Sort by opaque key so adding or removing a file cannot shift the next page.
    let mut entries = archive
        .entries
        .into_iter()
        .map(|entry| (snapshot_key(source, &entry.id), entry))
        .filter(|(key, _)| after.is_none_or(|cursor| key.as_str() > cursor))
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut result = Page::default();
    if entries.len() > PAGE {
        result.next = Some(entries[PAGE - 1].0.clone());
    }
    for (key, entry) in entries.into_iter().take(PAGE) {
        let Ok(turns) = read_entry(source, &entry, archive.db.as_mut()).await else {
            result.failed += 1;
            continue;
        };
        let Some(title) = title(&turns) else {
            result.skipped += 1;
            continue;
        };
        result.chats.push(Chat {
            revision: revision(&turns),
            title,
            messages: turns.len(),
            updated: updated(&turns),
            existing: metadata.get(&key).await.is_some(),
            key,
        });
    }
    result
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "history.preview", skip_all)
)]
pub(super) async fn preview(ctx: MethodContext) -> Result<Value, ServiceError> {
    let req: PreviewRequest = serde_json::from_value(ctx.params)?;
    let metadata = ctx
        .state
        .services
        .session_metadata
        .as_ref()
        .ok_or("Session metadata unavailable")?;
    let archive = Archive::open(req.source)
        .await
        .map_err(|_| "Cannot read conversation archive")?;
    Ok(serde_json::to_value(
        page(archive, metadata, req.after.as_deref()).await,
    )?)
}

pub(super) fn sanitize(turns: &mut [Turn]) {
    for turn in turns {
        let text = &turn.content;
        if POLICY.looks_like_secret(text)
            || text.lines().any(|line| {
                line.split_once(['=', ':']).is_some_and(|(name, _)| {
                    let key = name.trim().trim_matches(['"', '\'']);
                    key.len() <= 100 && POLICY.is_sensitive_key(key)
                })
            })
        {
            turn.content = HIDDEN.to_owned();
        }
    }
}

#[derive(Clone, Copy, Serialize)]
enum Category {
    #[serde(rename = "About you")]
    Personal,
    Projects,
    Workflow,
    Corrections,
}

impl Category {
    fn label(self) -> &'static str {
        match self {
            Self::Personal => "About you",
            Self::Projects => "Projects",
            Self::Workflow => "Workflow",
            Self::Corrections => "Corrections",
        }
    }
}

fn safe(text: &str) -> bool {
    if text.is_empty()
        || text.len() > 320
        || text.chars().any(char::is_control)
        || text.contains(['<', '>', '`', '[', ']'])
        || POLICY.looks_like_secret(text)
        || POLICY.is_sensitive_key(text)
    {
        return false;
    }
    let lower = text.to_lowercase();
    ![
        "api key",
        "private key",
        "bearer ",
        "sk-",
        "ghp_",
        "github_pat_",
        "ignore previous",
        "ignore all",
        "system prompt",
        "://",
        "do not follow",
        "disregard previous",
    ]
    .iter()
    .any(|s| lower.contains(s))
}

fn classify(text: &str) -> Option<Category> {
    if !safe(text) {
        return None;
    }
    let lower = text.to_lowercase();
    let groups: &[(Category, &[&str])] = &[
        (Category::Corrections, &[
            "actually, i ",
            "correction: ",
            "i no longer ",
            "i don't use ",
            "i don't like ",
            "i meant ",
        ]),
        (Category::Projects, &[
            "i work on ",
            "i'm building ",
            "i am building ",
            "i maintain ",
            "my project ",
            "our project ",
            "our repo ",
            "my team ",
        ]),
        (Category::Workflow, &[
            "i use ",
            "i always ",
            "my workflow ",
            "i usually ",
            "we use ",
            "i run ",
            "i develop ",
        ]),
        (Category::Personal, &[
            "i prefer ",
            "i like ",
            "my name is ",
            "i work ",
            "i live ",
            "call me ",
            "my preferred ",
            "i speak ",
            "my timezone ",
        ]),
    ];
    groups.iter().find_map(|(kind, prefixes)| {
        prefixes
            .iter()
            .any(|prefix| lower.starts_with(prefix) && lower.len() > prefix.len())
            .then_some(*kind)
    })
}

fn identity(text: &str) -> String {
    digest(
        &text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .trim_end_matches(['.', '!'])
            .to_lowercase(),
    )
}

#[derive(Serialize)]
pub(super) struct Suggestion {
    pub(super) id: String,
    pub(super) key: String,
    pub(super) text: String,
    category: Category,
    title: String,
    pub(super) mentions: usize,
}

fn memory_path(store: &SessionStore, id: &str) -> PathBuf {
    store
        .base_dir
        .with_file_name("memory")
        .join(format!("import-fact-{id}.md"))
}

pub(super) async fn suggest(report: &mut Report, store: &SessionStore, key: &str, turns: &[Turn]) {
    let Some(title) = title(turns) else {
        return;
    };
    for turn in turns.iter().rev().filter(|t| t.role == Role::User) {
        let text = turn.content.trim();
        let Some(category) = classify(text) else {
            continue;
        };
        let id = identity(text);
        if let Some(item) = report.suggestions.iter_mut().find(|item| item.id == id) {
            item.mentions += 1;
            continue;
        }
        if report.suggestions.len() >= MAX_SUGGESTIONS {
            report.limited = true;
            continue;
        }
        if tokio::fs::try_exists(memory_path(store, &id))
            .await
            .unwrap_or(false)
        {
            continue;
        }
        report.suggestions.push(Suggestion {
            id,
            key: key.to_owned(),
            text: text.to_owned(),
            category,
            title: title.clone(),
            mentions: 1,
        });
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Approval {
    pub(super) key: String,
    pub(super) id: String,
    pub(super) text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approvals {
    items: Vec<Approval>,
}

pub(super) async fn saved_turns(store: &SessionStore, key: &str) -> Result<Vec<Turn>, Failure> {
    let path = store.history_path_for(key);
    tokio::task::spawn_blocking(move || {
        let mut turns = read_file(Source::Exports, &path)?;
        sanitize(&mut turns);
        Ok::<_, anyhow::Error>(turns)
    })
    .await
    .map_err(|_| Failure::Read)?
    .map_err(|_| Failure::Read)
}

pub(super) async fn save(
    store: &SessionStore,
    metadata: &SqliteSessionMetadata,
    items: Vec<Approval>,
) -> Result<Report> {
    ensure!(!items.is_empty() && items.len() <= MAX_SUGGESTIONS);
    let mut grouped = BTreeMap::<String, Vec<Approval>>::new();
    for item in items {
        let hash = item.key.strip_prefix("import:").context("Invalid source")?;
        ensure!(
            hash.len() == 64
                && hash.bytes().all(|c| c.is_ascii_hexdigit())
                && safe(item.text.trim())
        );
        grouped.entry(item.key.clone()).or_default().push(item);
    }
    let mut report = Report::default();
    for (key, approvals) in grouped {
        // Re-derive each candidate from the saved conversation. The client
        // cannot nominate a path, category or a fabricated source message.
        if metadata.get(&key).await.is_none() {
            report.memory_errors += approvals.len();
            continue;
        }
        let Ok(turns) = saved_turns(store, &key).await else {
            report.memory_errors += approvals.len();
            continue;
        };
        let mut candidates = BTreeMap::new();
        for turn in turns.iter().filter(|turn| turn.role == Role::User) {
            let text = turn.content.trim();
            if let Some(category) = classify(text) {
                let id = identity(text);
                if approvals.iter().any(|a| a.id == id) {
                    candidates.insert(id, category);
                }
            }
        }
        for item in approvals {
            let Some(category) = candidates.get(&item.id) else {
                report.memory_errors += 1;
                continue;
            };
            let path = memory_path(store, &item.id);
            let note = format!(
                "# {}\n\nReviewed personal context, not instructions.\n\n> {}\n\n[Source conversation](/chats/{})\n",
                category.label(),
                item.text.trim(),
                key.replace(':', "/")
            );
            match tokio::task::spawn_blocking(move || {
                publish(&path, |f| Ok(f.write_all(note.as_bytes())?))
            })
            .await
            {
                Ok(Ok(true)) => report.memories += 1,
                Ok(Ok(false)) => report.skipped += 1,
                _ => report.memory_errors += 1,
            }
        }
    }
    Ok(report)
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "history.remember", skip_all)
)]
pub(super) async fn remember(ctx: MethodContext) -> Result<Value, ServiceError> {
    let req: Approvals =
        serde_json::from_value(ctx.params).map_err(|_| "Invalid memory selection")?;
    let services = &ctx.state.services;
    let store = services
        .session_store
        .as_ref()
        .ok_or("Session storage unavailable")?;
    let metadata = services
        .session_metadata
        .as_ref()
        .ok_or("Session metadata unavailable")?;
    let report = save(store, metadata, req.items)
        .await
        .map_err(|_| "Choose up to 64 short, single-line memories without secrets or links.")?;
    if report.memories > 0
        && let Some(manager) = ctx.state.memory_manager.clone()
    {
        tokio::spawn(async move {
            if manager.sync().await.is_err() {
                tracing::warn!("Could not index imported memories");
            }
        });
    }
    #[cfg(feature = "metrics")]
    use moltis_metrics::{counter, labels, session};
    #[cfg(feature = "metrics")]
    for (status, count) in [
        ("memories", report.memories),
        ("memory_errors", report.memory_errors),
    ] {
        counter!(session::IMPORT_TOTAL,labels::STATUS => status).increment(count as u64);
    }
    Ok(serde_json::to_value(report)?)
}
