use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::sync::Mutex;

use crate::engine::backpressure::DiskBackpressureController;
use crate::traits::PlatformFs;
use crate::{CoreError, Result};

pub struct ZeroMergeFileWriter {
    temp_path: PathBuf,
    file: Mutex<Option<Arc<File>>>,
    fs: Arc<dyn PlatformFs>,
    backpressure: Arc<DiskBackpressureController>,
    flush_buffer_size: usize,
}

impl ZeroMergeFileWriter {
    pub fn open(
        temp_path: PathBuf,
        total_bytes: Option<u64>,
        fs: Arc<dyn PlatformFs>,
        backpressure: Arc<DiskBackpressureController>,
        flush_buffer_size: usize,
    ) -> Result<Self> {
        if let Some(parent) = temp_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&temp_path)?;

        if let Some(total) = total_bytes {
            if total > 0 && file.metadata()?.len() < total {
                let _ = fs.preallocate_sparse(&file, total);
            }
        }

        Ok(Self {
            temp_path,
            file: Mutex::new(Some(Arc::new(file))),
            fs,
            backpressure,
            flush_buffer_size: flush_buffer_size.max(64 * 1024),
        })
    }

    pub fn flush_buffer_size(&self) -> usize {
        self.flush_buffer_size
    }

    pub fn temp_path(&self) -> &Path {
        &self.temp_path
    }

    pub async fn write_at(&self, offset: u64, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let permit = self.backpressure.acquire(data.len()).await?;
        let file = {
            let guard = self.file.lock().await;
            guard
                .as_ref()
                .cloned()
                .ok_or_else(|| CoreError::Internal("file writer already finalized".to_string()))?
        };
        let fs = Arc::clone(&self.fs);
        let payload = data.to_vec();

        let res = tokio::task::spawn_blocking(move || fs.write_all_at(&file, offset, &payload))
            .await
            .map_err(|e| CoreError::Internal(format!("write_at join error: {e}")))?;
        drop(permit);
        res
    }

    pub async fn read_exact_at(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let file = {
            let guard = self.file.lock().await;
            guard
                .as_ref()
                .cloned()
                .ok_or_else(|| CoreError::Internal("file writer already finalized".to_string()))?
        };
        let fs = Arc::clone(&self.fs);
        tokio::task::spawn_blocking(move || {
            let mut buf = vec![0u8; len];
            fs.read_exact_at(&file, offset, &mut buf)?;
            Ok(buf)
        })
        .await
        .map_err(|e| CoreError::Internal(format!("read_exact_at join error: {e}")))?
    }

    pub async fn flush_all(&self) -> Result<()> {
        let file = {
            let guard = self.file.lock().await;
            guard.as_ref().cloned()
        };
        if let Some(f) = file {
            tokio::task::spawn_blocking(move || f.sync_data())
                .await
                .map_err(|e| CoreError::Internal(format!("flush join error: {e}")))??;
        }
        Ok(())
    }

    pub async fn finalize(&self, final_path: &Path) -> Result<()> {
        let file = {
            let mut guard = self.file.lock().await;
            guard.take()
        };
        if let Some(f) = file {
            tokio::task::spawn_blocking(move || {
                f.sync_all()?;
                drop(f);
                Ok::<(), std::io::Error>(())
            })
            .await
            .map_err(|e| CoreError::Internal(format!("finalize sync join error: {e}")))??;
        }

        if let Some(parent) = final_path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }
        if tokio::fs::try_exists(final_path).await? {
            tokio::fs::remove_file(final_path).await?;
        }
        tokio::fs::rename(&self.temp_path, final_path).await?;
        Ok(())
    }
}
