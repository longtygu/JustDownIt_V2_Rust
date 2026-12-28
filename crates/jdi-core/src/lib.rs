#![forbid(unsafe_code)]

//! Core domain models, adaptive multi-segment download engine, and protocol handlers for JustDownIt V2.

pub mod activity_log;
pub mod automation;
pub mod eco;
pub mod engine;
pub mod error;
pub mod media;
pub mod models;
pub mod protocols;
pub mod settings_store;
pub mod text;
pub mod torrent;
pub mod traits;
pub mod updates;

pub use activity_log::ActivityLog;
pub use error::{CoreError, Result};
