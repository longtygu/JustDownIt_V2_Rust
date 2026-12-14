use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::automation::queue_manager::QueueManager;
use crate::traits::DownloadRepository;

const MAINTENANCE_INTERVAL: Duration = Duration::from_secs(30 * 60);

pub struct SchedulerService {
    queue_manager: Arc<QueueManager>,
    download_repo: Arc<dyn DownloadRepository>,
    poll_interval: Duration,
    running: Arc<AtomicBool>,
    wake_notify: Arc<Notify>,
    handle: Mutex<Option<JoinHandle<()>>>,
}

impl SchedulerService {
    pub fn new(
        queue_manager: Arc<QueueManager>,
        download_repo: Arc<dyn DownloadRepository>,
        poll_interval: Duration,
    ) -> Self {
        Self {
            queue_manager,
            download_repo,
            poll_interval: poll_interval.max(Duration::from_millis(25)),
            running: Arc::new(AtomicBool::new(false)),
            wake_notify: Arc::new(Notify::new()),
            handle: Mutex::new(None),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn trigger_immediate_dispatch(&self) {
        self.wake_notify.notify_one();
    }

    pub fn start(&self) {
        let mut guard = self.handle.lock();
        if self.running.swap(true, Ordering::AcqRel) {
            return;
        }

        let qm = Arc::clone(&self.queue_manager);
        let repo = Arc::clone(&self.download_repo);
        let running = Arc::clone(&self.running);
        let wake = Arc::clone(&self.wake_notify);
        let interval = self.poll_interval;

        *guard = Some(tokio::spawn(async move {
            let mut last_maintenance = Instant::now();
            while running.load(Ordering::Acquire) {
                let _ = qm.dispatch_pending().await;

                if !running.load(Ordering::Acquire) {
                    break;
                }

                if last_maintenance.elapsed() >= MAINTENANCE_INTERVAL {
                    let _ = repo.prune_old_logs(200).await;
                    let _ = repo.checkpoint_wal().await;
                    last_maintenance = Instant::now();
                }

                if !running.load(Ordering::Acquire) {
                    break;
                }

                tokio::select! {
                    _ = wake.notified() => {}
                    _ = tokio::time::sleep(interval) => {}
                }
            }
        }));
    }

    pub async fn stop(&self) {
        self.running.store(false, Ordering::Release);
        // `notify_one()` stores a permit if the loop is not yet awaiting `notified()`,
        // guaranteeing zero missed-wakeup delays on shutdown.
        self.wake_notify.notify_one();
        let h = self.handle.lock().take();
        if let Some(handle) = h {
            let _ = handle.await;
        }
    }
}

impl Drop for SchedulerService {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Release);
        self.wake_notify.notify_one();
        if let Some(handle) = self.handle.lock().take() {
            handle.abort();
        }
    }
}
