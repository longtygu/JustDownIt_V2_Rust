#![forbid(unsafe_code)]

//! Crash-safe SQLite WAL persistence and v0.2.7-compatible schema migrations for JustDownIt V2.

pub mod connection;
pub mod migrator;
pub mod repositories;

pub use connection::SqliteDatabase;
pub use repositories::{
    SqliteCategoryRuleRepository, SqliteDownloadRepository, SqliteQueueRepository,
    SqliteSettingsRepository,
};
