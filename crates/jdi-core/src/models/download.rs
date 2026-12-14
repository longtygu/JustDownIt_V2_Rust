use std::collections::HashMap;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::enums::{
    AuthType, ChunkState, DownloadProtocol, DownloadStatus, HashAlgorithmType, ProxyType,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfig {
    #[serde(default = "default_proxy_type")]
    pub proxy_type: ProxyType,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
}

fn default_proxy_type() -> ProxyType {
    ProxyType::None
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItem {
    pub id: String,
    pub url: String,
    pub original_url: String,
    pub filename: String,
    pub save_directory: String,
    pub final_path: String,
    pub temp_path: String,
    pub protocol: DownloadProtocol,
    pub status: DownloadStatus,
    pub category: String,
    pub queue_id: String,
    pub total_bytes: i64,
    pub downloaded_bytes: i64,
    pub supports_ranges: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub mime_type: Option<String>,
    pub headers_json: Option<String>,
    pub cookies_json: Option<String>,
    pub auth_type: AuthType,
    pub auth_payload: Option<String>,
    pub proxy_json: Option<String>,
    pub max_connections: i32,
    pub speed_limit_bps: i64,
    pub expected_hash_algo: Option<String>,
    pub expected_hash_value: Option<String>,
    pub actual_hash_value: Option<String>,
    pub hash_verified: Option<bool>,
    pub media_format_id: Option<String>,
    pub torrent_info_hash: Option<String>,
    pub torrent_selected_files_json: Option<String>,
    pub share_ratio_limit: Option<f64>,
    pub upload_limit_bps: i64,
    pub mirror_urls_json: Option<String>,
    pub sequential_mode: bool,
    pub error_message: Option<String>,
    pub retry_count: i32,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadChunk {
    pub download_id: String,
    pub chunk_index: i32,
    pub start_offset: i64,
    pub end_offset: i64,
    pub current_offset: i64,
    pub state: ChunkState,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default)]
pub struct DownloadRequest {
    pub url: String,
    pub filename: Option<String>,
    pub save_directory: String,
    pub category: Option<String>,
    pub queue_id: Option<String>,
    pub headers: HashMap<String, String>,
    pub cookies: Option<String>,
    pub auth_type: Option<AuthType>,
    pub auth_payload: Option<String>,
    pub proxy: Option<ProxyConfig>,
    pub max_connections: Option<i32>,
    pub speed_limit_bps: i64,
    pub expected_hash_algo: Option<HashAlgorithmType>,
    pub expected_hash_value: Option<String>,
    pub mirror_urls: Vec<String>,
    pub sequential_mode: bool,
    pub use_tls_impersonation: bool,
    pub auto_start: bool,
}

#[derive(Debug, Clone)]
pub struct ProbeResult {
    pub final_url: String,
    pub total_bytes: Option<i64>,
    pub supports_ranges: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub mime_type: Option<String>,
    pub suggested_filename: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChunkSnapshot {
    pub chunk_index: i32,
    pub start_offset: i64,
    pub end_offset: i64,
    pub current_offset: i64,
    pub state: ChunkState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgressSnapshot {
    pub download_id: String,
    pub filename: String,
    pub status: DownloadStatus,
    pub total_bytes: i64,
    pub downloaded_bytes: i64,
    pub speed_bytes_per_second: f64,
    pub estimated_remaining: Option<Duration>,
    pub active_connections: usize,
    pub work_steal_count: u64,
    pub chunks: Vec<ChunkSnapshot>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSnapshot {
    pub active_download_count: usize,
    pub aggregate_speed_bytes_per_second: f64,
    pub items: Vec<DownloadProgressSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HashVerificationResult {
    pub is_match: bool,
    pub algorithm: HashAlgorithmType,
    pub expected_hash: String,
    pub actual_hash: String,
}
