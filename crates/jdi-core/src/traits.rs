use std::collections::HashMap;
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;

use crate::error::Result;
use crate::models::{
    CategoryRule, DownloadChunk, DownloadItem, DownloadLogEntry, DownloadQueue, DownloadStatus,
    PostCompletionAction, PowerSource,
};

pub trait SecretProtector: Send + Sync {
    fn is_protected(&self, value: &str) -> bool;
    fn protect(&self, plaintext: &str) -> Result<String>;
    fn unprotect(&self, stored: &str) -> Result<Option<String>>;
}

pub trait PlatformFs: Send + Sync {
    fn preallocate_sparse(&self, file: &File, total_bytes: u64) -> Result<()>;
    fn write_all_at(&self, file: &File, offset: u64, buf: &[u8]) -> Result<()>;
    fn read_exact_at(&self, file: &File, offset: u64, buf: &mut [u8]) -> Result<()>;
    fn free_disk_space_bytes(&self, path: &Path) -> Result<u64>;
}

pub trait PlatformPower: Send + Sync {
    fn set_eco_mode(&self, enable: bool) -> Result<()>;
    fn set_prevent_sleep(&self, enable: bool) -> Result<()>;
    fn power_source(&self) -> PowerSource;
    fn is_fullscreen_app_active(&self) -> bool;
    fn execute_power_action(&self, action: PostCompletionAction) -> Result<()>;
}

pub trait PlatformServices: Send + Sync {
    fn secrets(&self) -> Arc<dyn SecretProtector>;
    fn fs(&self) -> Arc<dyn PlatformFs>;
    fn power(&self) -> Arc<dyn PlatformPower>;
}

#[async_trait]
pub trait DownloadRepository: Send + Sync {
    async fn get_by_id(&self, id: &str) -> Result<Option<DownloadItem>>;
    async fn get_all(&self) -> Result<Vec<DownloadItem>>;
    /// Returns all download rows with encrypted credential/header fields omitted (`None`)
    /// so UI refreshes, scheduler dispatches, and listing APIs avoid DPAPI/Keyring decryption.
    async fn get_all_summaries(&self) -> Result<Vec<DownloadItem>> {
        self.get_all().await
    }
    async fn upsert(&self, item: &DownloadItem) -> Result<()>;
    async fn update_progress(
        &self,
        download_id: &str,
        downloaded_bytes: i64,
        status: DownloadStatus,
    ) -> Result<()>;
    async fn delete(&self, download_id: &str) -> Result<()>;
    async fn save_chunks(&self, download_id: &str, chunks: &[DownloadChunk]) -> Result<()>;
    async fn get_chunks(&self, download_id: &str) -> Result<Vec<DownloadChunk>>;
    async fn append_log(&self, download_id: &str, level: &str, message: &str) -> Result<()>;
    async fn get_logs(&self, download_id: &str, limit: usize) -> Result<Vec<DownloadLogEntry>>;
    async fn checkpoint_wal(&self) -> Result<()>;
    async fn prune_old_logs(&self, keep_per_download: usize) -> Result<usize>;
}

#[async_trait]
pub trait QueueRepository: Send + Sync {
    async fn get_all(&self) -> Result<Vec<DownloadQueue>>;
    async fn upsert(&self, queue: &DownloadQueue) -> Result<()>;
    async fn delete(&self, queue_id: &str) -> Result<()>;
}

#[async_trait]
pub trait CategoryRuleRepository: Send + Sync {
    async fn get_all(&self) -> Result<Vec<CategoryRule>>;
    async fn upsert(&self, rule: &CategoryRule) -> Result<()>;
    async fn delete(&self, rule_id: &str) -> Result<()>;
}

#[async_trait]
pub trait SettingsRepository: Send + Sync {
    async fn get(&self, key: &str) -> Result<Option<String>>;
    async fn set(&self, key: &str, value: &str) -> Result<()>;
    async fn get_all(&self) -> Result<HashMap<String, String>>;
}
