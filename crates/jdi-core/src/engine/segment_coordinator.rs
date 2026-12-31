use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;

use chrono::Utc;
use parking_lot::Mutex;

use crate::models::{ChunkSnapshot, ChunkState, DownloadChunk};

pub const MIN_STEAL_THRESHOLD: i64 = 524_288; // 512 KiB
pub const MIN_SEQUENTIAL_CHUNK_BYTES: i64 = 4 * 1024 * 1024; // 4 MiB
pub const MAX_SEQUENTIAL_CHUNK_BYTES: i64 = 16 * 1024 * 1024; // 16 MiB

#[derive(Debug, Clone)]
pub struct SegmentLease {
    pub chunk_index: i32,
    pub start_offset: i64,
    pub current_offset: i64,
    end_offset: Arc<AtomicI64>,
}

impl SegmentLease {
    pub fn end_offset(&self) -> i64 {
        self.end_offset.load(Ordering::Acquire)
    }
}

struct SegmentRecord {
    download_id: String,
    chunk_index: i32,
    start_offset: i64,
    end_offset: Arc<AtomicI64>,
    /// Bytes durably flushed to disk (safe for SQLite checkpoint & resume).
    current_offset: i64,
    /// Bytes already claimed from the network stream into RAM double buffers.
    buffered_offset: i64,
    state: ChunkState,
    worker_id: Option<usize>,
    updated_at: chrono::DateTime<Utc>,
}

pub struct SegmentCoordinator {
    inner: Mutex<Vec<SegmentRecord>>,
    work_steal_count: AtomicU64,
    sequential_mode: AtomicBool,
}

impl SegmentCoordinator {
    pub fn new(initial_chunks: Vec<DownloadChunk>) -> Self {
        let records = initial_chunks
            .into_iter()
            .map(|c| {
                let mut state = if c.state == ChunkState::Active {
                    ChunkState::Pending
                } else {
                    c.state
                };
                if c.end_offset >= 0 && c.current_offset > c.end_offset {
                    state = ChunkState::Completed;
                }
                SegmentRecord {
                    download_id: c.download_id,
                    chunk_index: c.chunk_index,
                    start_offset: c.start_offset,
                    end_offset: Arc::new(AtomicI64::new(c.end_offset)),
                    current_offset: c.current_offset,
                    buffered_offset: c.current_offset,
                    state,
                    worker_id: None,
                    updated_at: c.updated_at,
                }
            })
            .collect();

        Self {
            inner: Mutex::new(records),
            work_steal_count: AtomicU64::new(0),
            sequential_mode: AtomicBool::new(false),
        }
    }

    pub fn set_sequential_mode(&self, enabled: bool) {
        self.sequential_mode.store(enabled, Ordering::Release);
    }

    pub fn sequential_mode(&self) -> bool {
        self.sequential_mode.load(Ordering::Acquire)
    }

    /// Creates initial byte-range chunks matching V1 `SegmentCoordinator.CreateInitialChunks`:
    /// - Non-range or unknown-size files: 1 chunk.
    /// - Sequential mode: ordered 4–16 MiB chunks from byte 0 forward for live preview/playback.
    /// - Normal mode: pre-split into `min(clamped_connections, max_useful)` equal parallel ranges.
    pub fn create_initial_chunks(
        download_id: &str,
        total_bytes: i64,
        connection_count: usize,
        supports_ranges: bool,
        sequential_mode: bool,
    ) -> Vec<DownloadChunk> {
        let clamped_connections = connection_count.clamp(1, 48);
        let now = Utc::now();

        if !supports_ranges || total_bytes <= 0 {
            return vec![DownloadChunk {
                download_id: download_id.to_string(),
                chunk_index: 0,
                start_offset: 0,
                end_offset: if total_bytes > 0 { total_bytes - 1 } else { -1 },
                current_offset: 0,
                state: ChunkState::Pending,
                updated_at: now,
            }];
        }

        if sequential_mode {
            let target_chunk_size = if total_bytes < MIN_SEQUENTIAL_CHUNK_BYTES * 2 {
                let div = clamped_connections.clamp(1, 4) as i64;
                (total_bytes / div).max(MIN_STEAL_THRESHOLD)
            } else if total_bytes <= 256 * 1024 * 1024 {
                MIN_SEQUENTIAL_CHUNK_BYTES
            } else {
                MAX_SEQUENTIAL_CHUNK_BYTES
            };

            let mut chunks = Vec::new();
            let mut seq_offset = 0i64;
            let mut index = 0i32;
            while seq_offset < total_bytes {
                let end = (total_bytes - 1).min(seq_offset + target_chunk_size - 1);
                chunks.push(DownloadChunk {
                    download_id: download_id.to_string(),
                    chunk_index: index,
                    start_offset: seq_offset,
                    end_offset: end,
                    current_offset: seq_offset,
                    state: ChunkState::Pending,
                    updated_at: now,
                });
                index += 1;
                seq_offset = end + 1;
            }
            return chunks;
        }

        let max_useful = (total_bytes / MIN_STEAL_THRESHOLD).max(1) as usize;
        let chunk_count = clamped_connections.min(max_useful).max(1);
        let base_size = total_bytes / (chunk_count as i64);
        let mut chunks = Vec::with_capacity(chunk_count);

        let mut offset = 0i64;
        for i in 0..chunk_count {
            let end = if i + 1 == chunk_count {
                total_bytes - 1
            } else {
                offset + base_size - 1
            };
            if offset <= end {
                chunks.push(DownloadChunk {
                    download_id: download_id.to_string(),
                    chunk_index: i as i32,
                    start_offset: offset,
                    end_offset: end,
                    current_offset: offset,
                    state: ChunkState::Pending,
                    updated_at: now,
                });
            }
            offset = end + 1;
        }

        chunks
    }

    pub fn try_acquire_next(&self, worker_id: usize) -> Option<SegmentLease> {
        let mut records = self.inner.lock();
        let sequential = self.sequential_mode.load(Ordering::Acquire);

        let candidate_idx = if sequential {
            records
                .iter()
                .enumerate()
                .filter(|(_, rec)| {
                    let end = rec.end_offset.load(Ordering::Acquire);
                    matches!(rec.state, ChunkState::Pending | ChunkState::Failed)
                        && (end < 0 || rec.current_offset <= end)
                })
                .min_by_key(|(_, rec)| rec.start_offset)
                .map(|(i, _)| i)
        } else {
            records.iter().position(|rec| {
                let end = rec.end_offset.load(Ordering::Acquire);
                matches!(rec.state, ChunkState::Pending | ChunkState::Failed)
                    && (end < 0 || rec.current_offset <= end)
            })
        }?;

        let rec = &mut records[candidate_idx];
        rec.buffered_offset = rec.current_offset;
        rec.state = ChunkState::Active;
        rec.worker_id = Some(worker_id);
        rec.updated_at = Utc::now();
        Some(SegmentLease {
            chunk_index: rec.chunk_index,
            start_offset: rec.start_offset,
            current_offset: rec.current_offset,
            end_offset: Arc::clone(&rec.end_offset),
        })
    }

    pub fn try_steal_work(&self, worker_id: usize) -> Option<SegmentLease> {
        let mut records = self.inner.lock();
        let sequential = self.sequential_mode.load(Ordering::Acquire);

        let mut victim_pos: Option<usize> = None;
        let mut chosen_remaining: i64 = 0;

        if sequential {
            let mut best_start = i64::MAX;
            for (idx, rec) in records.iter().enumerate() {
                if rec.state != ChunkState::Active {
                    continue;
                }
                let end = rec.end_offset.load(Ordering::Acquire);
                if end < 0 {
                    continue;
                }
                let remaining = end - rec.buffered_offset + 1;
                if remaining > MIN_STEAL_THRESHOLD && rec.start_offset < best_start {
                    best_start = rec.start_offset;
                    chosen_remaining = remaining;
                    victim_pos = Some(idx);
                }
            }
        } else {
            for (idx, rec) in records.iter().enumerate() {
                if rec.state != ChunkState::Active {
                    continue;
                }
                let end = rec.end_offset.load(Ordering::Acquire);
                if end < 0 {
                    continue;
                }
                let remaining = end - rec.buffered_offset + 1;
                if remaining > chosen_remaining {
                    chosen_remaining = remaining;
                    victim_pos = Some(idx);
                }
            }
        }

        if chosen_remaining <= MIN_STEAL_THRESHOLD {
            return None;
        }

        let pos = victim_pos?;
        let next_chunk_index = records.iter().map(|r| r.chunk_index).max().unwrap_or(-1) + 1;

        let (download_id, new_start, old_end) = {
            let victim = &mut records[pos];
            let old_end = victim.end_offset.load(Ordering::Acquire);
            if old_end < 0 {
                return None;
            }
            let remaining = old_end - victim.buffered_offset + 1;
            if remaining <= MIN_STEAL_THRESHOLD {
                return None;
            }
            let mid = victim.buffered_offset + (remaining / 2) - 1;
            if mid < victim.buffered_offset || mid >= old_end {
                return None;
            }
            victim.end_offset.store(mid, Ordering::Release);
            victim.updated_at = Utc::now();
            (victim.download_id.clone(), mid + 1, old_end)
        };

        let end_atomic = Arc::new(AtomicI64::new(old_end));
        let now = Utc::now();
        records.push(SegmentRecord {
            download_id,
            chunk_index: next_chunk_index,
            start_offset: new_start,
            end_offset: Arc::clone(&end_atomic),
            current_offset: new_start,
            buffered_offset: new_start,
            state: ChunkState::Active,
            worker_id: Some(worker_id),
            updated_at: now,
        });

        self.work_steal_count.fetch_add(1, Ordering::Relaxed);

        Some(SegmentLease {
            chunk_index: next_chunk_index,
            start_offset: new_start,
            current_offset: new_start,
            end_offset: end_atomic,
        })
    }

    /// Atomically claims up to `bytes_read` bytes for an active segment under the coordinator lock,
    /// returning `(accepted_bytes, write_offset, reached_chunk_end)`. Because `try_steal_work` splits
    /// strictly past `buffered_offset`, claimed bytes can never overlap a stolen sibling segment.
    pub fn try_claim_bytes(
        &self,
        chunk_index: i32,
        bytes_read: usize,
    ) -> Option<(usize, u64, bool)> {
        if bytes_read == 0 {
            return None;
        }
        let mut records = self.inner.lock();
        let rec = records.iter_mut().find(|r| r.chunk_index == chunk_index)?;
        if rec.state != ChunkState::Active {
            return None;
        }
        let end = rec.end_offset.load(Ordering::Acquire);
        if end >= 0 {
            let remaining = end - rec.buffered_offset + 1;
            if remaining <= 0 {
                return None;
            }
            let accepted = (bytes_read as i64).min(remaining) as usize;
            let write_offset = rec.buffered_offset as u64;
            rec.buffered_offset += accepted as i64;
            let reached_end = rec.buffered_offset > end;
            Some((accepted, write_offset, reached_end))
        } else {
            let write_offset = rec.buffered_offset as u64;
            rec.buffered_offset += bytes_read as i64;
            Some((bytes_read, write_offset, false))
        }
    }

    pub fn current_range(&self, chunk_index: i32) -> Option<(i64, i64)> {
        let records = self.inner.lock();
        let rec = records.iter().find(|r| r.chunk_index == chunk_index)?;
        Some((rec.current_offset, rec.end_offset.load(Ordering::Acquire)))
    }

    pub fn report_progress(&self, chunk_index: i32, new_current_offset: i64) {
        let mut records = self.inner.lock();
        if let Some(rec) = records.iter_mut().find(|r| r.chunk_index == chunk_index) {
            if new_current_offset > rec.current_offset {
                rec.current_offset = new_current_offset;
                if rec.buffered_offset < rec.current_offset {
                    rec.buffered_offset = rec.current_offset;
                }
                rec.updated_at = Utc::now();
            }
        }
    }

    pub fn reset_unflushed(&self, chunk_index: i32) {
        let mut records = self.inner.lock();
        if let Some(rec) = records.iter_mut().find(|r| r.chunk_index == chunk_index) {
            rec.buffered_offset = rec.current_offset;
        }
    }

    pub fn mark_completed(&self, chunk_index: i32) {
        let mut records = self.inner.lock();
        if let Some(rec) = records.iter_mut().find(|r| r.chunk_index == chunk_index) {
            let end = rec.end_offset.load(Ordering::Acquire);
            if end >= 0 {
                rec.current_offset = end + 1;
            }
            rec.buffered_offset = rec.current_offset;
            rec.state = ChunkState::Completed;
            rec.worker_id = None;
            rec.updated_at = Utc::now();
        }
    }

    pub fn release_to_pending(&self, chunk_index: i32) {
        let mut records = self.inner.lock();
        if let Some(rec) = records.iter_mut().find(|r| r.chunk_index == chunk_index) {
            if rec.state == ChunkState::Active {
                rec.buffered_offset = rec.current_offset;
                rec.state = ChunkState::Pending;
                rec.worker_id = None;
                rec.updated_at = Utc::now();
            }
        }
    }

    pub fn requeue_active_as_pending(&self) {
        let mut records = self.inner.lock();
        let now = Utc::now();
        for rec in records.iter_mut() {
            if rec.state == ChunkState::Active {
                rec.buffered_offset = rec.current_offset;
                rec.state = ChunkState::Pending;
                rec.worker_id = None;
                rec.updated_at = now;
            }
        }
    }

    pub fn mark_failed(&self, chunk_index: i32) {
        let mut records = self.inner.lock();
        if let Some(rec) = records.iter_mut().find(|r| r.chunk_index == chunk_index) {
            rec.buffered_offset = rec.current_offset;
            rec.state = ChunkState::Failed;
            rec.worker_id = None;
            rec.updated_at = Utc::now();
        }
    }

    pub fn is_all_completed(&self) -> bool {
        let records = self.inner.lock();
        !records.is_empty() && records.iter().all(|r| r.state == ChunkState::Completed)
    }

    pub fn downloaded_bytes(&self) -> i64 {
        let records = self.inner.lock();
        records
            .iter()
            .map(|r| {
                let written = (r.current_offset - r.start_offset).max(0);
                let end = r.end_offset.load(Ordering::Acquire);
                if end >= 0 {
                    let max_len = (end - r.start_offset + 1).max(0);
                    written.min(max_len)
                } else {
                    written
                }
            })
            .sum()
    }

    pub fn contiguous_downloaded_prefix_bytes(&self) -> i64 {
        let records = self.inner.lock();
        if records.is_empty() {
            return 0;
        }
        let mut ordered: Vec<(i64, i64, i64)> = records
            .iter()
            .map(|r| {
                (
                    r.start_offset,
                    r.end_offset.load(Ordering::Acquire),
                    r.current_offset,
                )
            })
            .collect();
        ordered.sort_by_key(|(start, _, _)| *start);

        let mut contiguous = 0i64;
        for (start, end, current) in ordered {
            if start > contiguous {
                break;
            }
            let committed_end = if end >= 0 {
                current.min(end + 1)
            } else {
                current
            };
            if committed_end > contiguous {
                contiguous = committed_end;
            }
            if end >= 0 && committed_end <= end {
                break;
            }
        }
        contiguous
    }

    pub fn work_steal_count(&self) -> u64 {
        self.work_steal_count.load(Ordering::Relaxed)
    }

    pub fn snapshot(&self) -> Vec<DownloadChunk> {
        let records = self.inner.lock();
        records
            .iter()
            .map(|r| DownloadChunk {
                download_id: r.download_id.clone(),
                chunk_index: r.chunk_index,
                start_offset: r.start_offset,
                end_offset: r.end_offset.load(Ordering::Acquire),
                current_offset: r.current_offset,
                state: r.state,
                updated_at: r.updated_at,
            })
            .collect()
    }

    pub fn chunk_snapshots(&self) -> Vec<ChunkSnapshot> {
        let records = self.inner.lock();
        records
            .iter()
            .map(|r| ChunkSnapshot {
                chunk_index: r.chunk_index,
                start_offset: r.start_offset,
                end_offset: r.end_offset.load(Ordering::Acquire),
                current_offset: r.current_offset,
                state: r.state,
            })
            .collect()
    }
}
