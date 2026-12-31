use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use jdi_core::models::{
    AuthType, CategoryRule, CategoryRuleType, ChunkState, DownloadChunk, DownloadItem,
    DownloadLogEntry, DownloadProtocol, DownloadQueue, DownloadStatus, PostCompletionAction,
};
use jdi_core::traits::{
    CategoryRuleRepository, DownloadRepository, QueueRepository, SecretProtector,
    SettingsRepository,
};
use jdi_core::Result;
use rusqlite::{params, OptionalExtension, Row};

use crate::connection::SqliteDatabase;

fn parse_utc(raw: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|_| Utc::now())
}

fn parse_opt_utc(raw: Option<String>) -> Option<DateTime<Utc>> {
    raw.as_deref().map(parse_utc)
}

fn map_download_row(row: &Row<'_>) -> rusqlite::Result<DownloadItem> {
    let protocol_i: i32 = row.get("protocol")?;
    let status_i: i32 = row.get("status")?;
    let auth_i: i32 = row.get("auth_type")?;
    let hash_verified: Option<i32> = row.get("hash_verified")?;
    let created_raw: String = row.get("created_at")?;
    let started_raw: Option<String> = row.get("started_at")?;
    let completed_raw: Option<String> = row.get("completed_at")?;
    let updated_raw: String = row.get("updated_at")?;

    Ok(DownloadItem {
        id: row.get("id")?,
        url: row.get("url")?,
        original_url: row.get("original_url")?,
        filename: row.get("filename")?,
        save_directory: row.get("save_directory")?,
        final_path: row.get("final_path")?,
        temp_path: row.get("temp_path")?,
        protocol: DownloadProtocol::try_from(protocol_i).unwrap_or(DownloadProtocol::Http),
        status: DownloadStatus::try_from(status_i).unwrap_or(DownloadStatus::Queued),
        category: row.get("category")?,
        queue_id: row.get("queue_id")?,
        total_bytes: row.get("total_bytes")?,
        downloaded_bytes: row.get("downloaded_bytes")?,
        supports_ranges: row.get::<_, i32>("supports_ranges")? != 0,
        etag: row.get("etag")?,
        last_modified: row.get("last_modified")?,
        mime_type: row.get("mime_type")?,
        headers_json: row.get("headers_json")?,
        cookies_json: row.get("cookies_json")?,
        auth_type: AuthType::try_from(auth_i).unwrap_or(AuthType::None),
        auth_payload: row.get("auth_payload")?,
        proxy_json: row.get("proxy_json")?,
        max_connections: row.get("max_connections")?,
        speed_limit_bps: row.get("speed_limit_bps")?,
        expected_hash_algo: row.get("expected_hash_algo")?,
        expected_hash_value: row.get("expected_hash_value")?,
        actual_hash_value: row.get("actual_hash_value")?,
        hash_verified: hash_verified.map(|v| v != 0),
        media_format_id: row.get("media_format_id")?,
        torrent_info_hash: row.get("torrent_info_hash")?,
        torrent_selected_files_json: row.get("torrent_selected_files_json")?,
        share_ratio_limit: row.get("share_ratio_limit")?,
        upload_limit_bps: row.get("upload_limit_bps")?,
        mirror_urls_json: row.get("mirror_urls_json")?,
        sequential_mode: row.get::<_, i32>("sequential_mode")? != 0,
        error_message: row.get("error_message")?,
        retry_count: row.get("retry_count")?,
        created_at: parse_utc(&created_raw),
        started_at: parse_opt_utc(started_raw),
        completed_at: parse_opt_utc(completed_raw),
        updated_at: parse_utc(&updated_raw),
    })
}

#[derive(Clone)]
pub struct SqliteDownloadRepository {
    db: SqliteDatabase,
    secrets: Option<Arc<dyn SecretProtector>>,
}

impl SqliteDownloadRepository {
    pub fn new(db: SqliteDatabase) -> Self {
        Self { db, secrets: None }
    }

    pub fn with_secrets(db: SqliteDatabase, secrets: Arc<dyn SecretProtector>) -> Self {
        Self {
            db,
            secrets: Some(secrets),
        }
    }

    fn protect_opt(&self, value: Option<String>) -> Result<Option<String>> {
        match (value, &self.secrets) {
            (Some(v), Some(sec)) if !v.is_empty() => Ok(Some(sec.protect(&v)?)),
            (v, _) => Ok(v),
        }
    }

    fn unprotect_item(&self, mut item: DownloadItem) -> Result<DownloadItem> {
        if let Some(sec) = &self.secrets {
            if let Some(v) = item.headers_json.take() {
                item.headers_json = sec.unprotect(&v)?;
            }
            if let Some(v) = item.cookies_json.take() {
                item.cookies_json = sec.unprotect(&v)?;
            }
            if let Some(v) = item.auth_payload.take() {
                item.auth_payload = sec.unprotect(&v)?;
            }
            if let Some(v) = item.proxy_json.take() {
                item.proxy_json = sec.unprotect(&v)?;
            }
        }
        Ok(item)
    }
}

#[async_trait]
impl DownloadRepository for SqliteDownloadRepository {
    async fn get_by_id(&self, id: &str) -> Result<Option<DownloadItem>> {
        let id = id.to_string();
        let row = self
            .db
            .execute_with_retry(move |conn| {
                conn.query_row(
                    "SELECT * FROM downloads WHERE id = ?1;",
                    params![&id],
                    map_download_row,
                )
                .optional()
            })
            .await?;
        row.map(|item| self.unprotect_item(item)).transpose()
    }

    async fn get_all(&self) -> Result<Vec<DownloadItem>> {
        let rows: Vec<DownloadItem> = self
            .db
            .execute_with_retry(|conn| {
                let mut stmt = conn.prepare("SELECT * FROM downloads ORDER BY created_at DESC;")?;
                let rows = stmt.query_map([], map_download_row)?;
                rows.collect()
            })
            .await?;
        let secrets = self.secrets.clone();
        // Run DPAPI/keyring unprotection off the Tokio async workers, and never wipe the whole
        // download list if a single row has an unreadable legacy secret.
        tokio::task::spawn_blocking(move || {
            let unprotect_field = |opt: Option<String>| -> Option<String> {
                match (opt, &secrets) {
                    (Some(v), Some(s)) if !v.is_empty() => match s.unprotect(&v) {
                        Ok(plain) => plain,
                        Err(e) => {
                            tracing::warn!(error = %e, "Failed to decrypt download secret field; omitting secret for row");
                            None
                        }
                    },
                    (other, _) => other,
                }
            };
            rows.into_iter()
                .map(|mut item| {
                    item.headers_json = unprotect_field(item.headers_json);
                    item.cookies_json = unprotect_field(item.cookies_json);
                    item.auth_payload = unprotect_field(item.auth_payload);
                    item.proxy_json = unprotect_field(item.proxy_json);
                    item
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| jdi_core::CoreError::Internal(format!("unprotect task join error: {e}")))
    }

    async fn get_all_summaries(&self) -> Result<Vec<DownloadItem>> {
        let mut rows: Vec<DownloadItem> = self
            .db
            .execute_with_retry(|conn| {
                let mut stmt = conn.prepare("SELECT * FROM downloads ORDER BY created_at DESC;")?;
                let rows = stmt.query_map([], map_download_row)?;
                rows.collect()
            })
            .await?;
        for item in &mut rows {
            item.headers_json = None;
            item.cookies_json = None;
            item.auth_payload = None;
            item.proxy_json = None;
        }
        Ok(rows)
    }

    async fn upsert(&self, item: &DownloadItem) -> Result<()> {
        let mut item = item.clone();
        item.headers_json = self.protect_opt(item.headers_json)?;
        item.cookies_json = self.protect_opt(item.cookies_json)?;
        item.auth_payload = self.protect_opt(item.auth_payload)?;
        item.proxy_json = self.protect_opt(item.proxy_json)?;
        self.db
            .execute_with_retry(move |conn| {
                conn.execute(
                    "INSERT INTO downloads (
                        id, url, original_url, filename, save_directory, final_path, temp_path,
                        protocol, status, category, queue_id, total_bytes, downloaded_bytes,
                        supports_ranges, etag, last_modified, mime_type, headers_json, cookies_json,
                        auth_type, auth_payload, proxy_json, max_connections, speed_limit_bps,
                        expected_hash_algo, expected_hash_value, actual_hash_value, hash_verified,
                        media_format_id, torrent_info_hash, torrent_selected_files_json,
                        share_ratio_limit, upload_limit_bps, mirror_urls_json, sequential_mode,
                        error_message, retry_count, created_at, started_at, completed_at, updated_at
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                        ?8, ?9, ?10, ?11, ?12, ?13,
                        ?14, ?15, ?16, ?17, ?18, ?19,
                        ?20, ?21, ?22, ?23, ?24,
                        ?25, ?26, ?27, ?28,
                        ?29, ?30, ?31,
                        ?32, ?33, ?34, ?35,
                        ?36, ?37, ?38, ?39, ?40, ?41
                    )
                    ON CONFLICT(id) DO UPDATE SET
                        url = excluded.url,
                        original_url = excluded.original_url,
                        filename = excluded.filename,
                        save_directory = excluded.save_directory,
                        final_path = excluded.final_path,
                        temp_path = excluded.temp_path,
                        protocol = excluded.protocol,
                        status = excluded.status,
                        category = excluded.category,
                        queue_id = excluded.queue_id,
                        total_bytes = excluded.total_bytes,
                        downloaded_bytes = excluded.downloaded_bytes,
                        supports_ranges = excluded.supports_ranges,
                        etag = excluded.etag,
                        last_modified = excluded.last_modified,
                        mime_type = excluded.mime_type,
                        headers_json = excluded.headers_json,
                        cookies_json = excluded.cookies_json,
                        auth_type = excluded.auth_type,
                        auth_payload = excluded.auth_payload,
                        proxy_json = excluded.proxy_json,
                        max_connections = excluded.max_connections,
                        speed_limit_bps = excluded.speed_limit_bps,
                        expected_hash_algo = excluded.expected_hash_algo,
                        expected_hash_value = excluded.expected_hash_value,
                        actual_hash_value = excluded.actual_hash_value,
                        hash_verified = excluded.hash_verified,
                        media_format_id = excluded.media_format_id,
                        torrent_info_hash = excluded.torrent_info_hash,
                        torrent_selected_files_json = excluded.torrent_selected_files_json,
                        share_ratio_limit = excluded.share_ratio_limit,
                        upload_limit_bps = excluded.upload_limit_bps,
                        mirror_urls_json = excluded.mirror_urls_json,
                        sequential_mode = excluded.sequential_mode,
                        error_message = excluded.error_message,
                        retry_count = excluded.retry_count,
                        started_at = excluded.started_at,
                        completed_at = excluded.completed_at,
                        updated_at = excluded.updated_at;",
                    params![
                        item.id,
                        item.url,
                        item.original_url,
                        item.filename,
                        item.save_directory,
                        item.final_path,
                        item.temp_path,
                        item.protocol.as_i32(),
                        item.status.as_i32(),
                        item.category,
                        item.queue_id,
                        item.total_bytes,
                        item.downloaded_bytes,
                        i32::from(item.supports_ranges),
                        item.etag,
                        item.last_modified,
                        item.mime_type,
                        item.headers_json,
                        item.cookies_json,
                        item.auth_type.as_i32(),
                        item.auth_payload,
                        item.proxy_json,
                        item.max_connections,
                        item.speed_limit_bps,
                        item.expected_hash_algo,
                        item.expected_hash_value,
                        item.actual_hash_value,
                        item.hash_verified.map(i32::from),
                        item.media_format_id,
                        item.torrent_info_hash,
                        item.torrent_selected_files_json,
                        item.share_ratio_limit,
                        item.upload_limit_bps,
                        item.mirror_urls_json,
                        i32::from(item.sequential_mode),
                        item.error_message,
                        item.retry_count,
                        item.created_at.to_rfc3339(),
                        item.started_at.map(|t| t.to_rfc3339()),
                        item.completed_at.map(|t| t.to_rfc3339()),
                        item.updated_at.to_rfc3339(),
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn update_progress(
        &self,
        download_id: &str,
        downloaded_bytes: i64,
        status: DownloadStatus,
    ) -> Result<()> {
        let id = download_id.to_string();
        let now = Utc::now().to_rfc3339();
        self.db
            .execute_with_retry(move |conn| {
                conn.execute(
                    "UPDATE downloads
                     SET downloaded_bytes = ?1, status = ?2, updated_at = ?3
                     WHERE id = ?4 AND status NOT IN (3, 7, 8, 9);",
                    params![downloaded_bytes, status.as_i32(), &now, &id],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, download_id: &str) -> Result<()> {
        let id = download_id.to_string();
        self.db
            .execute_with_retry(move |conn| {
                conn.execute("DELETE FROM downloads WHERE id = ?1;", params![&id])?;
                Ok(())
            })
            .await
    }

    async fn save_chunks(&self, download_id: &str, chunks: &[DownloadChunk]) -> Result<()> {
        let id = download_id.to_string();
        let chunks = chunks.to_vec();
        self.db
            .execute_with_retry(move |conn| {
                let tx = conn.transaction()?;
                tx.execute(
                    "DELETE FROM download_chunks WHERE download_id = ?1;",
                    params![&id],
                )?;
                {
                    let mut stmt = tx.prepare(
                        "INSERT INTO download_chunks (
                            download_id, chunk_index, start_offset, end_offset, current_offset, state, updated_at
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7);",
                    )?;
                    for c in &chunks {
                        stmt.execute(params![
                            &id,
                            c.chunk_index,
                            c.start_offset,
                            c.end_offset,
                            c.current_offset,
                            c.state.as_i32(),
                            c.updated_at.to_rfc3339(),
                        ])?;
                    }
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }

    async fn get_chunks(&self, download_id: &str) -> Result<Vec<DownloadChunk>> {
        let id = download_id.to_string();
        self.db
            .execute_with_retry(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT download_id, chunk_index, start_offset, end_offset, current_offset, state, updated_at
                     FROM download_chunks WHERE download_id = ?1 ORDER BY chunk_index ASC;",
                )?;
                let rows = stmt.query_map(params![&id], |row| {
                    let state_i: i32 = row.get(5)?;
                    let updated: String = row.get(6)?;
                    Ok(DownloadChunk {
                        download_id: row.get(0)?,
                        chunk_index: row.get(1)?,
                        start_offset: row.get(2)?,
                        end_offset: row.get(3)?,
                        current_offset: row.get(4)?,
                        state: ChunkState::try_from(state_i).unwrap_or(ChunkState::Pending),
                        updated_at: parse_utc(&updated),
                    })
                })?;
                rows.collect()
            })
            .await
    }

    async fn append_log(&self, download_id: &str, level: &str, message: &str) -> Result<()> {
        let id = download_id.to_string();
        let level = level.to_string();
        let message = message.to_string();
        let now = Utc::now().to_rfc3339();
        self.db
            .execute_with_retry(move |conn| {
                conn.execute(
                    "INSERT INTO download_logs (download_id, timestamp, level, message) VALUES (?1, ?2, ?3, ?4);",
                    params![&id, &now, &level, &message],
                )?;
                Ok(())
            })
            .await
    }

    async fn get_logs(&self, download_id: &str, limit: usize) -> Result<Vec<DownloadLogEntry>> {
        let id = download_id.to_string();
        let limit = limit as i64;
        self.db
            .execute_with_retry(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, download_id, timestamp, level, message
                     FROM download_logs WHERE download_id = ?1 ORDER BY id DESC LIMIT ?2;",
                )?;
                let rows = stmt.query_map(params![&id, limit], |row| {
                    let ts: String = row.get(2)?;
                    Ok(DownloadLogEntry {
                        id: row.get(0)?,
                        download_id: row.get(1)?,
                        timestamp: parse_utc(&ts),
                        level: row.get(3)?,
                        message: row.get(4)?,
                    })
                })?;
                rows.collect()
            })
            .await
    }

    async fn checkpoint_wal(&self) -> Result<()> {
        self.db
            .execute_with_retry(|conn| {
                conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
                Ok(())
            })
            .await
    }

    async fn prune_old_logs(&self, keep_per_download: usize) -> Result<usize> {
        let keep = keep_per_download as i64;
        self.db
            .execute_with_retry(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM download_logs
                     WHERE id IN (
                         SELECT id FROM (
                             SELECT id, ROW_NUMBER() OVER (PARTITION BY download_id ORDER BY id DESC) AS rn
                             FROM download_logs
                         ) WHERE rn > ?1
                     );",
                    params![keep],
                )?;
                Ok(deleted)
            })
            .await
    }
}

#[derive(Debug, Clone)]
pub struct SqliteQueueRepository {
    db: SqliteDatabase,
}

impl SqliteQueueRepository {
    pub fn new(db: SqliteDatabase) -> Self {
        Self { db }
    }
}

#[async_trait]
impl QueueRepository for SqliteQueueRepository {
    async fn get_all(&self) -> Result<Vec<DownloadQueue>> {
        self.db
            .execute_with_retry(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, name, max_concurrent, schedule_enabled, start_time, stop_time,
                            days_mask, post_action, is_default, created_at
                     FROM queues ORDER BY is_default DESC, name ASC;",
                )?;
                let rows = stmt.query_map([], |row| {
                    let post_i: i32 = row.get(7)?;
                    let created: String = row.get(9)?;
                    Ok(DownloadQueue {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        max_concurrent: row.get(2)?,
                        schedule_enabled: row.get::<_, i32>(3)? != 0,
                        start_time: row.get(4)?,
                        stop_time: row.get(5)?,
                        days_mask: row.get(6)?,
                        post_action: PostCompletionAction::try_from(post_i)
                            .unwrap_or(PostCompletionAction::None),
                        is_default: row.get::<_, i32>(8)? != 0,
                        created_at: parse_utc(&created),
                    })
                })?;
                rows.collect()
            })
            .await
    }

    async fn upsert(&self, queue: &DownloadQueue) -> Result<()> {
        let q = queue.clone();
        self.db
            .execute_with_retry(move |conn| {
                conn.execute(
                    "INSERT INTO queues (
                        id, name, max_concurrent, schedule_enabled, start_time, stop_time,
                        days_mask, post_action, is_default, created_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                    ON CONFLICT(id) DO UPDATE SET
                        name = excluded.name,
                        max_concurrent = excluded.max_concurrent,
                        schedule_enabled = excluded.schedule_enabled,
                        start_time = excluded.start_time,
                        stop_time = excluded.stop_time,
                        days_mask = excluded.days_mask,
                        post_action = excluded.post_action,
                        is_default = excluded.is_default;",
                    params![
                        q.id,
                        q.name,
                        q.max_concurrent,
                        i32::from(q.schedule_enabled),
                        q.start_time,
                        q.stop_time,
                        q.days_mask,
                        q.post_action.as_i32(),
                        i32::from(q.is_default),
                        q.created_at.to_rfc3339(),
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, queue_id: &str) -> Result<()> {
        let id = queue_id.to_string();
        self.db
            .execute_with_retry(move |conn| {
                conn.execute("DELETE FROM queues WHERE id = ?1;", params![&id])?;
                Ok(())
            })
            .await
    }
}

#[derive(Debug, Clone)]
pub struct SqliteCategoryRuleRepository {
    db: SqliteDatabase,
}

impl SqliteCategoryRuleRepository {
    pub fn new(db: SqliteDatabase) -> Self {
        Self { db }
    }
}

#[async_trait]
impl CategoryRuleRepository for SqliteCategoryRuleRepository {
    async fn get_all(&self) -> Result<Vec<CategoryRule>> {
        self.db
            .execute_with_retry(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, category_name, target_directory, priority, rule_type, pattern, is_enabled
                     FROM category_rules ORDER BY priority ASC, category_name ASC;",
                )?;
                let rows = stmt.query_map([], |row| {
                    let rt: i32 = row.get(4)?;
                    Ok(CategoryRule {
                        id: row.get(0)?,
                        category_name: row.get(1)?,
                        target_directory: row.get(2)?,
                        priority: row.get(3)?,
                        rule_type: CategoryRuleType::try_from(rt)
                            .unwrap_or(CategoryRuleType::Extension),
                        pattern: row.get(5)?,
                        is_enabled: row.get::<_, i32>(6)? != 0,
                    })
                })?;
                rows.collect()
            })
            .await
    }

    async fn upsert(&self, rule: &CategoryRule) -> Result<()> {
        let r = rule.clone();
        self.db
            .execute_with_retry(move |conn| {
                conn.execute(
                    "INSERT INTO category_rules (
                        id, category_name, target_directory, priority, rule_type, pattern, is_enabled
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                    ON CONFLICT(id) DO UPDATE SET
                        category_name = excluded.category_name,
                        target_directory = excluded.target_directory,
                        priority = excluded.priority,
                        rule_type = excluded.rule_type,
                        pattern = excluded.pattern,
                        is_enabled = excluded.is_enabled;",
                    params![
                        r.id,
                        r.category_name,
                        r.target_directory,
                        r.priority,
                        r.rule_type.as_i32(),
                        r.pattern,
                        i32::from(r.is_enabled),
                    ],
                )?;
                Ok(())
            })
            .await
    }

    async fn delete(&self, rule_id: &str) -> Result<()> {
        let id = rule_id.to_string();
        self.db
            .execute_with_retry(move |conn| {
                conn.execute("DELETE FROM category_rules WHERE id = ?1;", params![&id])?;
                Ok(())
            })
            .await
    }
}

#[derive(Debug, Clone)]
pub struct SqliteSettingsRepository {
    db: SqliteDatabase,
}

impl SqliteSettingsRepository {
    pub fn new(db: SqliteDatabase) -> Self {
        Self { db }
    }
}

#[async_trait]
impl SettingsRepository for SqliteSettingsRepository {
    async fn get(&self, key: &str) -> Result<Option<String>> {
        let key = key.to_string();
        self.db
            .execute_with_retry(move |conn| {
                conn.query_row(
                    "SELECT value FROM app_settings WHERE key = ?1;",
                    params![&key],
                    |row| row.get::<_, String>(0),
                )
                .optional()
            })
            .await
    }

    async fn set(&self, key: &str, value: &str) -> Result<()> {
        let key = key.to_string();
        let value = value.to_string();
        let now = Utc::now().to_rfc3339();
        self.db
            .execute_with_retry(move |conn| {
                conn.execute(
                    "INSERT INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at;",
                    params![&key, &value, &now],
                )?;
                Ok(())
            })
            .await
    }

    async fn get_all(&self) -> Result<HashMap<String, String>> {
        self.db
            .execute_with_retry(|conn| {
                let mut stmt = conn.prepare("SELECT key, value FROM app_settings;")?;
                let rows = stmt.query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?;
                let mut map = HashMap::new();
                for pair in rows {
                    let (k, v) = pair?;
                    map.insert(k, v);
                }
                Ok(map)
            })
            .await
    }
}
