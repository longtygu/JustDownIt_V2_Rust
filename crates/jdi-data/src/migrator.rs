use std::collections::HashSet;

use chrono::Utc;
use jdi_core::Result;
use rusqlite::params;

use crate::connection::SqliteDatabase;

const INITIAL_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS queues (
    id                TEXT PRIMARY KEY,
    name              TEXT NOT NULL UNIQUE,
    max_concurrent    INTEGER NOT NULL DEFAULT 4,
    schedule_enabled  INTEGER NOT NULL DEFAULT 0,
    start_time        TEXT NULL,
    stop_time         TEXT NULL,
    days_mask         INTEGER NOT NULL DEFAULT 127,
    post_action       INTEGER NOT NULL DEFAULT 0,
    is_default        INTEGER NOT NULL DEFAULT 0,
    created_at        TEXT NOT NULL
);

INSERT OR IGNORE INTO queues (id, name, max_concurrent, schedule_enabled, start_time, stop_time, days_mask, post_action, is_default, created_at)
VALUES
    ('main',  'Main Queue',  4, 0, NULL,    NULL,    127, 0, 1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('night', 'Night Queue', 2, 1, '00:00', '06:00', 127, 0, 0, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));

CREATE TABLE IF NOT EXISTS downloads (
    id                           TEXT PRIMARY KEY,
    url                          TEXT NOT NULL,
    original_url                 TEXT NOT NULL,
    filename                     TEXT NOT NULL,
    save_directory               TEXT NOT NULL,
    final_path                   TEXT NOT NULL,
    temp_path                    TEXT NOT NULL,
    protocol                     INTEGER NOT NULL,
    status                       INTEGER NOT NULL,
    category                     TEXT NOT NULL DEFAULT 'General',
    queue_id                     TEXT NOT NULL DEFAULT 'main',
    total_bytes                  INTEGER NOT NULL DEFAULT -1,
    downloaded_bytes             INTEGER NOT NULL DEFAULT 0,
    supports_ranges              INTEGER NOT NULL DEFAULT 0,
    etag                         TEXT NULL,
    last_modified                TEXT NULL,
    mime_type                    TEXT NULL,
    headers_json                 TEXT NULL,
    cookies_json                 TEXT NULL,
    auth_type                    INTEGER NOT NULL DEFAULT 0,
    auth_payload                 TEXT NULL,
    proxy_json                   TEXT NULL,
    max_connections              INTEGER NOT NULL DEFAULT 8,
    speed_limit_bps              INTEGER NOT NULL DEFAULT 0,
    expected_hash_algo           TEXT NULL,
    expected_hash_value          TEXT NULL,
    actual_hash_value            TEXT NULL,
    hash_verified                INTEGER NULL,
    media_format_id              TEXT NULL,
    torrent_info_hash            TEXT NULL,
    torrent_selected_files_json  TEXT NULL,
    share_ratio_limit            REAL NULL,
    upload_limit_bps             INTEGER NOT NULL DEFAULT 0,
    error_message                TEXT NULL,
    retry_count                  INTEGER NOT NULL DEFAULT 0,
    created_at                   TEXT NOT NULL,
    started_at                   TEXT NULL,
    completed_at                 TEXT NULL,
    updated_at                   TEXT NOT NULL,
    FOREIGN KEY (queue_id) REFERENCES queues(id) ON DELETE RESTRICT
);

CREATE INDEX IF NOT EXISTS ix_downloads_status ON downloads(status);
CREATE INDEX IF NOT EXISTS ix_downloads_queue_status ON downloads(queue_id, status);
CREATE INDEX IF NOT EXISTS ix_downloads_category ON downloads(category);

CREATE TABLE IF NOT EXISTS download_chunks (
    download_id     TEXT NOT NULL,
    chunk_index     INTEGER NOT NULL,
    start_offset    INTEGER NOT NULL,
    end_offset      INTEGER NOT NULL,
    current_offset  INTEGER NOT NULL,
    state           INTEGER NOT NULL,
    updated_at      TEXT NOT NULL,
    PRIMARY KEY (download_id, chunk_index),
    FOREIGN KEY (download_id) REFERENCES downloads(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS category_rules (
    id                TEXT PRIMARY KEY,
    category_name     TEXT NOT NULL,
    target_directory  TEXT NOT NULL,
    priority          INTEGER NOT NULL DEFAULT 100,
    rule_type         INTEGER NOT NULL,
    pattern           TEXT NOT NULL,
    is_enabled        INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE IF NOT EXISTS download_logs (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    download_id  TEXT NOT NULL,
    timestamp    TEXT NOT NULL,
    level        TEXT NOT NULL,
    message      TEXT NOT NULL,
    FOREIGN KEY (download_id) REFERENCES downloads(id) ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS ix_download_logs_download_id ON download_logs(download_id, id DESC);

CREATE TABLE IF NOT EXISTS app_settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
"#;

pub async fn migrate(db: &SqliteDatabase) -> Result<()> {
    db.execute_with_retry(|conn| {
        let tx = conn.transaction()?;

        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_migrations (
                version     INTEGER PRIMARY KEY,
                name        TEXT NOT NULL,
                applied_at  TEXT NOT NULL
            );",
        )?;

        let applied: HashSet<i32> = {
            let mut stmt = tx.prepare("SELECT version FROM schema_migrations;")?;
            let rows = stmt.query_map([], |row| row.get::<_, i32>(0))?;
            rows.collect::<std::result::Result<HashSet<_>, _>>()?
        };

        if !applied.contains(&1) {
            tx.execute_batch(INITIAL_SCHEMA_SQL)?;
            tx.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3);",
                params![1, "001_InitialSchema", Utc::now().to_rfc3339()],
            )?;
        }

        if !applied.contains(&2) {
            let columns: HashSet<String> = {
                let mut stmt = tx.prepare("SELECT name FROM pragma_table_info('downloads');")?;
                let rows = stmt.query_map([], |row| {
                    row.get::<_, String>(0).map(|s| s.to_lowercase())
                })?;
                rows.collect::<std::result::Result<HashSet<_>, _>>()?
            };

            if !columns.contains("mirror_urls_json") {
                tx.execute_batch("ALTER TABLE downloads ADD COLUMN mirror_urls_json TEXT NULL;")?;
            }
            if !columns.contains("sequential_mode") {
                tx.execute_batch(
                    "ALTER TABLE downloads ADD COLUMN sequential_mode INTEGER NOT NULL DEFAULT 0;",
                )?;
            }

            tx.execute(
                "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3);",
                params![2, "002_MirrorsAndSequential", Utc::now().to_rfc3339()],
            )?;
        }

        tx.commit()?;
        Ok(())
    })
    .await
}
