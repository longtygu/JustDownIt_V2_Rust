use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::RwLock;
use tokio::sync::Semaphore;

use crate::engine::backpressure::DiskBackpressureController;
use crate::engine::segment_coordinator::SegmentCoordinator;
use crate::traits::PlatformFs;
use crate::{CoreError, Result};

const MAX_CONCURRENT_FILE_IO_OPS: usize = 16;

/// Lock-free positional Zero-Merge file writer using `pread`/`pwrite` (Unix) and
/// `seek_read`/`seek_write` (Windows) over a shared `Arc<File>` guarded by a fast `RwLock`
/// (only write-locked once on `finalize`), bounded by `DiskBackpressureController` + a per-file
/// I/O concurrency semaphore so heavy multi-GB downloads never flood Tokio's blocking pool.
pub struct ZeroMergeFileWriter {
    temp_path: PathBuf,
    file: RwLock<Option<Arc<File>>>,
    fs: Arc<dyn PlatformFs>,
    backpressure: Arc<DiskBackpressureController>,
    io_semaphore: Arc<Semaphore>,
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
            file: RwLock::new(Some(Arc::new(file))),
            fs,
            backpressure,
            io_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_FILE_IO_OPS)),
            flush_buffer_size: flush_buffer_size.clamp(64 * 1024, 4 * 1024 * 1024),
        })
    }

    pub fn flush_buffer_size(&self) -> usize {
        self.flush_buffer_size
    }

    pub fn temp_path(&self) -> &Path {
        &self.temp_path
    }

    fn borrow_file(&self) -> Result<Arc<File>> {
        self.file
            .read()
            .as_ref()
            .cloned()
            .ok_or_else(|| CoreError::Internal("file writer already finalized".to_string()))
    }

    pub async fn write_at(&self, offset: u64, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let payload = data.to_vec();
        let _ = self.write_owned_buf_at(offset, payload).await?;
        Ok(())
    }

    /// Writes `buf` at `offset` while honoring RAM backpressure and bounded I/O concurrency,
    /// returning the cleared `Vec<u8>` so ping-pong double buffers reuse their heap allocation
    /// with zero per-flush allocations.
    pub async fn write_owned_buf_at(&self, offset: u64, mut buf: Vec<u8>) -> Result<Vec<u8>> {
        if buf.is_empty() {
            return Ok(buf);
        }
        let len = buf.len();
        let bp_permit = self.backpressure.acquire(len).await?;
        let io_permit = Arc::clone(&self.io_semaphore)
            .acquire_owned()
            .await
            .map_err(|_| CoreError::Canceled)?;
        let file = self.borrow_file()?;
        let fs = Arc::clone(&self.fs);

        let res = tokio::task::spawn_blocking(move || {
            let write_res = fs.write_all_at(&file, offset, &buf);
            buf.clear();
            write_res.map(|()| buf)
        })
        .await
        .map_err(|e| CoreError::Internal(format!("write_owned_buf_at join error: {e}")))?;

        drop(io_permit);
        drop(bp_permit);
        res
    }

    pub async fn read_exact_at(&self, offset: u64, len: usize) -> Result<Vec<u8>> {
        let io_permit = Arc::clone(&self.io_semaphore)
            .acquire_owned()
            .await
            .map_err(|_| CoreError::Canceled)?;
        let file = self.borrow_file()?;
        let fs = Arc::clone(&self.fs);
        let res = tokio::task::spawn_blocking(move || {
            let mut buf = vec![0u8; len];
            fs.read_exact_at(&file, offset, &mut buf)?;
            Ok(buf)
        })
        .await
        .map_err(|e| CoreError::Internal(format!("read_exact_at join error: {e}")))?;
        drop(io_permit);
        res
    }

    /// Creates a per-worker ping-pong double-buffered writer that overlaps background disk writes
    /// with network socket reads while reusing a fixed pair of heap buffers.
    pub fn create_buffered_writer(
        self: &Arc<Self>,
        flush_threshold_bytes: usize,
    ) -> ChunkBufferedWriter {
        let threshold = flush_threshold_bytes.clamp(64 * 1024, 4 * 1024 * 1024);
        ChunkBufferedWriter {
            writer: Arc::clone(self),
            flush_threshold: threshold,
            active_buf: Vec::with_capacity(threshold),
            spare_buf: Some(Vec::with_capacity(threshold)),
            buffer_start_offset: None,
            pending_flush: None,
        }
    }

    pub async fn flush_all(&self) -> Result<()> {
        let file = self.file.read().as_ref().cloned();
        if let Some(f) = file {
            tokio::task::spawn_blocking(move || f.sync_data())
                .await
                .map_err(|e| CoreError::Internal(format!("flush join error: {e}")))??;
        }
        Ok(())
    }

    pub async fn finalize(&self, final_path: &Path) -> Result<()> {
        // Wait for all in-flight positional I/O operations to finish before taking the file handle.
        let _drain = self
            .io_semaphore
            .acquire_many(MAX_CONCURRENT_FILE_IO_OPS as u32)
            .await;

        let file = self.file.write().take();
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

type PendingFlushHandle = tokio::task::JoinHandle<Result<(Vec<u8>, u64)>>;

/// Ping-pong double-buffered writer per download worker: while Buffer B flushes asynchronously
/// to disk via positional I/O, the worker immediately resumes reading from the TCP socket into
/// Buffer A with zero heap allocations per flush.
pub struct ChunkBufferedWriter {
    writer: Arc<ZeroMergeFileWriter>,
    flush_threshold: usize,
    active_buf: Vec<u8>,
    spare_buf: Option<Vec<u8>>,
    buffer_start_offset: Option<u64>,
    pending_flush: Option<PendingFlushHandle>,
}

impl ChunkBufferedWriter {
    pub async fn append(
        &mut self,
        mut file_offset: u64,
        mut data: &[u8],
        coordinator: &SegmentCoordinator,
        chunk_index: i32,
    ) -> Result<()> {
        while !data.is_empty() {
            if !self.active_buf.is_empty() {
                let expected_next = self
                    .buffer_start_offset
                    .map(|start| start + self.active_buf.len() as u64);
                if expected_next != Some(file_offset) {
                    self.dispatch_active(coordinator, chunk_index).await?;
                }
            }

            if self.active_buf.is_empty() {
                self.buffer_start_offset = Some(file_offset);
            }

            let space_left = self.flush_threshold.saturating_sub(self.active_buf.len());
            let to_copy = space_left.min(data.len());
            self.active_buf.extend_from_slice(&data[..to_copy]);
            data = &data[to_copy..];
            file_offset += to_copy as u64;

            if self.active_buf.len() >= self.flush_threshold {
                self.dispatch_active(coordinator, chunk_index).await?;
            }
        }
        Ok(())
    }

    async fn await_pending(
        &mut self,
        coordinator: &SegmentCoordinator,
        chunk_index: i32,
    ) -> Result<()> {
        if let Some(handle) = self.pending_flush.take() {
            let (reclaimed, committed_end) = handle.await.map_err(|e| {
                CoreError::Internal(format!("buffered flush task join error: {e}"))
            })??;
            self.spare_buf = Some(reclaimed);
            coordinator.report_progress(chunk_index, committed_end as i64);
        }
        Ok(())
    }

    async fn dispatch_active(
        &mut self,
        coordinator: &SegmentCoordinator,
        chunk_index: i32,
    ) -> Result<()> {
        if self.active_buf.is_empty() {
            return Ok(());
        }
        self.await_pending(coordinator, chunk_index).await?;

        let start_offset = self.buffer_start_offset.take().unwrap_or(0);
        let len = self.active_buf.len() as u64;
        let next_active = self
            .spare_buf
            .take()
            .unwrap_or_else(|| Vec::with_capacity(self.flush_threshold));
        let flushing = std::mem::replace(&mut self.active_buf, next_active);
        let writer = Arc::clone(&self.writer);

        self.pending_flush = Some(tokio::spawn(async move {
            let reclaimed = writer.write_owned_buf_at(start_offset, flushing).await?;
            Ok((reclaimed, start_offset + len))
        }));
        Ok(())
    }

    /// Awaits any in-flight background flush and writes all remaining buffered bytes to disk,
    /// advancing `coordinator`'s durable offset so Pause/Retry/Cancel loses zero bytes.
    pub async fn flush(
        &mut self,
        coordinator: &SegmentCoordinator,
        chunk_index: i32,
    ) -> Result<()> {
        self.await_pending(coordinator, chunk_index).await?;
        if self.active_buf.is_empty() {
            return Ok(());
        }
        let start_offset = self.buffer_start_offset.take().unwrap_or(0);
        let len = self.active_buf.len() as u64;
        let flushing = std::mem::take(&mut self.active_buf);
        let reclaimed = self
            .writer
            .write_owned_buf_at(start_offset, flushing)
            .await?;
        self.active_buf = reclaimed;
        coordinator.report_progress(chunk_index, (start_offset + len) as i64);
        Ok(())
    }
}
