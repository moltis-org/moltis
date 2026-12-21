use super::*;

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
    let report = import(open().await?, &store, &meta, false).await;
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
            &json!({"role":"user","content":"continued in Moltis"}),
        )
        .await?;
    let again = import(open().await?, &store, &meta, true).await;
    assert_eq!((again.skipped, again.memories), (1, 1));
    assert_eq!(store.read_typed(&key).await?.len(), 4);
    let text = fs::read_to_string(memory.join(format!("import-{}.md", digest(&key))))?;
    assert!(text.contains("I prefer short answers"));
    assert!(!text.contains("password") && !text.contains("Of course"));
    assert_eq!(import(open().await?, &store, &meta, true).await.memories, 0);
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
    let note = memory_note(Source::Codex, "demo", &[prompt]).context("missing note")?;
    assert!(note.contains("green tea") && !note.contains("workspace"));
    Ok(())
}

#[test]
fn history_import_is_admin_only() {
    for method in ["history.scan", "history.import"] {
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
