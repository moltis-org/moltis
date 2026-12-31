/// SQLite implementation of the `MemoryStore` trait.
use {async_trait::async_trait, moonkit_memory::Query, sqlx::SqlitePool};

use crate::{
    schema::{ChunkRow, FileRow},
    search::{self, SearchResult},
    store::{CacheEntry, MemoryStore, MergeStrategy},
};

/// Run vector (cosine similarity) search via SQLite, returning top-K results.
async fn vector_search_sqlite(
    pool: &SqlitePool,
    query_embedding: &[f32],
    limit: usize,
) -> crate::error::Result<Vec<SearchResult>> {
    use {futures::TryStreamExt, std::collections::BinaryHeap};

    let mut heap: BinaryHeap<ScoredResult> = BinaryHeap::with_capacity(limit + 1);

    let mut stream = sqlx::query_as::<_, (String, String, String, i64, i64, Option<Vec<u8>>)>(
        "SELECT id, path, source, start_line, end_line, embedding FROM chunks WHERE embedding IS NOT NULL",
    )
    .fetch(pool);

    while let Some((id, path, source, start_line, end_line, emb)) = stream.try_next().await? {
        let Some(emb) = emb else {
            continue;
        };
        let embedding = blob_as_f32_slice(&emb);
        let score = cosine_similarity(query_embedding, &embedding);

        if heap.len() < limit {
            heap.push(ScoredResult {
                score,
                result: SearchResult {
                    chunk_id: id,
                    path,
                    source,
                    start_line,
                    end_line,
                    score,
                    text: String::new(),
                },
            });
        } else if let Some(min) = heap.peek()
            && score > min.score
        {
            heap.pop();
            heap.push(ScoredResult {
                score,
                result: SearchResult {
                    chunk_id: id,
                    path,
                    source,
                    start_line,
                    end_line,
                    score,
                    text: String::new(),
                },
            });
        }
    }

    let mut results: Vec<SearchResult> = heap.into_iter().map(|s| s.result).collect();
    results.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(results)
}

/// Run keyword (FTS5) search via SQLite, returning top-K results.
///
/// Looks for chunks that hold every word of `query`, and only when there are
/// none, for chunks that hold any of them. [`Query`] quotes each word, so FTS5
/// syntax in user input is never interpreted.
async fn keyword_search_sqlite(
    pool: &SqlitePool,
    query: &str,
    limit: usize,
) -> crate::error::Result<Vec<SearchResult>> {
    let Some(query) = Query::new(query) else {
        return Ok(Vec::new());
    };

    let mut rows: Vec<(String, String, String, i64, i64, f64)> = Vec::new();
    for expression in query.tries() {
        rows = sqlx::query_as(
            "SELECT c.id, c.path, c.source, c.start_line, c.end_line, rank
             FROM chunks_fts f
             JOIN chunks c ON c.rowid = f.rowid
             WHERE chunks_fts MATCH ?
             ORDER BY rank
             LIMIT ?",
        )
        .bind(expression)
        .bind(limit as i64)
        .fetch_all(pool)
        .await?;
        if !rows.is_empty() {
            break;
        }
    }

    // FTS5 rank is negative (lower = better). Normalize to 0..1 range.
    let min_rank = rows.iter().map(|r| r.5).fold(f64::INFINITY, f64::min);
    let max_rank = rows.iter().map(|r| r.5).fold(f64::NEG_INFINITY, f64::max);
    let range = max_rank - min_rank;

    Ok(rows
        .into_iter()
        .map(|(id, path, source, start_line, end_line, rank)| {
            let score = if range.abs() < 1e-9 {
                1.0
            } else {
                (1.0 - ((rank - min_rank) / range)) as f32
            };
            SearchResult {
                chunk_id: id,
                path,
                source,
                start_line,
                end_line,
                score,
                text: String::new(),
            }
        })
        .collect())
}

pub struct SqliteMemoryStore {
    pool: SqlitePool,
}

impl SqliteMemoryStore {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

/// Zero-copy cast of a little-endian f32 BLOB to `&[f32]`.
///
/// Falls back to byte-by-byte deserialization if alignment or size is wrong.
fn blob_as_f32_slice(blob: &[u8]) -> std::borrow::Cow<'_, [f32]> {
    match bytemuck::try_cast_slice(blob) {
        Ok(slice) => std::borrow::Cow::Borrowed(slice),
        Err(_) => {
            // Alignment or size mismatch — fall back to manual deserialization.
            let vec: Vec<f32> = blob
                .chunks_exact(4)
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            std::borrow::Cow::Owned(vec)
        },
    }
}

/// Serialize a slice of f32s to a BLOB of little-endian bytes.
fn vec_to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// Cosine similarity between two vectors.
fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut norm_a = 0.0f32;
    let mut norm_b = 0.0f32;
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        norm_a += x * x;
        norm_b += y * y;
    }
    let denom = norm_a.sqrt() * norm_b.sqrt();
    if denom == 0.0 {
        0.0
    } else {
        dot / denom
    }
}

/// A scored result for the top-K min-heap. Ordered by score ascending so the
/// minimum score is at the top, allowing us to evict the worst candidate.
struct ScoredResult {
    score: f32,
    result: SearchResult,
}

impl PartialEq for ScoredResult {
    fn eq(&self, other: &Self) -> bool {
        self.score == other.score
    }
}

impl Eq for ScoredResult {}

impl PartialOrd for ScoredResult {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ScoredResult {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Reverse order: smallest score at top of BinaryHeap (min-heap).
        other
            .score
            .partial_cmp(&self.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    }
}

#[async_trait]
impl MemoryStore for SqliteMemoryStore {
    async fn upsert_file(&self, file: &FileRow) -> crate::error::Result<()> {
        sqlx::query(
            "INSERT INTO files (path, source, hash, mtime, size) VALUES (?, ?, ?, ?, ?)
             ON CONFLICT(path) DO UPDATE SET source=excluded.source, hash=excluded.hash, mtime=excluded.mtime, size=excluded.size",
        )
        .bind(&file.path)
        .bind(&file.source)
        .bind(&file.hash)
        .bind(file.mtime)
        .bind(file.size)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn get_file(&self, path: &str) -> crate::error::Result<Option<FileRow>> {
        let row: Option<(String, String, String, i64, i64)> =
            sqlx::query_as("SELECT path, source, hash, mtime, size FROM files WHERE path = ?")
                .bind(path)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|(path, source, hash, mtime, size)| FileRow {
            path,
            source,
            hash,
            mtime,
            size,
        }))
    }

    async fn delete_file(&self, path: &str) -> crate::error::Result<()> {
        sqlx::query("DELETE FROM files WHERE path = ?")
            .bind(path)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn list_files(&self) -> crate::error::Result<Vec<FileRow>> {
        let rows: Vec<(String, String, String, i64, i64)> =
            sqlx::query_as("SELECT path, source, hash, mtime, size FROM files")
                .fetch_all(&self.pool)
                .await?;
        Ok(rows
            .into_iter()
            .map(|(path, source, hash, mtime, size)| FileRow {
                path,
                source,
                hash,
                mtime,
                size,
            })
            .collect())
    }

    async fn upsert_chunks(&self, chunks: &[ChunkRow]) -> crate::error::Result<()> {
        let mut tx = self.pool.begin().await?;
        for chunk in chunks {
            let emb_blob = chunk.embedding.as_deref();
            sqlx::query(
                "INSERT INTO chunks (id, path, source, start_line, end_line, hash, model, text, embedding, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT(id) DO UPDATE SET
                   path=excluded.path, source=excluded.source, start_line=excluded.start_line,
                   end_line=excluded.end_line, hash=excluded.hash, model=excluded.model,
                   text=excluded.text, embedding=excluded.embedding, updated_at=excluded.updated_at",
            )
            .bind(&chunk.id)
            .bind(&chunk.path)
            .bind(&chunk.source)
            .bind(chunk.start_line)
            .bind(chunk.end_line)
            .bind(&chunk.hash)
            .bind(&chunk.model)
            .bind(&chunk.text)
            .bind(emb_blob)
            .bind(&chunk.updated_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn get_chunks_for_file(&self, path: &str) -> crate::error::Result<Vec<ChunkRow>> {
        let rows: Vec<(String, String, String, i64, i64, String, String, String, Option<Vec<u8>>, String)> =
            sqlx::query_as(
                "SELECT id, path, source, start_line, end_line, hash, model, text, embedding, updated_at FROM chunks WHERE path = ? ORDER BY start_line",
            )
            .bind(path)
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .into_iter()
            .map(
                |(
                    id,
                    path,
                    source,
                    start_line,
                    end_line,
                    hash,
                    model,
                    text,
                    embedding,
                    updated_at,
                )| {
                    ChunkRow {
                        id,
                        path,
                        source,
                        start_line,
                        end_line,
                        hash,
                        model,
                        text,
                        embedding,
                        updated_at,
                    }
                },
            )
            .collect())
    }

    async fn delete_chunks_for_file(&self, path: &str) -> crate::error::Result<()> {
        sqlx::query("DELETE FROM chunks WHERE path = ?")
            .bind(path)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn get_chunk_by_id(&self, id: &str) -> crate::error::Result<Option<ChunkRow>> {
        let row: Option<(String, String, String, i64, i64, String, String, String, Option<Vec<u8>>, String)> =
            sqlx::query_as(
                "SELECT id, path, source, start_line, end_line, hash, model, text, embedding, updated_at FROM chunks WHERE id = ?",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(
            |(id, path, source, start_line, end_line, hash, model, text, embedding, updated_at)| {
                ChunkRow {
                    id,
                    path,
                    source,
                    start_line,
                    end_line,
                    hash,
                    model,
                    text,
                    embedding,
                    updated_at,
                }
            },
        ))
    }

    async fn get_cached_embedding(
        &self,
        provider: &str,
        model: &str,
        hash: &str,
    ) -> crate::error::Result<Option<Vec<f32>>> {
        let row: Option<(Vec<u8>,)> = sqlx::query_as(
            "SELECT embedding FROM embedding_cache WHERE provider = ? AND model = ? AND hash = ?",
        )
        .bind(provider)
        .bind(model)
        .bind(hash)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(blob,)| blob_as_f32_slice(&blob).into_owned()))
    }

    async fn put_cached_embedding(
        &self,
        provider: &str,
        model: &str,
        provider_key: &str,
        hash: &str,
        embedding: &[f32],
    ) -> crate::error::Result<()> {
        let blob = vec_to_blob(embedding);
        let dims = embedding.len() as i64;
        sqlx::query(
            "INSERT INTO embedding_cache (provider, model, provider_key, hash, embedding, dims)
             VALUES (?, ?, ?, ?, ?, ?)
             ON CONFLICT(provider, model, provider_key, hash) DO UPDATE SET
               embedding=excluded.embedding, dims=excluded.dims, updated_at=datetime('now')",
        )
        .bind(provider)
        .bind(model)
        .bind(provider_key)
        .bind(hash)
        .bind(&blob)
        .bind(dims)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn put_cached_embeddings_batch(
        &self,
        entries: &[CacheEntry<'_>],
    ) -> crate::error::Result<()> {
        let mut tx = self.pool.begin().await?;
        for entry in entries {
            let blob = vec_to_blob(entry.embedding);
            let dims = entry.embedding.len() as i64;
            sqlx::query(
                "INSERT INTO embedding_cache (provider, model, provider_key, hash, embedding, dims)
                 VALUES (?, ?, ?, ?, ?, ?)
                 ON CONFLICT(provider, model, provider_key, hash) DO UPDATE SET
                   embedding=excluded.embedding, dims=excluded.dims, updated_at=datetime('now')",
            )
            .bind(entry.provider)
            .bind(entry.model)
            .bind(entry.provider_key)
            .bind(entry.hash)
            .bind(&blob)
            .bind(dims)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn count_cached_embeddings(&self) -> crate::error::Result<usize> {
        let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM embedding_cache")
            .fetch_one(&self.pool)
            .await?;
        Ok(count as usize)
    }

    async fn evict_embedding_cache(&self, keep: usize) -> crate::error::Result<usize> {
        let result = sqlx::query(
            "DELETE FROM embedding_cache WHERE rowid IN (
                SELECT rowid FROM embedding_cache ORDER BY updated_at ASC LIMIT MAX(0, (SELECT COUNT(*) FROM embedding_cache) - ?)
            )",
        )
        .bind(keep as i64)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() as usize)
    }

    #[tracing::instrument(skip(self, embedding, query), fields(query_len = query.len(), limit))]
    async fn hybrid_search(
        &self,
        embedding: &[f32],
        query: &str,
        vector_weight: f32,
        keyword_weight: f32,
        merge_strategy: MergeStrategy,
        limit: usize,
    ) -> crate::error::Result<Vec<SearchResult>> {
        let fetch_limit = limit * 3;

        let vector_results = if !embedding.is_empty() {
            vector_search_sqlite(&self.pool, embedding, fetch_limit).await?
        } else {
            Vec::new()
        };

        let keyword_results = if !query.is_empty() {
            keyword_search_sqlite(&self.pool, query, fetch_limit).await?
        } else {
            Vec::new()
        };

        let merged = match merge_strategy {
            MergeStrategy::Weighted => search::merge_weighted(
                &vector_results,
                &keyword_results,
                vector_weight,
                keyword_weight,
            ),
            MergeStrategy::Rrf { k } => search::merge_rrf(
                &vector_results,
                &keyword_results,
                vector_weight,
                keyword_weight,
                k,
            ),
        };

        let mut final_results: Vec<SearchResult> = merged.into_iter().take(limit).collect();
        search::fill_missing_text(self, &mut final_results).await?;
        Ok(final_results)
    }
}

#[allow(clippy::unwrap_used, clippy::expect_used)]
#[cfg(test)]
mod tests {
    use {super::*, crate::schema::run_migrations};

    async fn setup() -> SqliteMemoryStore {
        let pool = SqlitePool::connect(":memory:").await.unwrap();
        run_migrations(&pool).await.unwrap();
        SqliteMemoryStore::new(pool)
    }

    #[tokio::test]
    async fn test_file_crud() {
        let store = setup().await;
        let file = FileRow {
            path: "memory/2024-01-01.md".into(),
            source: "daily".into(),
            hash: "abc123".into(),
            mtime: 1000,
            size: 500,
        };
        store.upsert_file(&file).await.unwrap();

        let got = store
            .get_file("memory/2024-01-01.md")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got.hash, "abc123");

        assert!(store.get_file("nonexistent").await.unwrap().is_none());

        let files = store.list_files().await.unwrap();
        assert_eq!(files.len(), 1);

        store.delete_file("memory/2024-01-01.md").await.unwrap();
        assert!(
            store
                .get_file("memory/2024-01-01.md")
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn test_chunk_crud() {
        let store = setup().await;
        let file = FileRow {
            path: "test.md".into(),
            source: "daily".into(),
            hash: "h".into(),
            mtime: 0,
            size: 0,
        };
        store.upsert_file(&file).await.unwrap();

        let emb = vec_to_blob(&[1.0, 0.0, 0.0]);
        let chunk = ChunkRow {
            id: "c1".into(),
            path: "test.md".into(),
            source: "daily".into(),
            start_line: 1,
            end_line: 10,
            hash: "ch".into(),
            model: "test-model".into(),
            text: "hello world".into(),
            embedding: Some(emb),
            updated_at: "2024-01-01".into(),
        };
        store.upsert_chunks(&[chunk]).await.unwrap();

        let chunks = store.get_chunks_for_file("test.md").await.unwrap();
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].text, "hello world");

        let got = store.get_chunk_by_id("c1").await.unwrap().unwrap();
        assert_eq!(got.start_line, 1);

        store.delete_chunks_for_file("test.md").await.unwrap();
        assert!(
            store
                .get_chunks_for_file("test.md")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn test_embedding_cache() {
        let store = setup().await;
        let emb = vec![0.1, 0.2, 0.3];
        store
            .put_cached_embedding("openai", "text-embedding-3-small", "key1", "hash1", &emb)
            .await
            .unwrap();

        let cached = store
            .get_cached_embedding("openai", "text-embedding-3-small", "hash1")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(cached.len(), 3);
        assert!((cached[0] - 0.1).abs() < 1e-6);
    }

    #[tokio::test]
    async fn test_vector_search() {
        let store = setup().await;
        let file = FileRow {
            path: "t.md".into(),
            source: "s".into(),
            hash: "h".into(),
            mtime: 0,
            size: 0,
        };
        store.upsert_file(&file).await.unwrap();

        // Insert two chunks with different embeddings
        let c1 = ChunkRow {
            id: "c1".into(),
            path: "t.md".into(),
            source: "s".into(),
            start_line: 1,
            end_line: 5,
            hash: "h1".into(),
            model: "m".into(),
            text: "first".into(),
            embedding: Some(vec_to_blob(&[1.0, 0.0, 0.0])),
            updated_at: "now".into(),
        };
        let c2 = ChunkRow {
            id: "c2".into(),
            path: "t.md".into(),
            source: "s".into(),
            start_line: 6,
            end_line: 10,
            hash: "h2".into(),
            model: "m".into(),
            text: "second".into(),
            embedding: Some(vec_to_blob(&[0.0, 1.0, 0.0])),
            updated_at: "now".into(),
        };
        store.upsert_chunks(&[c1, c2]).await.unwrap();

        let results = store
            .hybrid_search(&[1.0, 0.0, 0.0], "", 1.0, 0.0, MergeStrategy::Weighted, 2)
            .await
            .unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].chunk_id, "c1");
        assert!((results[0].score - 1.0).abs() < 1e-6);
    }

    #[tokio::test]
    async fn test_keyword_search() {
        let store = setup().await;
        let file = FileRow {
            path: "t.md".into(),
            source: "s".into(),
            hash: "h".into(),
            mtime: 0,
            size: 0,
        };
        store.upsert_file(&file).await.unwrap();

        let c1 = ChunkRow {
            id: "c1".into(),
            path: "t.md".into(),
            source: "s".into(),
            start_line: 1,
            end_line: 5,
            hash: "h1".into(),
            model: "m".into(),
            text: "rust programming language".into(),
            embedding: None,
            updated_at: "now".into(),
        };
        let c2 = ChunkRow {
            id: "c2".into(),
            path: "t.md".into(),
            source: "s".into(),
            start_line: 6,
            end_line: 10,
            hash: "h2".into(),
            model: "m".into(),
            text: "python scripting language".into(),
            embedding: None,
            updated_at: "now".into(),
        };
        store.upsert_chunks(&[c1, c2]).await.unwrap();

        let results = store
            .hybrid_search(&[], "rust", 0.0, 1.0, MergeStrategy::Weighted, 10)
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].chunk_id, "c1");
    }

    /// A store with one chunk per text, with ids `c0`, `c1`, and so on.
    async fn setup_with_texts(texts: &[&str]) -> SqliteMemoryStore {
        let store = setup().await;
        let file = FileRow {
            path: "t.md".into(),
            source: "s".into(),
            hash: "h".into(),
            mtime: 0,
            size: 0,
        };
        store.upsert_file(&file).await.unwrap();
        let chunks: Vec<ChunkRow> = texts
            .iter()
            .enumerate()
            .map(|(i, text)| ChunkRow {
                id: format!("c{i}"),
                path: "t.md".into(),
                source: "s".into(),
                start_line: i as i64 + 1,
                end_line: i as i64 + 1,
                hash: format!("h{i}"),
                model: "m".into(),
                text: (*text).into(),
                embedding: None,
                updated_at: "now".into(),
            })
            .collect();
        store.upsert_chunks(&chunks).await.unwrap();
        store
    }

    /// The ids a keyword-only search finds, sorted.
    async fn keyword_ids(store: &SqliteMemoryStore, query: &str) -> Vec<String> {
        let mut ids: Vec<String> = store
            .hybrid_search(&[], query, 0.0, 1.0, MergeStrategy::Weighted, 10)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.chunk_id)
            .collect();
        ids.sort();
        ids
    }

    #[tokio::test]
    async fn test_keyword_search_finds_words_with_punctuation() {
        let store = setup_with_texts(&[
            "Home is at 37.759,-122.433",
            "Run cargo-nextest from src/main.rs",
            "San Francisco Mission District",
        ])
        .await;

        assert_eq!(keyword_ids(&store, "37.759").await, ["c0"]);
        assert_eq!(keyword_ids(&store, "37.759,-122.433").await, ["c0"]);
        assert_eq!(keyword_ids(&store, "cargo-nextest").await, ["c1"]);
        assert_eq!(keyword_ids(&store, "src/main.rs").await, ["c1"]);
    }

    #[tokio::test]
    async fn test_keyword_search_falls_back_to_any_word() {
        let store = setup_with_texts(&[
            "The user prefers a dark theme",
            "The editor theme is light",
            "Lunch is at noon",
        ])
        .await;

        // One chunk holds every word, so the other theme is not returned.
        assert_eq!(keyword_ids(&store, "dark theme").await, ["c0"]);
        // None holds every word, so any of them will do.
        assert_eq!(keyword_ids(&store, "which theme").await, ["c0", "c1"]);
        assert!(keyword_ids(&store, "quantum physics").await.is_empty());
    }

    #[tokio::test]
    async fn test_keyword_search_matches_word_starts() {
        let store = setup_with_texts(&["Snapshot fixtures", "A lone hotshot"]).await;
        assert_eq!(keyword_ids(&store, "snap").await, ["c0"]);
        assert!(keyword_ids(&store, "shot").await.is_empty());
    }

    #[tokio::test]
    async fn test_keyword_search_treats_fts5_syntax_as_text() {
        let store = setup_with_texts(&["San Francisco Mission District"]).await;

        for query in [
            "\"unbalanced",
            "NEAR(a b)",
            "NOT this OR that",
            "text:x",
            "^y",
            "*",
        ] {
            assert!(keyword_ids(&store, query).await.is_empty(), "{query}");
        }
        assert_eq!(keyword_ids(&store, "(mission) + \"").await, ["c0"]);

        // Without a word there is nothing to search for.
        for query in ["", "  ", "..."] {
            assert!(keyword_ids(&store, query).await.is_empty(), "{query:?}");
        }
    }

    #[test]
    fn test_cosine_similarity() {
        assert!((cosine_similarity(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!((cosine_similarity(&[1.0, 0.0], &[0.0, 1.0])).abs() < 1e-6);
        assert!((cosine_similarity(&[1.0, 0.0], &[-1.0, 0.0]) + 1.0).abs() < 1e-6);
        assert_eq!(cosine_similarity(&[], &[]), 0.0);
        assert_eq!(cosine_similarity(&[1.0], &[1.0, 2.0]), 0.0);
    }

    #[test]
    fn test_blob_roundtrip() {
        let v = vec![0.1f32, 0.2, 0.3, -0.5];
        let blob = vec_to_blob(&v);
        let back = blob_as_f32_slice(&blob).into_owned();
        for (a, b) in v.iter().zip(back.iter()) {
            assert!((a - b).abs() < 1e-7);
        }
    }

    // merge_weighted / merge_rrf unit coverage lives in `search::tests` so it
    // runs in plain `cargo test -p moltis-memory` regardless of backend.
}
