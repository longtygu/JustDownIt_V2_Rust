use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jdi_core::{CoreError, Result};
use rand::Rng;
use rusqlite::{Connection, ErrorCode, OpenFlags};

const MAX_POOL_CONNECTIONS: usize = 4;

/// Crash-safe SQLite WAL handle with a bounded reusable connection pool so frequent UI
/// polls, scheduler ticks, and chunk checkpoints don't re-open files and re-run 5 PRAGMAs.
#[derive(Clone)]
pub struct SqliteDatabase {
    path: PathBuf,
    pooled: Arc<Mutex<Vec<Connection>>>,
}

impl std::fmt::Debug for SqliteDatabase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteDatabase")
            .field("path", &self.path)
            .finish()
    }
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
            pooled: Arc::new(Mutex::new(Vec::with_capacity(MAX_POOL_CONNECTIONS))),
        };
        // Initialize WAL mode once on open and seed the reusable connection pool.
        let conn = db
            .open_connection_raw()
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        conn.execute_batch("PRAGMA journal_mode = WAL;")
            .map_err(|e| CoreError::Storage(e.to_string()))?;
        if let Ok(mut pool) = db.pooled.lock() {
            pool.push(conn);
        }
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

    fn checkout_connection(&self) -> std::result::Result<Connection, rusqlite::Error> {
        if let Ok(mut pool) = self.pooled.lock() {
            if let Some(conn) = pool.pop() {
                return Ok(conn);
            }
        }
        self.open_connection_raw()
    }

    fn checkin_connection(&self, conn: Connection) {
        if let Ok(mut pool) = self.pooled.lock() {
            if pool.len() < MAX_POOL_CONNECTIONS {
                pool.push(conn);
            }
        }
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
                let mut conn = match db.checkout_connection() {
                    Ok(c) => c,
                    Err(e) => return Err(CoreError::Storage(e.to_string())),
                };
                let res = op(&mut conn);
                match res {
                    Ok(v) => {
                        db.checkin_connection(conn);
                        return Ok(v);
                    }
                    Err(rusqlite::Error::SqliteFailure(err, _))
                        if matches!(
                            err.code,
                            ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked
                        ) && attempt < 4 =>
                    {
                        db.checkin_connection(conn);
                        let jitter: u64 = rand::thread_rng().gen_range(0..=15);
                        std::thread::sleep(Duration::from_millis(delay_ms + jitter));
                        delay_ms = delay_ms.saturating_mul(2);
                    }
                    Err(e) => {
                        // Drop potentially broken connection rather than returning it to pool.
                        drop(conn);
                        return Err(CoreError::Storage(e.to_string()));
                    }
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
