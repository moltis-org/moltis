use super::SqliteSessionMetadata;

impl SqliteSessionMetadata {
    /// Publish a complete imported session in one write, without changing existing chats.
    pub async fn insert_imported(
        &self,
        key: &str,
        label: &str,
        preview: &str,
        created: u64,
        updated: u64,
        count: u32,
    ) -> Result<bool, sqlx::Error> {
        let result = sqlx::query(
            "INSERT INTO sessions (key,id,label,preview,created_at,updated_at,message_count,last_seen_message_count,version)
             VALUES (?,?,?,?,?,?,?,?,0) ON CONFLICT(key) DO NOTHING",
        )
        .bind(key)
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(label)
        .bind(preview)
        .bind(created as i64)
        .bind(updated as i64)
        .bind(i64::from(count))
        .bind(i64::from(count))
        .execute(&self.pool)
        .await?;
        if result.rows_affected() == 0 {
            return Ok(false);
        }
        self.emit(crate::session_events::SessionEvent::Created {
            session_key: key.to_owned(),
        });
        Ok(true)
    }
}
