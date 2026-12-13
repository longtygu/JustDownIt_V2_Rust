use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;

use chrono::Utc;
use parking_lot::Mutex;

use crate::models::{ChunkSnapshot, ChunkState, DownloadChunk};

pub const MIN_STEAL_THRESHOLD: i64 = 524_288; // 512 KiB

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
    current_offset: i64,
    state: ChunkState,
    worker_id: Option<usize>,
    updated_at: chrono::DateTime<Utc>,
}

pub struct SegmentCoordinator {
    inner: Mutex<Vec<SegmentRecord>>,
    work_steal_count: AtomicU64,
}

impl SegmentCoordinator {
    pub fn new(initial_chunks: Vec<DownloadChunk>) -> Self {
        let records = initial_chunks
            .into_iter()
            .map(|c| SegmentRecord {
                download_id: c.download_id,
                chunk_index: c.chunk_index,
                start_offset: c.start_offset,
                end_offset: Arc::new(AtomicI64::new(c.end_offset)),
                current_offset: c.current_offset,
                state: if c.state == ChunkState::Active {
                    ChunkState::Pending
                } else {
                    c.state
                },
                worker_id: None,
                updated_at: c.updated_at,
            })
            .collect();

        Self {
            inner: Mutex::new(records),
            work_steal_count: AtomicU64::new(0),
        }
    }

    pub fn try_acquire_next(&self, worker_id: usize) -> Option<SegmentLease> {
        let mut records = self.inner.lock();
        for rec in records.iter_mut() {
            if matches!(rec.state, ChunkState::Pending | ChunkState::Failed)
                && rec.current_offset <= rec.end_offset.load(Ordering::Acquire)
            {
                rec.state = ChunkState::Active;
                rec.worker_id = Some(worker_id);
                rec.updated_at = Utc::now();
                return Some(SegmentLease {
                    chunk_index: rec.chunk_index,
                    start_offset: rec.start_offset,
                    current_offset: rec.current_offset,
                    end_offset: Arc::clone(&rec.end_offset),
                });
            }
        }
        None
    }

    pub fn try_steal_work(&self, worker_id: usize) -> Option<SegmentLease> {
        let mut records = self.inner.lock();

        let mut victim_pos: Option<usize> = None;
        let mut max_remaining: i64 = 0;

        for (idx, rec) in records.iter().enumerate() {
            if rec.state != ChunkState::Active {
                continue;
            }
            let end = rec.end_offset.load(Ordering::Acquire);
            let remaining = end - rec.current_offset + 1;
            if remaining > max_remaining {
                max_remaining = remaining;
                victim_pos = Some(idx);
            }
        }

        if max_remaining <= MIN_STEAL_THRESHOLD {
            return None;
        }

        let pos = victim_pos?;
        let next_chunk_index = records
            .iter()
            .map(|r| r.chunk_index)
            .max()
            .unwrap_or(-1)
            + 1;

        let (download_id, new_start, old_end) = {
            let victim = &mut records[pos];
            let old_end = victim.end_offset.load(Ordering::Acquire);
            let remaining = old_end - victim.current_offset + 1;
            if remaining <= MIN_STEAL_THRESHOLD {
                return None;
            }
            let mid = victim.current_offset + (remaining / 2) - 1;
            if mid < victim.current_offset || mid >= old_end {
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

    pub fn report_progress(&self, chunk_index: i32, new_current_offset: i64) {
        let mut records = self.inner.lock();
        if let Some(rec) = records.iter_mut().find(|r| r.chunk_index == chunk_index) {
            if new_current_offset > rec.current_offset {
                rec.current_offset = new_current_offset;
                rec.updated_at = Utc::now();
            }
        }
    }

    pub fn mark_completed(&self, chunk_index: i32) {
        let mut records = self.inner.lock();
        if let Some(rec) = records.iter_mut().find(|r| r.chunk_index == chunk_index) {
            let end = rec.end_offset.load(Ordering::Acquire);
            rec.current_offset = end + 1;
            rec.state = ChunkState::Completed;
            rec.worker_id = None;
            rec.updated_at = Utc::now();
        }
    }

    pub fn release_to_pending(&self, chunk_index: i32) {
        let mut records = self.inner.lock();
        if let Some(rec) = records.iter_mut().find(|r| r.chunk_index == chunk_index) {
            if rec.state == ChunkState::Active {
                rec.state = ChunkState::Pending;
                rec.worker_id = None;
                rec.updated_at = Utc::now();
            }
        }
    }

    pub fn mark_failed(&self, chunk_index: i32) {
        let mut records = self.inner.lock();
        if let Some(rec) = records.iter_mut().find(|r| r.chunk_index == chunk_index) {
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
            .map(|r| (r.current_offset - r.start_offset).max(0))
            .sum()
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
