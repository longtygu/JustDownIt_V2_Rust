#![forbid(unsafe_code)]

//! Core domain models, adaptive multi-segment download engine, and protocol handlers for JustDownIt V2.

pub mod automation;
pub mod eco;
pub mod engine;
pub mod error;
pub mod media;
pub mod models;
pub mod protocols;
pub mod settings_store;
pub mod text;
pub mod traits;

pub use error::{CoreError, Result};
