use std::path::{Path, PathBuf};
use std::time::Duration;

use jdi_core::{CoreError, Result};
use rand::Rng;
use rusqlite::{Connection, ErrorCode, OpenFlags};

#[derive(Debug, Clone)]
pub struct SqliteDatabase {
    path: PathBuf,
}

impl SqliteDatabase {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let db = Self {
            path: path.to_path_buf(),
        };
        // Initialize WAL mode once on open so individual queries don't contend on journal mode changes.
        let conn = db
            .open_connection_raw()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        conn.execute_batch("PRAGMA journal_mode = WAL;")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        Ok(db)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn open_connection_raw(&self) -> std::result::Result<Connection, rusqlite::Error> {
        let conn = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_URI,
        )?;

        conn.execute_batch(
            "PRAGMA synchronous = NORMAL;
             PRAGMA busy_timeout = 5000;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;
             PRAGMA cache_size = -8000;",
        )?;

        Ok(conn)
    }

    pub async fn execute_with_retry<T, F>(&self, op: F) -> Result<T>
    where
        T: Send + 'static,
        F: Fn(&mut Connection) -> std::result::Result<T, rusqlite::Error> + Send + 'static,
    {
        let db = self.clone();
        tokio::task::spawn_blocking(move || {
            let mut delay_ms: u64 = 25;
            for attempt in 0..5 {
                let res = db.open_connection_raw().and_then(|mut conn| op(&mut conn));
                match res {
                    Ok(v) => return Ok(v),
                    Err(rusqlite::Error::SqliteFailure(err, _))
                        if matches!(
                            err.code,
                            ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked
                        ) && attempt < 4 =>
                    {
                        let jitter: u64 = rand::thread_rng().gen_range(0..=15);
                        std::thread::sleep(Duration::from_millis(delay_ms + jitter));
                        delay_ms = delay_ms.saturating_mul(2);
                    }
                    Err(e) => return Err(CoreError::Storage(e.to_string())),
                }
            }
            Err(CoreError::Storage(
                "SQLite write exhausted retry attempts due to lock contention".to_string(),
            ))
        })
        .await
        .map_err(|e| CoreError::Internal(format!("sqlite task join error: {e}")))?
    }

    pub async fn migrate(&self) -> Result<()> {
        crate::migrator::migrate(self).await
    }

    pub async fn applied_migrations(&self) -> Result<Vec<i32>> {
        self.execute_with_retry(|conn| {
            let mut stmt =
                conn.prepare("SELECT version FROM schema_migrations ORDER BY version")?;
            let rows = stmt.query_map([], |row| row.get::<_, i32>(0))?;
            rows.collect()
        })
        .await
    }

    pub async fn journal_mode(&self) -> Result<String> {
        self.execute_with_retry(|conn| {
            conn.query_row("PRAGMA journal_mode;", [], |row| row.get::<_, String>(0))
        })
        .await
    }
}
