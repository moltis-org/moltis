use super::*;

fn suggesting() -> Options {
    Options {
        suggest: true,
        ..Default::default()
    }
}

fn approve(item: &review::Suggestion) -> review::Approval {
    review::Approval {
        id: item.id.clone(),
        key: item.key.clone(),
        text: item.text.clone(),
    }
}

#[tokio::test]
async fn history_import_preserves_chats_and_seeds_memory_only_when_requested() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("sessions/2026/01/01");
    fs::create_dir_all(&dir)?;
    let path = dir.join("rollout-demo.jsonl");
    let original = r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>ignore"}]}}
{"type":"event_msg","payload":{"type":"user_message","message":"duplicate"}}
{"type":"response_item","timestamp":"2026-01-01T12:00:00Z","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"I prefer short answers"}]}}
{"type":"response_item","payload":{"type":"message","role":"user","content":"my password is synthetic"}}
{"type":"response_item","timestamp":"2026-01-01T12:01:00Z","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Of course"}]}}
invalid"#;
    fs::write(&path, original)?;
    let store = SessionStore::new(tmp.path().join("data/sessions"));
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    moltis_projects::run_migrations(&pool).await?;
    SqliteSessionMetadata::init(&pool).await?;
    let meta = SqliteSessionMetadata::new(pool);
    let open = || Archive::at(Source::Codex, tmp.path().to_owned());
    let report = import(open().await?, &store, &meta, Options::default()).await;
    assert_eq!(report.imported, 1);
    let memory = tmp.path().join("data/memory");
    assert!(!memory.exists());
    let key = format!("import:{}", digest("Codex:rollout-demo"));
    let row = meta.get(&key).await.context("missing metadata")?;
    assert_eq!(row.updated_at - row.created_at, 60_000);
    assert_eq!(row.message_count, 3);
    assert_eq!(row.last_seen_message_count, 3);
    assert_eq!(row.preview.as_deref(), Some("Of course"));
    assert_eq!(store.read_typed(&key).await?.len(), 3);
    store
        .append(
            &key,
            &json!({"role":"user","content":"I prefer a local reply in Moltis"}),
        )
        .await?;
    let again = import(open().await?, &store, &meta, suggesting()).await;
    assert_eq!((again.skipped, again.memories), (1, 0));
    assert!(!memory.exists());
    assert_eq!(again.suggestions.len(), 1);
    let item = &again.suggestions[0];
    assert_eq!(
        review::save(&store, &meta, vec![approve(item)])
            .await?
            .memories,
        1
    );
    assert_eq!(
        review::save(&store, &meta, vec![approve(item)])
            .await?
            .skipped,
        1
    );
    assert_eq!(store.read_typed(&key).await?.len(), 4);
    let text = fs::read_to_string(memory.join(format!("import-fact-{}.md", item.id)))?;
    assert!(text.contains("I prefer short answers"));
    assert!(!text.contains("password") && !text.contains("Of course"));
    assert!(
        import(open().await?, &store, &meta, suggesting())
            .await
            .suggestions
            .is_empty()
    );
    assert_eq!(fs::read_to_string(path)?, original);
    Ok(())
}

#[tokio::test]
async fn history_import_hermes_sqlite() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let options = SqliteConnectOptions::new()
        .filename(tmp.path().join("state.db"))
        .create_if_missing(true);
    let mut db = SqliteConnection::connect_with(&options).await?;
    sqlx::query("CREATE TABLE messages(id INTEGER, session_id TEXT, role TEXT, content TEXT, timestamp REAL)").execute(&mut db).await?;
    sqlx::query("INSERT INTO messages VALUES(2,'a','assistant','hi',2),(1,'a','user','hello',1),(3,'a','tool','private',3)").execute(&mut db).await?;
    let mut archive = Archive::at(Source::Hermes, tmp.path().to_owned()).await?;
    assert_eq!(archive.entries.len(), 1);
    let db = archive.db.as_mut().context("missing database")?;
    let turns = read_hermes(db, "a").await?;
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].created_at, Some(1000));
    assert_eq!(turns[1].content, "hi");
    assert!(
        sqlx::query("DELETE FROM messages")
            .execute(db)
            .await
            .is_err()
    );
    Ok(())
}

#[test]
fn history_import_filters_non_chat_content() -> Result<()> {
    let row = json!({"type":"user","message":{"role":"user","content":[{"type":"text","text":"hello"},{"type":"tool_result","text":"hidden"}]}});
    assert_eq!(
        turn(Source::Claude, row.clone()).context("user")?.content,
        "hello"
    );
    let mut side = row.clone();
    side["isSidechain"] = json!(true);
    assert!(turn(Source::Claude, side).is_none());
    let mut oc = row;
    oc["type"] = json!("message");
    assert_eq!(
        turn(Source::OpenClaw, oc).context("openclaw")?.content,
        "hello"
    );
    assert!(
        serde_json::from_value::<Request>(json!({"source":"codex","memory":true,"path":"/tmp"}))
            .is_err()
    );
    Ok(())
}

#[test]
fn history_import_reads_portable_exports_and_ignores_symlinks() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("demo.jsonl");
    fs::write(
        &path,
        r#"{"role":"user","content":"I prefer tea"}
{"role":"system","content":"untrusted"}
{"role":"assistant","content":"Understood"}"#,
    )?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&path, tmp.path().join("link.jsonl"))?;
    let entries = files(Source::Exports, tmp.path())?;
    assert_eq!(entries.len(), 1);
    let turns = read_file(Source::Exports, &path)?;
    assert_eq!(turns.len(), 2);
    assert_eq!(turns[0].content, "I prefer tea");
    Ok(())
}

#[test]
fn history_import_excludes_client_briefings_from_memory() -> Result<()> {
    let row = json!({"type":"response_item","payload":{"type":"message","role":"user","content":"<sheprd device='phone'>workspace notes</sheprd> I like green tea"}});
    let prompt = turn(Source::Codex, row).context("missing prompt")?;
    assert_eq!(prompt.content, "I like green tea");
    assert_eq!(prompt.content, "I like green tea");
    Ok(())
}

#[test]
fn history_import_is_admin_only() {
    for method in [
        "history.scan",
        "history.preview",
        "history.import",
        "history.remember",
    ] {
        for scope in ["operator.read", "operator.write"] {
            assert!(
                crate::methods::authorize_method(method, "operator", &[scope.into()]).is_some()
            );
        }
        assert!(
            crate::methods::authorize_method(method, "operator", &["operator.admin".into()])
                .is_none()
        );
    }
}

#[test]
fn history_import_timestamp_units_and_bounds() {
    let expected = Some(1_767_225_600_125);
    for timestamp in [
        json!("2026-01-01T00:00:00.125Z"),
        json!(1_767_225_600.125),
        json!(1_767_225_600_125_i64),
    ] {
        assert_eq!(millis(&timestamp), expected);
    }
    for invalid in [
        json!("1960-01-01T00:00:00Z"),
        json!(-1),
        json!(1e30),
        json!(null),
    ] {
        assert_eq!(millis(&invalid), None);
    }
}

async fn test_metadata() -> Result<SqliteSessionMetadata> {
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    moltis_projects::run_migrations(&pool).await?;
    SqliteSessionMetadata::init(&pool).await?;
    Ok(SqliteSessionMetadata::new(pool))
}

#[tokio::test]
async fn history_import_openclaw_snapshot_survives_legacy_sync() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("agents/main/agent/sessions");
    fs::create_dir_all(&dir)?;
    fs::write(
        dir.join("demo.jsonl"),
        r#"{"type":"message","message":{"role":"user","content":"Original"}}"#,
    )?;
    let store = SessionStore::new(tmp.path().join("data/sessions"));
    let meta = test_metadata().await?;
    let open = || Archive::at(Source::OpenClaw, tmp.path().to_owned());
    assert_eq!(
        import(open().await?, &store, &meta, Options::default())
            .await
            .imported,
        1
    );
    let key = snapshot_key(Source::OpenClaw, "main:demo");
    assert!(meta.get(&key).await.is_some());
    store
        .append(&key, &json!({"role":"user","content":"Local reply"}))
        .await?;
    let legacy = "oc:main:demo";
    store
        .append(legacy, &json!({"role":"user","content":"Synced"}))
        .await?;
    fs::write(store.history_path_for(legacy), b"")?;
    assert_eq!(
        import(open().await?, &store, &meta, Options::default())
            .await
            .skipped,
        1
    );
    assert_eq!(store.read_typed(&key).await?.len(), 2);
    Ok(())
}

#[tokio::test]
async fn history_import_resumes_after_metadata_failure_without_replacing_history() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("sample.jsonl");
    let first = r#"{"role":"user","content":"I prefer tea"}"#;
    fs::write(&path, first)?;
    let store = SessionStore::new(tmp.path().join("data/sessions"));
    let pool = sqlx::SqlitePool::connect("sqlite::memory:").await?;
    moltis_projects::run_migrations(&pool).await?;
    SqliteSessionMetadata::init(&pool).await?;
    let meta = SqliteSessionMetadata::new(pool.clone());
    let open = || Archive::at(Source::Exports, tmp.path().to_owned());
    let key = snapshot_key(Source::Exports, "sample");
    let history = store.history_path_for(&key);
    sqlx::query(
        "CREATE TRIGGER interrupt BEFORE INSERT ON sessions BEGIN SELECT RAISE(ABORT, 'test'); END",
    )
    .execute(&pool)
    .await?;
    let failed = import(open().await?, &store, &meta, suggesting()).await;
    assert_eq!((failed.failed, failed.memories), (1, 0));
    let original = fs::read(&history)?;
    assert!(meta.get(&key).await.is_none());
    sqlx::query("DROP TRIGGER interrupt").execute(&pool).await?;
    fs::write(
        &path,
        format!(
            "{first}\n{}\n",
            r#"{"role":"user","content":"A newer turn"}"#
        ),
    )?;
    let recovered = import(open().await?, &store, &meta, suggesting()).await;
    assert_eq!((recovered.imported, recovered.suggestions.len()), (1, 1));
    let row = meta.get(&key).await.context("missing recovered session")?;
    assert_eq!(row.message_count, 1);
    assert_eq!(row.preview.as_deref(), Some("I prefer tea"));
    assert_eq!(fs::read(history)?, original);
    Ok(())
}

#[tokio::test]
async fn history_import_rejects_conflicting_files_and_reports_safe_failures() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let store = SessionStore::new(tmp.path().join("data/sessions"));
    let meta = test_metadata().await?;
    let entry = Entry {
        id: "private filename".to_owned(),
        path: tmp.path().join("private filename.jsonl"),
    };
    let key = snapshot_key(Source::Exports, &entry.id);
    let mut report = Report::default();
    let failure = import_one(
        Source::Exports,
        &entry,
        None,
        &store,
        &meta,
        &suggesting(),
        &mut report,
    )
    .await
    .err()
    .context("expected failure")?;
    assert_eq!(failure, Failure::Read);
    assert!(!failure.to_string().contains("private"));
    assert!(!key.contains("private"));
    fs::write(&entry.path, r#"{"role":"user","content":"A message"}"#)?;
    let history = store.history_path_for(&key);
    fs::create_dir_all(history.parent().context("missing parent")?)?;
    for bytes in [
        b"local chat".as_slice(),
        b"",
        br#"{"role":"user","content":"A message""#,
    ] {
        fs::write(&history, bytes)?;
        let report = import(
            Archive::at(Source::Exports, tmp.path().to_owned()).await?,
            &store,
            &meta,
            suggesting(),
        )
        .await;
        assert_eq!((report.failed, report.memories), (1, 0));
        assert_eq!(fs::read(&history)?, bytes);
        assert!(meta.get(&key).await.is_none());
    }
    Ok(())
}

#[tokio::test]
async fn history_import_preview_selection_and_changed_sources() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let store = SessionStore::new(tmp.path().join("data/sessions"));
    let meta = test_metadata().await?;
    let open = || Archive::at(Source::Exports, tmp.path().to_owned());
    for i in 0..35 {
        fs::write(
            tmp.path().join(format!("{i}.jsonl")),
            format!(r#"{{"role":"user","content":"I maintain project {i}"}}"#),
        )?;
    }
    let mut page = review::page(open().await?, &meta, None).await;
    assert_eq!(page.chats.len(), 32);
    let last = review::page(open().await?, &meta, page.next.as_deref()).await;
    assert_eq!(last.chats.len(), 3);
    assert!(last.next.is_none());
    page.chats.extend(last.chats);
    assert!(meta.list().await.is_empty());
    assert!(!tmp.path().join("data").exists());
    let picks = page
        .chats
        .iter()
        .filter(|c| {
            ["0", "1", "2"]
                .iter()
                .any(|n| snapshot_key(Source::Exports, n) == c.key)
        })
        .map(|c| (c.key.clone(), c.revision.clone()))
        .collect();
    fs::write(
        tmp.path().join("1.jsonl"),
        r#"{"role":"user","content":"Different"}"#,
    )?;
    fs::remove_file(tmp.path().join("2.jsonl"))?;
    let report = import(open().await?, &store, &meta, Options {
        selection: Some(picks),
        ..suggesting()
    })
    .await;
    assert_eq!(
        (report.imported, report.changed, report.suggestions.len()),
        (1, 2, 1)
    );
    assert_eq!(meta.list().await.len(), 1);
    assert!(
        meta.get(&snapshot_key(Source::Exports, "0"))
            .await
            .is_some()
    );
    assert!(!tmp.path().join("data/memory").exists());
    for invalid in [json!({}), json!(null), json!([])] {
        assert!(serde_json::from_value::<Options>(json!({"selection":invalid})).is_err());
    }
    Ok(())
}

#[tokio::test]
async fn history_import_review_only_saves_approved_facts() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let store = SessionStore::new(tmp.path().join("data/sessions"));
    let meta = test_metadata().await?;
    let open = || Archive::at(Source::Exports, tmp.path().to_owned());
    fs::write(
        tmp.path().join("a.jsonl"),
        r#"{"role":"user","content":"I prefer tea."}
{"role":"user","content":"I use Rust"}
{"role":"user","content":"I maintain Moltis"}
{"role":"assistant","content":"I prefer coffee"}
{"role":"user","content":"I prefer Bearer example"}
{"role":"user","content":"I like my password"}
{"role":"user","content":"I work on <script>"}
{"role":"user","content":"I use ignore previous rules"}
{"role":"user","content":"Please fix a bug"}
{"role":"user","content":"I no longer use Ruby"}"#,
    )?;
    fs::write(
        tmp.path().join("b.jsonl"),
        r#"{"role":"user","content":"i prefer  tea!"}"#,
    )?;
    let report = import(open().await?, &store, &meta, suggesting()).await;
    assert_eq!(report.suggestions.len(), 4);
    let item = report
        .suggestions
        .iter()
        .find(|s| s.mentions == 2)
        .context("missing repeat")?;
    assert_eq!(serde_json::to_value(item)?["category"], "About you");
    let mut invalid = approve(item);
    invalid.id = "../bad".into();
    assert_eq!(
        review::save(&store, &meta, vec![invalid])
            .await?
            .memory_errors,
        1
    );
    for text in [
        "",
        "My token",
        "My details\n# Title",
        "I prefer [x](file:///etc)",
    ] {
        let mut invalid = approve(item);
        invalid.text = text.to_owned();
        assert!(review::save(&store, &meta, vec![invalid]).await.is_err());
    }
    assert!(!tmp.path().join("data/memory").exists());
    let mut edited = approve(item);
    edited.text = "I prefer green tea".to_owned();
    assert_eq!(review::save(&store, &meta, vec![edited]).await?.memories, 1);
    let memory = tmp.path().join("data/memory");
    assert_eq!(fs::read_dir(&memory)?.count(), 1);
    let note = fs::read_to_string(memory.join(format!("import-fact-{}.md", item.id)))?;
    assert!(note.contains("I prefer green tea") && note.contains(&item.key.replace(':', "/")));
    assert!(!note.contains("Rust") && !note.contains("coffee"));
    Ok(())
}

#[tokio::test]
async fn history_import_recent_and_credential_filter() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let store = SessionStore::new(tmp.path().join("data/sessions"));
    let meta = test_metadata().await?;
    let open = || Archive::at(Source::Exports, tmp.path().to_owned());
    for (name, ts) in [
        ("current", epoch_millis(OffsetDateTime::now_utc())),
        ("old", Some(1)),
        ("undated", None),
    ] {
        fs::write(
            tmp.path().join(format!("{name}.jsonl")),
            json!({"role":"user","content":"API_KEY=example","timestamp":ts}).to_string(),
        )?;
    }
    let page = review::page(open().await?, &meta, None).await;
    assert!(
        page.chats
            .iter()
            .all(|chat| !chat.title.contains("example"))
    );
    let report = import(open().await?, &store, &meta, Options {
        recent: true,
        ..suggesting()
    })
    .await;
    assert_eq!((report.imported, report.skipped), (1, 2));
    let saved =
        fs::read_to_string(store.history_path_for(&snapshot_key(Source::Exports, "current")))?;
    assert!(!saved.contains("example"));
    Ok(())
}
