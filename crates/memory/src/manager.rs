/// Memory manager: orchestrates file sync, chunking, embedding, and search.
use std::{path::Path, sync::Arc};

use {
    async_trait::async_trait,
    moonkit_memory::Keywords,
    sha2::{Digest, Sha256},
    tracing::{debug, info, warn},
    walkdir::WalkDir,
};

use moltis_agents::memory_writer::{MemoryWriteResult, MemoryWriter};

use crate::{
    chunker::chunk_content,
    config::MemoryConfig,
    embeddings::EmbeddingProvider,
    error::Result,
    schema::{ChunkRow, FileRow},
    search::SearchResult,
    store::{CacheEntry, MemoryStore},
    writer::validate_memory_path,
};

pub struct MemoryManager {
    config: MemoryConfig,
    store: Box<dyn MemoryStore>,
    embedder: Option<Box<dyn EmbeddingProvider>>,
    /// Serializes sync operations so concurrent syncs of the same path can't
    /// interleave their delete+upsert and corrupt the chunk-PK index.
    sync_lock: Arc<tokio::sync::Semaphore>,
}

/// Status info about the memory system.
#[derive(Debug, Clone)]
pub struct MemoryStatus {
    pub total_files: usize,
    pub total_chunks: usize,
    pub embedding_model: String,
    /// SQLite database file size in bytes (0 for in-memory DBs).
    pub db_size_bytes: u64,
    /// Backend type identifier: "sqlite" or "zvec".
    pub backend_type: String,
    /// HNSW index build percentage (zvec only).
    pub hnsw_percent: Option<f64>,
}

impl MemoryStatus {
    /// Human-readable database size (e.g. "12.3 MB").
    pub fn db_size_display(&self) -> String {
        format_bytes(self.db_size_bytes)
    }
}

fn format_bytes(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;
    match bytes {
        b if b >= GB => format!("{:.1} GB", b as f64 / GB as f64),
        b if b >= MB => format!("{:.1} MB", b as f64 / MB as f64),
        b if b >= KB => format!("{:.1} KB", b as f64 / KB as f64),
        b => format!("{b} B"),
    }
}

impl MemoryManager {
    /// Create a memory manager with an embedding provider for hybrid (vector + keyword) search.
    pub fn new(
        config: MemoryConfig,
        store: Box<dyn MemoryStore>,
        embedder: Box<dyn EmbeddingProvider>,
    ) -> Self {
        Self {
            config,
            store,
            embedder: Some(embedder),
            sync_lock: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    /// Create a memory manager without embeddings. Keyword (FTS) search only.
    pub fn keyword_only(config: MemoryConfig, store: Box<dyn MemoryStore>) -> Self {
        Self {
            config,
            store,
            embedder: None,
            sync_lock: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    /// Whether this manager has an embedding provider for vector search.
    pub fn has_embeddings(&self) -> bool {
        self.embedder.is_some()
    }

    /// Backend type identifier from the underlying store.
    pub fn backend_type(&self) -> &'static str {
        self.store.store_type()
    }

    /// Get the citation mode for this manager.
    pub fn citation_mode(&self) -> crate::config::CitationMode {
        self.config.citations
    }

    /// Root data directory used for memory writes, when configured.
    pub fn data_dir(&self) -> Option<&Path> {
        self.config.data_dir.as_deref()
    }

    /// Whether LLM reranking is enabled.
    pub fn llm_reranking_enabled(&self) -> bool {
        self.config.llm_reranking
    }

    /// Resolve a file path by a content-hash prefix.
    pub async fn resolve_file_by_hash_prefix(&self, hash_prefix: &str) -> Result<Option<String>> {
        let prefix = hash_prefix.trim_start_matches('#');
        let files = self.store.list_files().await?;
        Ok(files
            .into_iter()
            .find(|file| file.hash.starts_with(prefix))
            .map(|file| file.path))
    }

    /// Acquire the single sync permit, held until the returned guard drops.
    async fn acquire_sync_lock(&self) -> Result<tokio::sync::SemaphorePermit<'_>> {
        self.sync_lock
            .acquire()
            .await
            .map_err(|e| crate::error::Error::Backend(format!("memory sync semaphore closed: {e}")))
    }

    /// Synchronize: walk configured directories, detect changed files, re-chunk and re-embed.
    pub async fn sync(&self) -> Result<SyncReport> {
        // Serialize against concurrent sync_path/remove_path.
        let _sync_permit = self.acquire_sync_lock().await?;
        let mut report = SyncReport::default();

        let mut discovered_paths = Vec::new();

        for dir in &self.config.memory_dirs {
            if !dir.exists() {
                debug!(?dir, "memory directory does not exist, skipping");
                continue;
            }

            for entry in WalkDir::new(dir).follow_links(true).into_iter().flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if ext != "md" && ext != "markdown" {
                    continue;
                }

                let path_str = path.to_string_lossy().to_string();
                discovered_paths.push(path_str.clone());

                match self.sync_file(path, &path_str, &mut report).await {
                    Ok(changed) => {
                        if changed {
                            report.files_updated += 1;
                        } else {
                            report.files_unchanged += 1;
                        }
                    },
                    Err(e) => {
                        warn!(path = %path_str, error = %e, "failed to sync file");
                        report.errors += 1;
                    },
                }
            }
        }

        // Remove files no longer on disk.
        // Skip the full reconciliation when the DB file count matches the
        // discovered count and nothing was updated — the DB is already clean.
        let existing_files = self.store.list_files().await?;
        if existing_files.len() != discovered_paths.len() || report.files_updated > 0 {
            let discovered_set: std::collections::HashSet<&str> =
                discovered_paths.iter().map(|s| s.as_str()).collect();
            let mut removed_stale = 0usize;
            for file in existing_files {
                if !discovered_set.contains(file.path.as_str()) {
                    debug!(path = %file.path, "removing stale file from memory index");
                    self.store.delete_chunks_for_file(&file.path).await?;
                    self.store.delete_file(&file.path).await?;
                    report.files_removed += 1;
                    removed_stale += 1;
                }
            }
            if removed_stale > 0 {
                info!(
                    removed = removed_stale,
                    "memory: removed stale indexed files"
                );
            }
        }

        // LRU eviction on embedding cache
        let cache_count = self.store.count_cached_embeddings().await.unwrap_or(0);
        if cache_count > CACHE_MAX_ROWS {
            let evicted = self
                .store
                .evict_embedding_cache(CACHE_MAX_ROWS)
                .await
                .unwrap_or(0);
            if evicted > 0 {
                info!(evicted, "embedding cache: evicted old entries");
            }
        }

        Ok(report)
    }

    /// Sync a single file by path. Returns true if it was updated.
    pub async fn sync_path(&self, path: &Path) -> Result<bool> {
        let _sync_permit = self.acquire_sync_lock().await?;
        let path_str = path.to_string_lossy().to_string();
        let mut report = SyncReport::default();
        self.sync_file(path, &path_str, &mut report).await
    }

    /// Remove a file path from the memory index after the backing file is gone.
    pub async fn remove_path(&self, path: &Path) -> Result<bool> {
        let _sync_permit = self.acquire_sync_lock().await?;
        let path_str = path.to_string_lossy().to_string();
        let had_file = self.store.get_file(&path_str).await?.is_some();
        let had_chunks = !self.store.get_chunks_for_file(&path_str).await?.is_empty();
        self.store.delete_chunks_for_file(&path_str).await?;
        self.store.delete_file(&path_str).await?;
        if had_file || had_chunks {
            info!(path = %path_str, "memory: removed file from index");
        }
        Ok(had_file || had_chunks)
    }

    /// Sync a single file. Returns true if it was updated. Accumulates cache stats in `report`.
    async fn sync_file(
        &self,
        path: &Path,
        path_str: &str,
        report: &mut SyncReport,
    ) -> Result<bool> {
        let metadata = tokio::fs::metadata(path).await?;
        let mtime = metadata
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let size = metadata.len() as i64;

        // Fast path: skip read+hash if mtime and size are unchanged.
        if let Some(existing) = self.store.get_file(path_str).await?
            && existing.mtime == mtime
            && existing.size == size
        {
            return Ok(false);
        }

        let content = tokio::fs::read_to_string(path).await?;
        let hash = sha256_hex(&content);

        // Check if content hash is unchanged (mtime changed but content didn't).
        if let Some(existing) = self.store.get_file(path_str).await?
            && existing.hash == hash
        {
            // Update mtime so the fast path works next time.
            let file_row = FileRow {
                path: path_str.to_string(),
                source: existing.source,
                hash: existing.hash,
                mtime,
                size,
            };
            self.store.upsert_file(&file_row).await?;
            return Ok(false);
        }

        // Determine source from path
        let source = match path_str.contains("MEMORY") {
            true => "longterm",
            false => "daily",
        };

        // Update file record
        let file_row = FileRow {
            path: path_str.to_string(),
            source: source.to_string(),
            hash: hash.clone(),
            mtime,
            size,
        };
        self.store.upsert_file(&file_row).await?;
        info!(path = %path_str, source, size, "memory: loaded markdown file");

        // Chunk the content (tree-sitter AST splitting when grammar available, else line-based).
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("md");
        let raw_chunks = chunk_content(
            &content,
            self.config.chunk_size,
            self.config.chunk_overlap,
            ext,
        );

        // Delete old chunks
        self.store.delete_chunks_for_file(path_str).await?;

        // Generate embeddings (if provider available) and create chunk rows.
        let texts: Vec<String> = raw_chunks.iter().map(|c| c.text.clone()).collect();
        let chunk_hashes: Vec<String> = texts.iter().map(|t| sha256_hex(t)).collect();

        let (embeddings, model_name) = if let Some(ref embedder) = self.embedder {
            let provider_key = embedder.provider_key();
            let model = embedder.model_name();

            // Check cache for each chunk
            let mut cached: Vec<Option<Vec<f32>>> = Vec::with_capacity(texts.len());
            for h in &chunk_hashes {
                let hit = self
                    .store
                    .get_cached_embedding(provider_key, model, h)
                    .await?;
                cached.push(hit);
            }

            // Collect indices of cache misses
            let miss_indices: Vec<usize> = cached
                .iter()
                .enumerate()
                .filter(|(_, c)| c.is_none())
                .map(|(i, _)| i)
                .collect();

            report.cache_hits += texts.len() - miss_indices.len();
            report.cache_misses += miss_indices.len();

            // Build embedding vec: cached hits + placeholder for misses
            let mut all_embeddings: Vec<Vec<f32>> =
                cached.into_iter().map(|c| c.unwrap_or_default()).collect();

            // Embed cache misses and store them in a single transaction.
            if !miss_indices.is_empty() {
                let miss_texts: Vec<String> =
                    miss_indices.iter().map(|&i| texts[i].clone()).collect();
                let new_embs = embedder.embed_batch(&miss_texts).await?;

                let mut cache_entries = Vec::with_capacity(new_embs.len());
                for (idx, emb) in miss_indices.iter().zip(&new_embs) {
                    all_embeddings[*idx] = emb.clone();
                    cache_entries.push(CacheEntry {
                        provider: provider_key,
                        model,
                        provider_key,
                        hash: &chunk_hashes[*idx],
                        embedding: emb,
                    });
                }
                self.store
                    .put_cached_embeddings_batch(&cache_entries)
                    .await?;
            }

            (Some(all_embeddings), model.to_string())
        } else {
            (None, String::new())
        };

        let chunk_rows: Vec<ChunkRow> = raw_chunks
            .iter()
            .enumerate()
            .map(|(i, chunk)| {
                let emb_blob = embeddings.as_ref().map(|embs| {
                    embs[i]
                        .iter()
                        .flat_map(|f| f.to_le_bytes())
                        .collect::<Vec<u8>>()
                });
                ChunkRow {
                    id: format!("{}:{}", path_str, i),
                    path: path_str.to_string(),
                    source: source.to_string(),
                    start_line: chunk.start_line as i64,
                    end_line: chunk.end_line as i64,
                    hash: chunk_hashes[i].clone(),
                    model: model_name.clone(),
                    text: chunk.text.clone(),
                    embedding: emb_blob,
                    updated_at: chrono_now(),
                }
            })
            .collect();

        self.store.upsert_chunks(&chunk_rows).await?;
        info!(path = %path_str, chunks = chunk_rows.len(), "synced file");

        Ok(true)
    }

    /// Search memory. Uses hybrid (vector + keyword) when embeddings are available,
    /// falls back to keyword-only search otherwise.
    #[tracing::instrument(skip(self), fields(query_len = query.len(), limit))]
    pub async fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchResult>> {
        #[cfg(feature = "metrics")]
        use moltis_metrics::memory as mem_metrics;

        #[cfg(feature = "metrics")]
        let start = std::time::Instant::now();

        #[cfg(feature = "metrics")]
        let search_type = if self.embedder.is_some() {
            "hybrid"
        } else {
            "keyword"
        };

        #[cfg(feature = "metrics")]
        moltis_metrics::counter!(
            mem_metrics::SEARCHES_TOTAL,
            moltis_metrics::labels::SEARCH_TYPE => search_type
        )
        .increment(1);

        let embedding = if let Some(ref embedder) = self.embedder {
            embedder.embed(query).await?
        } else {
            vec![]
        };

        let strategy = self.config.search_strategy();

        let results = self
            .store
            .hybrid_search(
                &embedding,
                query,
                self.config.vector_weight,
                self.config.keyword_weight,
                strategy,
                limit,
            )
            .await?;

        #[cfg(feature = "metrics")]
        moltis_metrics::histogram!(
            mem_metrics::SEARCH_DURATION_SECONDS,
            moltis_metrics::labels::SEARCH_TYPE => search_type
        )
        .record(start.elapsed().as_secs_f64());

        Ok(results)
    }

    /// Find memories that bear on a whole message, for prefetching.
    ///
    /// Without embeddings, a message such as "what is the weather?" would find
    /// every chunk that holds "the". So this searches for its telling words
    /// alone, and keeps the chunks that hold at least two of them, or the only
    /// one there is.
    #[tracing::instrument(skip(self, message), fields(message_len = message.len(), limit))]
    pub async fn recall(&self, message: &str, limit: usize) -> Result<Vec<SearchResult>> {
        if self.has_embeddings() {
            return self.search(message, limit).await;
        }
        let Some(keywords) = Keywords::new(message) else {
            return Ok(Vec::new());
        };

        let query = keywords.iter().collect::<Vec<_>>().join(" ");
        let mut results = self
            .search(&query, limit.saturating_mul(RECALL_FETCH_MULTIPLIER))
            .await?;
        results.retain(|r| keywords.bear([r.text.as_str()]));
        results.truncate(limit);
        Ok(results)
    }

    /// Get a specific chunk by ID.
    pub async fn get_chunk(&self, id: &str) -> Result<Option<ChunkRow>> {
        self.store.get_chunk_by_id(id).await
    }

    /// Get status information about the memory system.
    pub async fn status(&self) -> Result<MemoryStatus> {
        let files = self.store.list_files().await?;
        let mut total_chunks = 0usize;
        for file in &files {
            let chunks = self.store.get_chunks_for_file(&file.path).await?;
            total_chunks += chunks.len();
        }
        let db_size_bytes = {
            let store_size = self.store.disk_size_bytes();
            if store_size > 0 {
                store_size
            } else {
                std::fs::metadata(&self.config.db_path)
                    .map(|m| m.len())
                    .unwrap_or(0)
            }
        };
        Ok(MemoryStatus {
            total_files: files.len(),
            total_chunks,
            embedding_model: self
                .embedder
                .as_ref()
                .map(|e| e.model_name().to_string())
                .unwrap_or_else(|| "none (keyword-only)".into()),
            db_size_bytes,
            backend_type: self.store.store_type().to_string(),
            hnsw_percent: self.store.hnsw_percent(),
        })
    }
}

/// Maximum content size per write (50 KB).
const MAX_CONTENT_BYTES: usize = 50 * 1024;

#[async_trait]
impl MemoryWriter for MemoryManager {
    async fn write_memory(
        &self,
        file: &str,
        content: &str,
        append: bool,
    ) -> anyhow::Result<MemoryWriteResult> {
        let data_dir = self.config.data_dir.as_ref().ok_or_else(|| {
            anyhow::anyhow!("memory writes are disabled (no data_dir configured)")
        })?;

        if content.len() > MAX_CONTENT_BYTES {
            anyhow::bail!(
                "content exceeds maximum size of {} bytes ({} bytes provided)",
                MAX_CONTENT_BYTES,
                content.len()
            );
        }

        let path = validate_memory_path(data_dir, file)?;

        // Create parent directories if needed.
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let final_content = if append && path.exists() {
            let existing = tokio::fs::read_to_string(&path).await?;
            format!("{existing}\n\n{content}")
        } else {
            content.to_string()
        };

        let bytes_written = final_content.len();
        tokio::fs::write(&path, &final_content).await?;

        debug!(path = %path.display(), bytes = bytes_written, "memory manager: wrote file");

        // Re-index so the content is immediately searchable.
        if let Err(e) = self.sync_path(&path).await {
            warn!(path = %path.display(), error = %e, "memory manager: re-index after write failed");
        }

        Ok(MemoryWriteResult {
            location: path.to_string_lossy().into_owned(),
            bytes_written,
            checkpoint_id: None,
        })
    }
}

/// Sync report.
#[derive(Debug, Default)]
pub struct SyncReport {
    pub files_updated: usize,
    pub files_unchanged: usize,
    pub files_removed: usize,
    pub errors: usize,
    pub cache_hits: usize,
    pub cache_misses: usize,
}

/// How many results `recall` reads for each it may return, as it drops some.
const RECALL_FETCH_MULTIPLIER: usize = 8;

/// Maximum number of embedding cache rows before LRU eviction kicks in.
const CACHE_MAX_ROWS: usize = 50_000;

fn sha256_hex(data: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data.as_bytes());
    format!("{:x}", hasher.finalize())
}

fn chrono_now() -> String {
    // Simple ISO 8601 timestamp without chrono dependency
    let dur = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}", dur.as_secs())
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::{schema::run_migrations, store_sqlite::SqliteMemoryStore},
        async_trait::async_trait,
        std::io::Write,
        tempfile::TempDir,
    };

    /// Mock embedding provider that produces deterministic vectors from content.
    ///
    /// Uses a simple bag-of-keywords approach: each of 8 dimensions corresponds to a
    /// keyword. If the text contains that keyword the dimension is 1.0, otherwise 0.0.
    /// This lets vector search distinguish topics in tests.
    struct MockEmbedder;

    const KEYWORDS: [&str; 8] = [
        "rust", "python", "database", "memory", "search", "network", "cooking", "music",
    ];

    fn keyword_embedding(text: &str) -> Vec<f32> {
        let lower = text.to_lowercase();
        KEYWORDS
            .iter()
            .map(|kw| {
                if lower.contains(kw) {
                    1.0
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[async_trait]
    impl EmbeddingProvider for MockEmbedder {
        async fn embed(&self, text: &str) -> Result<Vec<f32>> {
            Ok(keyword_embedding(text))
        }

        fn model_name(&self) -> &str {
            "mock-model"
        }

        fn dimensions(&self) -> usize {
            8
        }

        fn provider_key(&self) -> &str {
            "mock"
        }
    }

    async fn setup() -> (MemoryManager, TempDir) {
        let tmp = TempDir::new().unwrap();
        let mem_dir = tmp.path().join("memory");
        std::fs::create_dir_all(&mem_dir).unwrap();

        let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
        run_migrations(&pool).await.unwrap();

        let config = MemoryConfig {
            db_path: ":memory:".into(),
            memory_dirs: vec![mem_dir],
            chunk_size: 50,
            chunk_overlap: 10,
            vector_weight: 0.7,
            keyword_weight: 0.3,
            ..Default::default()
        };

        let store = Box::new(SqliteMemoryStore::new(pool));
        let embedder = Box::new(MockEmbedder);

        (MemoryManager::new(config, store, embedder), tmp)
    }

    #[tokio::test]
    async fn test_sync_and_search() {
        let (manager, tmp) = setup().await;
        let mem_dir = tmp.path().join("memory");

        // Create a test file
        let mut f = std::fs::File::create(mem_dir.join("2024-01-01.md")).unwrap();
        writeln!(f, "# Daily Log").unwrap();
        writeln!(f, "Today I worked on the Rust memory system.").unwrap();
        writeln!(f, "It uses SQLite for storage and hybrid search.").unwrap();

        // Sync
        let report = manager.sync().await.unwrap();
        assert_eq!(report.files_updated, 1);
        assert_eq!(report.files_unchanged, 0);

        // Sync again - should be unchanged
        let report2 = manager.sync().await.unwrap();
        assert_eq!(report2.files_updated, 0);
        assert_eq!(report2.files_unchanged, 1);

        // Status
        let status = manager.status().await.unwrap();
        assert_eq!(status.total_files, 1);
        assert!(status.total_chunks > 0);
        assert_eq!(status.embedding_model, "mock-model");
    }

    #[tokio::test]
    async fn test_sync_detects_changes() {
        let (manager, tmp) = setup().await;
        let mem_dir = tmp.path().join("memory");
        let file_path = mem_dir.join("test.md");

        std::fs::write(&file_path, "version 1").unwrap();
        let r1 = manager.sync().await.unwrap();
        assert_eq!(r1.files_updated, 1);

        std::fs::write(&file_path, "version 2 with different content").unwrap();
        let r2 = manager.sync().await.unwrap();
        assert_eq!(r2.files_updated, 1);
    }

    #[tokio::test]
    async fn test_sync_removes_deleted_files() {
        let (manager, tmp) = setup().await;
        let mem_dir = tmp.path().join("memory");
        let file_path = mem_dir.join("temp.md");

        std::fs::write(&file_path, "temporary content").unwrap();
        manager.sync().await.unwrap();

        std::fs::remove_file(&file_path).unwrap();
        let report = manager.sync().await.unwrap();
        assert_eq!(report.files_removed, 1);
    }

    /// End-to-end: sync markdown files, then search and verify the returned text
    /// matches what was written.
    #[tokio::test]
    async fn test_search_returns_synced_content() {
        let (manager, tmp) = setup().await;
        let mem_dir = tmp.path().join("memory");

        std::fs::write(
            mem_dir.join("2024-01-15.md"),
            "# Rust and memory\nToday I built a Rust memory system with search capabilities.",
        )
        .unwrap();

        manager.sync().await.unwrap();

        // Search for "rust memory" — should return the chunk we just synced
        let results = manager.search("rust memory", 5).await.unwrap();
        assert!(!results.is_empty(), "search should return results");
        let texts: Vec<&str> = results.iter().map(|r| r.text.as_str()).collect();
        let combined = texts.join(" ");
        assert!(
            combined.contains("Rust memory system"),
            "search results should contain the synced text, got: {combined}"
        );
    }

    /// Keyword (FTS) search works through the manager after sync.
    #[tokio::test]
    async fn test_keyword_search_through_manager() {
        let (manager, tmp) = setup().await;
        let mem_dir = tmp.path().join("memory");

        std::fs::write(
            mem_dir.join("log.md"),
            "Rust programming is great for building fast systems.",
        )
        .unwrap();

        manager.sync().await.unwrap();

        // Keyword search bypasses embeddings—FTS5 MATCH query
        let results = manager.search("programming", 5).await.unwrap();
        assert!(
            !results.is_empty(),
            "keyword search should find 'programming'"
        );
        assert!(
            results[0].text.contains("programming"),
            "top result should contain the search term"
        );
    }

    /// Multiple files with distinct topics: searching for one topic should rank that
    /// file's chunks higher than unrelated files.
    #[tokio::test]
    async fn test_multi_file_topic_separation() {
        let (manager, tmp) = setup().await;
        let mem_dir = tmp.path().join("memory");

        std::fs::write(
            mem_dir.join("rust.md"),
            "Rust is a systems programming language focused on safety and performance.",
        )
        .unwrap();
        std::fs::write(
            mem_dir.join("cooking.md"),
            "Today I tried a new cooking recipe for pasta with garlic and olive oil.",
        )
        .unwrap();
        std::fs::write(
            mem_dir.join("music.md"),
            "Listened to music all afternoon. Jazz and classical music are relaxing.",
        )
        .unwrap();

        manager.sync().await.unwrap();

        let status = manager.status().await.unwrap();
        assert_eq!(status.total_files, 3);

        // Search for "rust" — the rust.md chunk should come first
        let results = manager.search("rust", 5).await.unwrap();
        assert!(!results.is_empty());
        assert!(
            results[0].path.contains("rust.md"),
            "top result for 'rust' should come from rust.md, got: {}",
            results[0].path
        );

        // Search for "cooking" — the cooking.md chunk should come first
        let results = manager.search("cooking", 5).await.unwrap();
        assert!(!results.is_empty());
        assert!(
            results[0].path.contains("cooking.md"),
            "top result for 'cooking' should come from cooking.md, got: {}",
            results[0].path
        );

        // Search for "music" — the music.md chunk should come first
        let results = manager.search("music", 5).await.unwrap();
        assert!(!results.is_empty());
        assert!(
            results[0].path.contains("music.md"),
            "top result for 'music' should come from music.md, got: {}",
            results[0].path
        );
    }

    /// Sync many files and verify search still completes (basic scale sanity check).
    #[tokio::test]
    async fn test_scale_many_files() {
        let (manager, tmp) = setup().await;
        let mem_dir = tmp.path().join("memory");

        // Create 50 files, each with several lines
        for i in 0..50 {
            let topic = &KEYWORDS[i % KEYWORDS.len()];
            let mut content = format!("# File {i} about {topic}\n\n");
            for j in 0..20 {
                content.push_str(&format!(
                    "Line {j}: This paragraph discusses {topic} in detail with enough words to fill a line.\n"
                ));
            }
            std::fs::write(mem_dir.join(format!("file_{i:03}.md")), &content).unwrap();
        }

        let report = manager.sync().await.unwrap();
        assert_eq!(report.files_updated, 50);

        let status = manager.status().await.unwrap();
        assert_eq!(status.total_files, 50);
        assert!(
            status.total_chunks >= 50,
            "should have at least one chunk per file, got {}",
            status.total_chunks
        );

        // Search should still return results
        let results = manager.search("database", 10).await.unwrap();
        assert!(
            !results.is_empty(),
            "search across 50 files should return results"
        );

        // All top results should be about database
        for r in &results {
            assert!(
                r.text.to_lowercase().contains("database"),
                "result should be about database, got: {}",
                r.text.chars().take(80).collect::<String>()
            );
        }
    }

    /// Keyword-only mode: sync and search without any embedding provider.
    #[tokio::test]
    async fn test_recall_without_embeddings_needs_telling_words() {
        let tmp = TempDir::new().unwrap();
        let mem_dir = tmp.path().join("memory");
        std::fs::create_dir_all(&mem_dir).unwrap();
        std::fs::write(
            mem_dir.join("tests.md"),
            "Snapshot tests need a short TMPDIR on the build machine.",
        )
        .unwrap();
        std::fs::write(mem_dir.join("lunch.md"), "Lunch is at noon in the kitchen.").unwrap();

        let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
        run_migrations(&pool).await.unwrap();
        let config = MemoryConfig {
            db_path: ":memory:".into(),
            memory_dirs: vec![mem_dir],
            ..Default::default()
        };
        let manager = MemoryManager::keyword_only(config, Box::new(SqliteMemoryStore::new(pool)));
        manager.sync().await.unwrap();

        // Search answers with whatever shares a word, even a common one.
        let message = "What is the weather in Paris?";
        assert!(!manager.search(message, 3).await.unwrap().is_empty());
        assert!(manager.recall(message, 3).await.unwrap().is_empty());

        // Two telling words are enough, although most are not in the note.
        let found = manager
            .recall("Why are the snapshot tests failing again?", 3)
            .await
            .unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].path.ends_with("tests.md"));

        // A message without any finds nothing, and the limit holds.
        assert!(manager.recall("and the it of", 3).await.unwrap().is_empty());
        assert!(
            manager
                .recall("snapshot tests", 0)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn test_recall_with_embeddings_is_a_search() {
        let (manager, tmp) = setup().await;
        std::fs::write(tmp.path().join("memory/a.md"), "Notes about cooking rice.").unwrap();
        manager.sync().await.unwrap();

        // The message has no word of the note, only its meaning to the embedder.
        let message = "homecooking tips?";
        let found = manager.recall(message, 3).await.unwrap();
        let searched = manager.search(message, 3).await.unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].chunk_id, searched[0].chunk_id);
    }

    #[tokio::test]
    async fn test_keyword_only_mode() {
        let tmp = TempDir::new().unwrap();
        let mem_dir = tmp.path().join("memory");
        std::fs::create_dir_all(&mem_dir).unwrap();

        let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
        run_migrations(&pool).await.unwrap();

        let config = MemoryConfig {
            db_path: ":memory:".into(),
            memory_dirs: vec![mem_dir.clone()],
            chunk_size: 50,
            chunk_overlap: 10,
            ..Default::default()
        };

        let store = Box::new(SqliteMemoryStore::new(pool));
        let manager = MemoryManager::keyword_only(config, store);

        assert!(!manager.has_embeddings());

        // Write a test file and sync (should work without embeddings).
        std::fs::write(
            mem_dir.join("note.md"),
            "Rust programming is great for building fast systems.",
        )
        .unwrap();

        let report = manager.sync().await.unwrap();
        assert_eq!(report.files_updated, 1);

        let status = manager.status().await.unwrap();
        assert_eq!(status.total_files, 1);
        assert!(status.total_chunks > 0);
        assert_eq!(status.embedding_model, "none (keyword-only)");

        // Keyword search should still work.
        let results = manager.search("programming", 5).await.unwrap();
        assert!(
            !results.is_empty(),
            "keyword-only search should find results"
        );
        assert!(results[0].text.contains("programming"));
    }

    /// Mock embedder that counts how many texts it has been asked to embed.
    struct CountingEmbedder {
        embed_count: std::sync::atomic::AtomicUsize,
    }

    impl CountingEmbedder {
        fn new() -> Self {
            Self {
                embed_count: std::sync::atomic::AtomicUsize::new(0),
            }
        }

        fn count(&self) -> usize {
            self.embed_count.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    #[async_trait]
    impl EmbeddingProvider for CountingEmbedder {
        async fn embed(&self, text: &str) -> Result<Vec<f32>> {
            self.embed_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(keyword_embedding(text))
        }

        fn model_name(&self) -> &str {
            "mock-model"
        }

        fn dimensions(&self) -> usize {
            8
        }

        fn provider_key(&self) -> &str {
            "mock"
        }
    }

    #[tokio::test]
    async fn test_embedding_cache_hits() {
        let tmp = TempDir::new().unwrap();
        let mem_dir = tmp.path().join("memory");
        std::fs::create_dir_all(&mem_dir).unwrap();

        let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
        run_migrations(&pool).await.unwrap();

        let config = MemoryConfig {
            db_path: ":memory:".into(),
            memory_dirs: vec![mem_dir.clone()],
            chunk_size: 50,
            chunk_overlap: 10,
            vector_weight: 0.7,
            keyword_weight: 0.3,
            ..Default::default()
        };

        let embedder = Arc::new(CountingEmbedder::new());
        let embedder_ref = Arc::clone(&embedder);

        // Wrap in a forwarding provider that delegates to the Arc'd one.
        struct ArcEmbedder(Arc<CountingEmbedder>);

        #[async_trait]
        impl EmbeddingProvider for ArcEmbedder {
            async fn embed(&self, text: &str) -> Result<Vec<f32>> {
                self.0.embed(text).await
            }

            fn model_name(&self) -> &str {
                self.0.model_name()
            }

            fn dimensions(&self) -> usize {
                self.0.dimensions()
            }

            fn provider_key(&self) -> &str {
                self.0.provider_key()
            }
        }

        let store = Box::new(SqliteMemoryStore::new(pool));
        let manager = MemoryManager::new(config, store, Box::new(ArcEmbedder(embedder)));

        // Write a file and sync
        std::fs::write(
            mem_dir.join("test.md"),
            "Rust programming with database and memory search features.",
        )
        .unwrap();

        let r1 = manager.sync().await.unwrap();
        assert_eq!(r1.files_updated, 1);
        assert!(r1.cache_misses > 0);
        assert_eq!(r1.cache_hits, 0);
        let first_embed_count = embedder_ref.count();
        assert!(first_embed_count > 0);

        // Modify the file so it gets re-chunked, but same text content -> cache hits
        // Actually, we need to change the file hash to trigger re-sync.
        // Instead, delete the file record but keep the cache, then re-sync.
        // Simplest: write a second file with same chunk text won't work.
        // Best approach: delete file from store and re-sync.
        // Actually the easiest way: write same content but change the file hash
        // by adding a trailing newline.
        std::fs::write(
            mem_dir.join("test.md"),
            "Rust programming with database and memory search features.\n",
        )
        .unwrap();

        let r2 = manager.sync().await.unwrap();
        assert_eq!(r2.files_updated, 1);
        // The chunk text is the same, so we should get cache hits
        assert!(r2.cache_hits > 0, "second sync should have cache hits");
        // No new embeddings should have been generated
        assert_eq!(
            embedder_ref.count(),
            first_embed_count,
            "no new embed calls expected on cache hit"
        );
    }

    #[test]
    fn test_sha256_hex() {
        let hash = sha256_hex("hello");
        assert_eq!(hash.len(), 64);
        // Known SHA-256 of "hello"
        assert_eq!(
            hash,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    // --- MemoryWriter impl tests ---

    /// Create a `MemoryManager` with `data_dir` set, enabling write support.
    async fn setup_writable() -> (MemoryManager, TempDir) {
        let tmp = TempDir::new().unwrap();
        let data_dir = tmp.path().to_path_buf();
        let mem_dir = data_dir.join("memory");
        std::fs::create_dir_all(&mem_dir).unwrap();

        let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
        run_migrations(&pool).await.unwrap();

        let config = MemoryConfig {
            db_path: ":memory:".into(),
            data_dir: Some(data_dir),
            memory_dirs: vec![mem_dir],
            chunk_size: 50,
            chunk_overlap: 10,
            vector_weight: 0.7,
            keyword_weight: 0.3,
            ..Default::default()
        };

        let store = Box::new(SqliteMemoryStore::new(pool));
        let embedder = Box::new(MockEmbedder);

        (MemoryManager::new(config, store, embedder), tmp)
    }

    #[tokio::test]
    async fn test_memory_writer_overwrite() {
        let (manager, tmp) = setup_writable().await;
        let data_dir = tmp.path().to_path_buf();

        manager
            .write_memory("MEMORY.md", "first", false)
            .await
            .unwrap();
        manager
            .write_memory("MEMORY.md", "second", false)
            .await
            .unwrap();

        let content = std::fs::read_to_string(data_dir.join("MEMORY.md")).unwrap();
        assert_eq!(content, "second");
    }

    #[tokio::test]
    async fn test_memory_writer_append() {
        let (manager, tmp) = setup_writable().await;
        let data_dir = tmp.path().to_path_buf();

        manager
            .write_memory("MEMORY.md", "first", false)
            .await
            .unwrap();
        manager
            .write_memory("MEMORY.md", "second", true)
            .await
            .unwrap();

        let content = std::fs::read_to_string(data_dir.join("MEMORY.md")).unwrap();
        assert!(content.contains("first"));
        assert!(content.contains("second"));
    }

    #[tokio::test]
    async fn test_memory_writer_creates_parent_dir() {
        let tmp = TempDir::new().unwrap();
        let data_dir = tmp.path().to_path_buf();
        // Do NOT pre-create memory/ dir

        let pool = sqlx::SqlitePool::connect(":memory:").await.unwrap();
        run_migrations(&pool).await.unwrap();

        let config = MemoryConfig {
            db_path: ":memory:".into(),
            data_dir: Some(data_dir.clone()),
            memory_dirs: vec![data_dir.join("memory")],
            ..Default::default()
        };

        let store = Box::new(SqliteMemoryStore::new(pool));
        let manager = MemoryManager::keyword_only(config, store);

        manager
            .write_memory("memory/notes.md", "hello", false)
            .await
            .unwrap();

        assert!(data_dir.join("memory").join("notes.md").exists());
    }

    #[tokio::test]
    async fn test_memory_writer_size_limit() {
        let (manager, _tmp) = setup_writable().await;

        let big = "x".repeat(MAX_CONTENT_BYTES + 1);
        let result = manager.write_memory("MEMORY.md", &big, false).await;
        assert!(result.is_err(), "oversized content should be rejected");

        let at_limit = "x".repeat(MAX_CONTENT_BYTES);
        let result = manager.write_memory("MEMORY.md", &at_limit, false).await;
        assert!(result.is_ok(), "content at limit should succeed");
    }

    #[tokio::test]
    async fn test_memory_writer_rejects_path_traversal() {
        let (manager, _tmp) = setup_writable().await;

        for bad_path in &[
            "../etc/passwd",
            "memory/../../../etc/passwd",
            "memory/../../secret.md",
        ] {
            let result = manager.write_memory(bad_path, "test", false).await;
            assert!(result.is_err(), "should reject path traversal: {bad_path}");
        }
    }

    #[tokio::test]
    async fn test_memory_writer_rejects_absolute_paths() {
        let (manager, _tmp) = setup_writable().await;

        let result = manager.write_memory("/etc/passwd", "test", false).await;
        assert!(result.is_err(), "should reject absolute paths");
    }

    #[tokio::test]
    async fn test_memory_writer_rejects_invalid_names() {
        let (manager, _tmp) = setup_writable().await;

        let invalid = &[
            "memory/notes.txt",
            "memory/.md",
            "memory/a b c.md",
            "memory/sub/nested.md",
            "random.md",
            "foo/bar.md",
        ];

        for name in invalid {
            let result = manager.write_memory(name, "test", false).await;
            assert!(result.is_err(), "should reject invalid name: {name}");
        }
    }

    #[tokio::test]
    async fn test_memory_writer_reindexes() {
        let (manager, _tmp) = setup_writable().await;

        manager
            .write_memory(
                "memory/recipe.md",
                "The cooking recipe uses garlic and olive oil.",
                false,
            )
            .await
            .unwrap();

        // Content should be immediately searchable
        let results = manager.search("cooking", 5).await.unwrap();
        assert!(!results.is_empty(), "saved content should be searchable");
        assert!(
            results[0].text.contains("cooking"),
            "search should find the saved text"
        );
    }

    #[tokio::test]
    async fn test_memory_writer_returns_correct_result() {
        let (manager, tmp) = setup_writable().await;
        let data_dir = tmp.path().to_path_buf();

        let result = manager
            .write_memory("MEMORY.md", "hello world", false)
            .await
            .unwrap();

        assert_eq!(
            result.location,
            data_dir.join("MEMORY.md").to_string_lossy()
        );
        assert_eq!(result.bytes_written, "hello world".len());
    }

    #[tokio::test]
    async fn test_memory_writer_disabled_without_data_dir() {
        let (manager, _tmp) = setup().await;

        // setup() does not set data_dir, so writes should be rejected
        let result = manager.write_memory("MEMORY.md", "test", false).await;
        assert!(result.is_err(), "writes should fail without data_dir");
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("no data_dir configured"),
            "error should mention data_dir"
        );
    }
}
