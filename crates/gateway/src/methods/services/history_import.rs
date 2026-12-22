//! Admin-only conversation imports. Clients select a source, never a filesystem path.
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
};

use {
    anyhow::{Context, Result, ensure},
    moltis_sessions::{metadata::SqliteSessionMetadata, store::SessionStore},
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
    sha2::{Digest, Sha256},
    sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions},
    time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339},
};

mod review;
use review::Options;

use super::{BroadcastOpts, MethodContext, MethodRegistry, ServiceError, broadcast};

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Source {
    Codex,
    Claude,
    Hermes,
    OpenClaw,
    Exports,
}

impl Source {
    fn title(self) -> &'static str {
        match self {
            Self::Exports => "Other AI exports",
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Hermes => "Hermes",
            Self::OpenClaw => "OpenClaw",
        }
    }

    fn root(self) -> Option<PathBuf> {
        match self {
            Self::Exports => Some(moltis_config::data_dir().join("conversation-imports")),
            #[cfg(feature = "codex-import")]
            Self::Codex => moltis_codex_import::detect::detect().map(|d| d.home_dir),
            #[cfg(feature = "claude-import")]
            Self::Claude => moltis_claude_import::detect::detect().and_then(|d| d.home_dir),
            #[cfg(feature = "hermes-import")]
            Self::Hermes => moltis_hermes_import::detect::detect().map(|d| d.home_dir),
            #[cfg(feature = "openclaw-import")]
            Self::OpenClaw => moltis_openclaw_import::detect().map(|d| d.home_dir),
            #[allow(unreachable_patterns)]
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    source: Source,
    memory: bool,
    #[serde(default)]
    review: Options,
}

#[derive(Default, Serialize)]
struct Report {
    imported: usize,
    skipped: usize,
    failed: usize,
    memories: usize,
    memory_errors: usize,
    suggestions: Vec<review::Suggestion>,
    limited: bool,
    changed: usize,
}

// Deliberately omit underlying errors: source names, SQL values and message
// text can contain private information. Only these categories reach logs.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
enum Failure {
    #[error("could not read conversation")]
    Read,
    #[error("conversation exceeds text or turn limit")]
    Oversized,
    #[error("could not publish or verify history")]
    History,
    #[error("could not save session metadata")]
    Metadata,
    #[error("could not save memory note")]
    Memory,
}

impl Failure {
    fn log(&self, source: Source, key: &str) {
        tracing::warn!(source = source.title(), session = key, reason = %self, "Conversation import failed");
    }
}

struct Archive {
    source: Source,
    entries: Vec<Entry>,
    db: Option<SqliteConnection>,
}

struct Entry {
    path: PathBuf,
    id: String,
}

fn digest(id: &str) -> String {
    format!("{:x}", Sha256::digest(id.as_bytes()))
}

fn directory(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

fn collect_files(
    dir: &Path,
    depth: usize,
    agent: Option<&str>,
    entries: &mut Vec<Entry>,
) -> Result<()> {
    if !directory(dir) {
        return Ok(());
    }
    for item in fs::read_dir(dir)? {
        let item = item?;
        let path = item.path();
        let kind = item.file_type()?;
        if depth > 0 && kind.is_dir() {
            collect_files(&path, depth - 1, agent, entries)?;
        } else if kind.is_file() && path.extension().is_some_and(|x| x == "jsonl") {
            let Some(stem) = path.file_stem().and_then(|x| x.to_str()) else {
                continue;
            };
            let id = agent.map_or_else(|| stem.to_owned(), |a| format!("{a}:{stem}"));
            entries.push(Entry { path, id });
        }
    }
    Ok(())
}

fn files(source: Source, root: &Path) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    match source {
        Source::Codex => {
            for sub in ["sessions", "archived_sessions"] {
                collect_files(&root.join(sub), 3, None, &mut entries)?;
            }
        },
        Source::Claude => collect_files(&root.join("projects"), 1, None, &mut entries)?,
        Source::OpenClaw => {
            let agents = root.join("agents");
            if directory(&agents) {
                for agent in fs::read_dir(agents)? {
                    let agent = agent?;
                    if !agent.file_type()?.is_dir() {
                        continue;
                    }
                    let nested = agent.path().join("agent");
                    let base = if directory(&nested) && directory(&nested.join("sessions")) {
                        nested
                    } else {
                        agent.path()
                    };
                    collect_files(
                        &base.join("sessions"),
                        0,
                        Some(&agent.file_name().to_string_lossy()),
                        &mut entries,
                    )?;
                }
            }
        },
        Source::Exports => collect_files(root, 0, None, &mut entries)?,
        Source::Hermes => {},
    }
    Ok(entries)
}

impl Archive {
    async fn open(source: Source) -> Result<Self> {
        let root = tokio::task::spawn_blocking(move || source.root()).await?;
        let Some(root) = root else {
            return Ok(Self {
                source,
                entries: vec![],
                db: None,
            });
        };
        Self::at(source, root).await
    }

    async fn at(source: Source, root: PathBuf) -> Result<Self> {
        let path = root.join("state.db");
        if source == Source::Hermes
            && tokio::fs::symlink_metadata(&path)
                .await
                .is_ok_and(|m| m.is_file())
        {
            let options = SqliteConnectOptions::new()
                .filename(path)
                .read_only(true)
                .pragma("trusted_schema", "OFF");
            let mut db = SqliteConnection::connect_with(&options).await?;
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT DISTINCT session_id FROM messages WHERE role IN ('user','assistant')",
            )
            .fetch_all(&mut db)
            .await?;
            let entries = ids
                .into_iter()
                .map(|id| Entry {
                    path: PathBuf::new(),
                    id,
                })
                .collect();
            return Ok(Self {
                source,
                entries,
                db: Some(db),
            });
        }
        let entries = tokio::task::spawn_blocking(move || files(source, &root)).await??;
        Ok(Self {
            source,
            entries,
            db: None,
        })
    }
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Role {
    User,
    Assistant,
}

#[derive(Serialize)]
struct Turn {
    role: Role,
    content: String,
    created_at: Option<u64>,
}

#[derive(Deserialize)]
struct Message {
    role: Role,
    content: Content,
    timestamp: Option<Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Blocks(Vec<Value>),
}

impl Content {
    fn text(self) -> String {
        match self {
            Self::Text(s) => s,
            Self::Blocks(blocks) => blocks
                .iter()
                .filter(|b| {
                    matches!(
                        b["type"].as_str(),
                        Some("text" | "input_text" | "output_text")
                    )
                })
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }
}

fn epoch_millis(date: OffsetDateTime) -> Option<u64> {
    (date - OffsetDateTime::UNIX_EPOCH)
        .whole_milliseconds()
        .try_into()
        .ok()
}

fn millis(timestamp: &Value) -> Option<u64> {
    if let Some(s) = timestamp.as_str() {
        return epoch_millis(OffsetDateTime::parse(s, &Rfc3339).ok()?);
    }
    let n = timestamp.as_f64()?;
    // Archives use Unix seconds (including fractions) or millisecond timestamps.
    if !(0.0..i64::MAX as f64).contains(&n) {
        return None;
    }
    let duration = if n < 1e12 {
        Duration::checked_seconds_f64(n)?
    } else {
        Duration::milliseconds(n as i64)
    };
    duration.whole_milliseconds().try_into().ok()
}

fn turn(source: Source, mut record: Value) -> Option<Turn> {
    let timestamp = millis(&record["timestamp"]);
    let message: Message = match source {
        Source::Exports => serde_json::from_value(record).ok()?,
        Source::Codex
            if record["type"] == "response_item" && record["payload"]["type"] == "message" =>
        {
            serde_json::from_value(record["payload"].take()).ok()?
        },
        Source::Claude
            if matches!(record["type"].as_str(), Some("assistant" | "user"))
                && record["isMeta"] != true
                && record["isSidechain"] != true =>
        {
            serde_json::from_value(record["message"].take()).ok()?
        },
        Source::OpenClaw if record["type"] == "message" => {
            serde_json::from_value(record["message"].take()).ok()?
        },
        _ => return None,
    };
    let mut content = message.content.text();
    // Some clients prepend a device and workspace briefing to the user's
    // message. Keep only the actual prompt in history, labels and memory.
    if message.role == Role::User
        && content.trim_start().starts_with("<sheprd ")
        && let Some((_, prompt)) = content.split_once("</sheprd>")
    {
        content = prompt.trim_start().to_owned();
    }
    let text = content.trim();
    if text.is_empty()
        || (message.role == Role::User
            && [
                "<environment_context>",
                "# AGENTS.md instructions",
                "<permissions instructions>",
                "<local-command-",
                "<command-name>",
                "<system-reminder>",
            ]
            .iter()
            .any(|prefix| text.starts_with(prefix)))
    {
        return None;
    }
    Some(Turn {
        role: message.role,
        content,
        created_at: timestamp.or_else(|| message.timestamp.as_ref().and_then(millis)),
    })
}

fn read_file(source: Source, path: &Path) -> Result<Vec<Turn>> {
    ensure!(path.symlink_metadata()?.is_file());
    let mut reader = BufReader::new(fs::File::open(path)?);
    let mut turns = Vec::new();
    let mut line = Vec::new();
    let mut bytes = 0;
    loop {
        line.clear();
        let n = reader
            .by_ref()
            .take(16 * 1024 * 1024)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            break;
        }
        if !line.ends_with(b"\n") && !reader.fill_buf()?.is_empty() {
            reader.skip_until(b'\n')?;
            continue;
        }
        if let Ok(record) = serde_json::from_slice(&line)
            && let Some(t) = turn(source, record)
        {
            bytes += t.content.len();
            ensure!(
                bytes <= 64 * 1024 * 1024 && turns.len() < 100_000,
                Failure::Oversized
            );
            turns.push(t);
        }
    }
    Ok(turns)
}

async fn read_hermes(db: &mut SqliteConnection, id: &str) -> Result<Vec<Turn>> {
    use futures::TryStreamExt;
    let mut rows = sqlx::query_as::<_,(String,String,f64)>(
        "SELECT role,content,timestamp FROM messages WHERE session_id=? AND role IN ('user','assistant') AND content IS NOT NULL ORDER BY timestamp,id"
    ).bind(id).fetch(db);
    let mut turns = Vec::new();
    let mut bytes = 0;
    while let Some((role, content, ts)) = rows.try_next().await? {
        let role: Role = serde_json::from_value(Value::String(role))?;
        if content.trim().is_empty() {
            continue;
        }
        bytes += content.len();
        ensure!(
            bytes <= 64 * 1024 * 1024 && turns.len() < 100_000,
            Failure::Oversized
        );
        turns.push(Turn {
            role,
            content,
            created_at: millis(&json!(ts)),
        });
    }
    Ok(turns)
}

async fn read_entry(
    source: Source,
    entry: &Entry,
    db: Option<&mut SqliteConnection>,
) -> Result<Vec<Turn>, Failure> {
    let mut turns = if let Some(db) = db {
        read_hermes(db, &entry.id).await
    } else {
        let path = entry.path.clone();
        tokio::task::spawn_blocking(move || read_file(source, &path))
            .await
            .map_err(|_| Failure::Read)?
    }
    .map_err(|e| e.downcast::<Failure>().unwrap_or(Failure::Read))?;
    review::sanitize(&mut turns);
    Ok(turns)
}

fn publish(path: &Path, write: impl FnOnce(&mut fs::File) -> Result<()>) -> Result<bool> {
    let dir = path.parent().context("missing storage directory")?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    write(tmp.as_file_mut())?;
    match tmp.persist_noclobber(path) {
        Ok(_) => Ok(true),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e.into()),
    }
}

// The legacy OpenClaw watcher owns oc:* and rewrites those files. All
// manual snapshots, including OpenClaw, live in a separate namespace.
fn snapshot_key(source: Source, id: &str) -> String {
    format!("import:{}", digest(&format!("{}:{id}", source.title())))
}

// Publication and the SQLite insert cannot be atomic together. A retry may
// finish publishing metadata only for an exact, complete snapshot of this
// archive (possibly since extended). Never replace or remove an existing file.
fn publish_history(path: &Path, mut turns: Vec<Turn>) -> Result<Vec<Turn>> {
    let created = publish(path, |file| {
        let mut writer = std::io::BufWriter::new(file);
        for turn in &turns {
            serde_json::to_writer(&mut writer, turn)?;
            writer.write_all(b"\n")?;
        }
        writer.flush()?;
        Ok(())
    })?;
    if !created {
        ensure!(path.symlink_metadata()?.is_file());
        let mut reader = BufReader::new(fs::File::open(path)?);
        let mut count = 0;
        let mut expected = Vec::new();
        let mut actual = [0; 8192];
        for turn in &turns {
            if reader.fill_buf()?.is_empty() {
                break;
            }
            expected.clear();
            serde_json::to_writer(&mut expected, turn)?;
            expected.push(b'\n');
            for chunk in expected.chunks(actual.len()) {
                let buf = &mut actual[..chunk.len()];
                reader.read_exact(buf)?;
                ensure!(buf == chunk);
            }
            count += 1;
        }
        ensure!(reader.fill_buf()?.is_empty() && count > 0);
        turns.truncate(count);
    }
    Ok(turns)
}

#[cfg_attr(feature = "tracing", tracing::instrument(name = "history.import_one", skip_all, fields(source = source.title())))]
async fn import_one(
    source: Source,
    entry: &Entry,
    db: Option<&mut SqliteConnection>,
    store: &SessionStore,
    metadata: &SqliteSessionMetadata,
    options: &Options,
    report: &mut Report,
) -> Result<(), Failure> {
    let key = snapshot_key(source, &entry.id);
    let key = key.as_str();
    let exists = metadata.get(key).await.is_some();
    if exists && !options.suggest && options.selection.is_none() {
        report.skipped += 1;
        return Ok(());
    }
    let turns = read_entry(source, entry, db).await?;
    if let Some(selection) = &options.selection
        && selection.get(key) != Some(&review::revision(&turns))
    {
        report.changed += 1;
        return Ok(());
    }
    let now = OffsetDateTime::now_utc();
    if options.recent
        && review::updated(&turns).is_none_or(|date| {
            date < epoch_millis(now - Duration::days(30)).unwrap_or_default()
                || date > epoch_millis(now).unwrap_or_default()
        })
    {
        report.skipped += 1;
        return Ok(());
    }
    if !turns.iter().any(|t| t.role == Role::User) {
        report.skipped += 1;
        return Ok(());
    }
    let turns = if exists {
        turns
    } else {
        let path = store.history_path_for(key);
        tokio::task::spawn_blocking(move || publish_history(&path, turns))
            .await
            .map_err(|_| Failure::History)?
            .map_err(|_| Failure::History)?
    };
    if exists {
        report.skipped += 1;
    } else {
        let title = review::title(&turns).ok_or(Failure::History)?;
        let label = format!("{} · {title}", source.title());
        let preview: String = turns
            .last()
            .map(|t| t.content.chars().take(180).collect())
            .unwrap_or_default();
        let count = u32::try_from(turns.len()).map_err(|_| Failure::Oversized)?;
        let start = turns
            .iter()
            .find_map(|t| t.created_at)
            .unwrap_or_else(|| epoch_millis(OffsetDateTime::now_utc()).unwrap_or_default());
        let end = turns
            .iter()
            .rev()
            .find_map(|t| t.created_at)
            .unwrap_or(start)
            .max(start);
        if metadata
            .insert_imported(key, &label, &preview, start, end, count)
            .await
            .map_err(|_| Failure::Metadata)?
        {
            report.imported += 1;
        } else {
            report.skipped += 1;
        }
    }
    if options.suggest {
        // Only the matching prefix belongs to the import. Exclude local
        // replies and any source messages appended after the snapshot.
        match review::saved_turns(store, key).await {
            Ok(saved) => {
                let common = turns
                    .iter()
                    .zip(&saved)
                    .take_while(|(a, b)| a.role == b.role && a.content == b.content)
                    .count();
                review::suggest(report, store, key, &saved[..common]).await;
            },
            Err(_) => {
                Failure::Memory.log(source, key);
                report.memory_errors += 1;
            },
        }
    }
    Ok(())
}

#[cfg_attr(feature = "tracing", tracing::instrument(name = "history.import_archive", skip_all, fields(source = archive.source.title(), entries = archive.entries.len())))]
async fn import(
    archive: Archive,
    store: &SessionStore,
    metadata: &SqliteSessionMetadata,
    options: Options,
) -> Report {
    let Archive {
        source,
        entries,
        mut db,
    } = archive;
    let mut report = Report::default();
    let mut pending = options.selection.clone().unwrap_or_default();
    for entry in entries {
        if options.selection.is_some() && pending.remove(&snapshot_key(source, &entry.id)).is_none()
        {
            continue;
        }
        if let Err(failure) = import_one(
            source,
            &entry,
            db.as_mut(),
            store,
            metadata,
            &options,
            &mut report,
        )
        .await
        {
            failure.log(source, &snapshot_key(source, &entry.id));
            report.failed += 1;
        }
    }
    report.changed += pending.len();
    report
}

#[cfg_attr(
    feature = "tracing",
    tracing::instrument(name = "history.import", skip_all)
)]
async fn run(ctx: MethodContext) -> Result<Value, ServiceError> {
    #[cfg(feature = "metrics")]
    let started = std::time::Instant::now();
    let result = run_import(ctx).await;
    #[cfg(feature = "metrics")]
    {
        use moltis_metrics::{counter, histogram, labels, session};
        histogram!(session::IMPORT_DURATION_SECONDS).record(started.elapsed().as_secs_f64());
        if let Ok(report) = &result {
            for (status, count) in [
                ("imported", report.imported),
                ("skipped", report.skipped),
                ("failed", report.failed),
                ("memories", report.memories),
                ("memory_errors", report.memory_errors),
            ] {
                counter!(session::IMPORT_TOTAL, labels::STATUS => status).increment(count as u64);
            }
        } else {
            counter!(session::IMPORT_TOTAL, labels::STATUS => "request_errors").increment(1);
        }
    }
    Ok(serde_json::to_value(result?)?)
}

async fn run_import(ctx: MethodContext) -> Result<Report, ServiceError> {
    let req: Request = serde_json::from_value(ctx.params)?;
    if req.memory {
        return Err("Review memory suggestions before saving. Update your app and retry.".into());
    }
    let services = &ctx.state.services;
    let store = services
        .session_store
        .as_ref()
        .ok_or("Session storage unavailable")?;
    let metadata = services
        .session_metadata
        .as_ref()
        .ok_or("Session metadata unavailable")?;
    let archive = Archive::open(req.source)
        .await
        .map_err(|_| "Cannot read conversation archive")?;
    let report = import(archive, store, metadata, req.review).await;
    if report.imported > 0 {
        broadcast(
            &ctx.state,
            "session",
            json!({"kind":"imported"}),
            BroadcastOpts::default(),
        )
        .await;
    }
    Ok(report)
}

async fn scan(source: Source) -> Option<Value> {
    let archive = Archive::open(source).await;
    if archive.as_ref().is_ok_and(|a| a.entries.is_empty()) {
        return None;
    }
    Some(json!({
        "source": source,
        "title": source.title(),
        "count": archive.ok().map(|a| a.entries.len())
    }))
}

pub(super) fn register(reg: &mut MethodRegistry) {
    reg.register(
        "history.scan",
        Box::new(|_| {
            Box::pin(async move {
                let archives = [
                    Source::Codex,
                    Source::Claude,
                    Source::Hermes,
                    Source::OpenClaw,
                    Source::Exports,
                ];
                let results = futures::future::join_all(archives.map(scan)).await;
                let sources: Vec<_> = results.into_iter().flatten().collect();
                Ok(json!({"sources":sources}))
            })
        }),
    );
    reg.register(
        "history.preview",
        Box::new(|ctx| Box::pin(async move { review::preview(ctx).await.map_err(Into::into) })),
    );
    reg.register(
        "history.remember",
        Box::new(|ctx| Box::pin(async move { review::remember(ctx).await.map_err(Into::into) })),
    );
    reg.register(
        "history.import",
        Box::new(|ctx| Box::pin(async move { run(ctx).await.map_err(Into::into) })),
    );
}

#[cfg(test)]
mod tests;
