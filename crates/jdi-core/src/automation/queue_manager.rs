use std::collections::HashSet;
use std::sync::Arc;

use chrono::{Datelike, Local, NaiveTime};
use parking_lot::Mutex;
use tokio::sync::{broadcast, Mutex as AsyncMutex};

use crate::engine::download_engine::DownloadEngine;
use crate::models::{DownloadQueue, DownloadStatus, PostCompletionAction};
use crate::traits::{DownloadRepository, QueueRepository};
use crate::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueCompletedEvent {
    pub queue_id: String,
    pub queue_name: String,
    pub post_action: PostCompletionAction,
}

pub fn is_within_schedule_window(
    queue: &DownloadQueue,
    now_time: NaiveTime,
    weekday_sun0: u32,
) -> bool {
    if !queue.schedule_enabled {
        return true;
    }

    let start = queue
        .start_time
        .as_deref()
        .and_then(|s| NaiveTime::parse_from_str(s.trim(), "%H:%M").ok());
    let stop = queue
        .stop_time
        .as_deref()
        .and_then(|s| NaiveTime::parse_from_str(s.trim(), "%H:%M").ok());

    let day_enabled = |day_sun0: u32| -> bool {
        let bit = 1i32 << (day_sun0 % 7);
        (queue.days_mask & bit) != 0
    };

    match (start, stop) {
        (Some(s), Some(e)) => {
            if s <= e {
                day_enabled(weekday_sun0) && now_time >= s && now_time < e
            } else {
                // Overnight window wrapping past midnight (e.g. 22:00 -> 06:00):
                // [start..24:00) belongs to today's weekday; [00:00..stop) belongs to yesterday's.
                let prev_day = (weekday_sun0 + 6) % 7;
                (day_enabled(weekday_sun0) && now_time >= s)
                    || (day_enabled(prev_day) && now_time < e)
            }
        }
        (Some(s), None) => day_enabled(weekday_sun0) && now_time >= s,
        (None, Some(e)) => day_enabled(weekday_sun0) && now_time < e,
        (None, None) => day_enabled(weekday_sun0),
    }
}

pub struct QueueManager {
    queue_repo: Arc<dyn QueueRepository>,
    download_repo: Arc<dyn DownloadRepository>,
    engine: Arc<DownloadEngine>,
    completed_tx: broadcast::Sender<QueueCompletedEvent>,
    notified_completed: Mutex<HashSet<String>>,
    dispatch_lock: AsyncMutex<()>,
}

impl QueueManager {
    pub fn new(
        queue_repo: Arc<dyn QueueRepository>,
        download_repo: Arc<dyn DownloadRepository>,
        engine: Arc<DownloadEngine>,
    ) -> Self {
        let (completed_tx, _) = broadcast::channel(32);
        Self {
            queue_repo,
            download_repo,
            engine,
            completed_tx,
            notified_completed: Mutex::new(HashSet::new()),
            dispatch_lock: AsyncMutex::new(()),
        }
    }

    pub fn subscribe_queue_completed(&self) -> broadcast::Receiver<QueueCompletedEvent> {
        self.completed_tx.subscribe()
    }

    pub async fn get_queues(&self) -> Result<Vec<DownloadQueue>> {
        self.queue_repo.get_all().await
    }

    pub async fn save_queue(&self, queue: &DownloadQueue) -> Result<()> {
        self.queue_repo.upsert(queue).await
    }

    pub async fn delete_queue(&self, queue_id: &str) -> Result<()> {
        self.queue_repo.delete(queue_id).await
    }

    pub async fn dispatch_pending(&self) -> Result<()> {
        let _guard = self.dispatch_lock.lock().await;

        let queues = self.queue_repo.get_all().await?;
        let downloads = self.download_repo.get_all_summaries().await?;
        let now_local = Local::now();
        let now_time = now_local.time();
        let weekday_sun0 = now_local.weekday().num_days_from_sunday();
        let global_cap = self.engine.max_concurrent_downloads().max(1);
        let mut total_active = downloads
            .iter()
            .filter(|d| {
                matches!(
                    d.status,
                    DownloadStatus::Probing
                        | DownloadStatus::Downloading
                        | DownloadStatus::Verifying
                        | DownloadStatus::PostProcessing
                )
            })
            .count();

        for queue in queues {
            let in_window = is_within_schedule_window(&queue, now_time, weekday_sun0);
            let queue_items: Vec<_> = downloads
                .iter()
                .filter(|d| d.queue_id == queue.id)
                .collect();

            let active_count = queue_items
                .iter()
                .filter(|d| {
                    matches!(
                        d.status,
                        DownloadStatus::Probing
                            | DownloadStatus::Downloading
                            | DownloadStatus::Verifying
                            | DownloadStatus::PostProcessing
                    )
                })
                .count();

            let queued_items: Vec<_> = queue_items
                .iter()
                .filter(|d| d.status == DownloadStatus::Queued)
                .collect();

            if !in_window {
                // Pause active scheduled downloads outside their configured time window.
                if queue.schedule_enabled {
                    for d in queue_items.iter().filter(|d| {
                        matches!(
                            d.status,
                            DownloadStatus::Probing
                                | DownloadStatus::Downloading
                                | DownloadStatus::Seeding
                        )
                    }) {
                        let _ = self.engine.pause(&d.id).await;
                    }
                }
                continue;
            }

            let queue_cap = queue.max_concurrent.max(1) as usize;
            let queue_slots = queue_cap.saturating_sub(active_count);
            let global_slots = global_cap.saturating_sub(total_active);
            let slots = queue_slots.min(global_slots);
            for d in queued_items.iter().take(slots) {
                if self.engine.start(&d.id).await.is_ok() {
                    total_active += 1;
                }
            }

            let has_completed = queue_items
                .iter()
                .any(|d| d.status == DownloadStatus::Completed);
            let has_unfinished = queue_items.iter().any(|d| {
                !matches!(
                    d.status,
                    DownloadStatus::Completed | DownloadStatus::Canceled
                )
            });
            let all_finished = !queue_items.is_empty() && has_completed && !has_unfinished;

            if all_finished && queue.post_action != PostCompletionAction::None {
                let mut notified = self.notified_completed.lock();
                if notified.insert(queue.id.clone()) {
                    let _ = self.completed_tx.send(QueueCompletedEvent {
                        queue_id: queue.id.clone(),
                        queue_name: queue.name.clone(),
                        post_action: queue.post_action,
                    });
                }
            } else if !all_finished {
                self.notified_completed.lock().remove(&queue.id);
            }
        }

        Ok(())
    }
}
