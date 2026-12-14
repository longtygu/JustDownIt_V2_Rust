use std::collections::HashSet;
use std::sync::Arc;

use chrono::{Datelike, Local, NaiveTime};
use parking_lot::Mutex;
use tokio::sync::broadcast;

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

    let bit = 1i32 << (weekday_sun0 % 7);
    if (queue.days_mask & bit) == 0 {
        return false;
    }

    let start = queue
        .start_time
        .as_deref()
        .and_then(|s| NaiveTime::parse_from_str(s.trim(), "%H:%M").ok());
    let stop = queue
        .stop_time
        .as_deref()
        .and_then(|s| NaiveTime::parse_from_str(s.trim(), "%H:%M").ok());

    match (start, stop) {
        (Some(s), Some(e)) => {
            if s <= e {
                now_time >= s && now_time < e
            } else {
                // Overnight window wrapping past midnight (e.g. 22:00 -> 06:00).
                now_time >= s || now_time < e
            }
        }
        (Some(s), None) => now_time >= s,
        (None, Some(e)) => now_time < e,
        (None, None) => true,
    }
}

pub struct QueueManager {
    queue_repo: Arc<dyn QueueRepository>,
    download_repo: Arc<dyn DownloadRepository>,
    engine: Arc<DownloadEngine>,
    completed_tx: broadcast::Sender<QueueCompletedEvent>,
    notified_completed: Mutex<HashSet<String>>,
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
        let queues = self.queue_repo.get_all().await?;
        let downloads = self.download_repo.get_all().await?;
        let now_local = Local::now();
        let now_time = now_local.time();
        let weekday_sun0 = now_local.weekday().num_days_from_sunday();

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
                    for d in queue_items
                        .iter()
                        .filter(|d| d.status == DownloadStatus::Downloading)
                    {
                        let _ = self.engine.pause(&d.id).await;
                    }
                }
                continue;
            }

            let max_conc = queue.max_concurrent.max(1) as usize;
            let slots = max_conc.saturating_sub(active_count);
            for d in queued_items.iter().take(slots) {
                let _ = self.engine.start(&d.id).await;
            }

            let has_completed = queue_items
                .iter()
                .any(|d| d.status == DownloadStatus::Completed);
            let all_finished = !queue_items.is_empty()
                && active_count == 0
                && queued_items.is_empty()
                && has_completed;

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
