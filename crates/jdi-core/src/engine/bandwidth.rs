use std::collections::HashMap;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

struct Pacer {
    rate_bps: u64,
    next_available: Instant,
    max_burst: Duration,
}

impl Pacer {
    fn new(rate_bps: u64) -> Self {
        Self {
            rate_bps,
            next_available: Instant::now(),
            max_burst: Duration::from_millis(125),
        }
    }

    /// Reserves a serialized time slot for `bytes` under the lock so `N` concurrent workers
    /// cannot bypass the configured rate limit in parallel.
    fn reserve_wait(&mut self, bytes: usize) -> Option<Duration> {
        if self.rate_bps == 0 || bytes == 0 {
            return None;
        }
        let now = Instant::now();
        let earliest = now.checked_sub(self.max_burst).unwrap_or(now);
        if self.next_available < earliest {
            self.next_available = earliest;
        }

        let cost = Duration::from_secs_f64((bytes as f64) / (self.rate_bps as f64));
        let target = self.next_available + cost;
        self.next_available = target;

        target.checked_duration_since(now)
    }
}

pub struct TokenBucketBandwidthLimiter {
    global: Mutex<Pacer>,
    per_download: Mutex<HashMap<String, Pacer>>,
}

impl TokenBucketBandwidthLimiter {
    pub fn new(global_limit_bps: u64) -> Self {
        Self {
            global: Mutex::new(Pacer::new(global_limit_bps)),
            per_download: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_global_limit(&self, bps: u64) {
        let mut p = self.global.lock();
        p.rate_bps = bps;
        if bps == 0 {
            p.next_available = Instant::now();
        } else {
            let max_ahead = Instant::now() + Duration::from_secs(2);
            if p.next_available > max_ahead {
                p.next_available = max_ahead;
            }
        }
    }

    pub fn set_download_limit(&self, download_id: &str, bps: u64) {
        let mut map = self.per_download.lock();
        if bps == 0 {
            map.remove(download_id);
        } else {
            map.insert(download_id.to_string(), Pacer::new(bps));
        }
    }

    pub fn remove_download_limit(&self, download_id: &str) {
        self.per_download.lock().remove(download_id);
    }

    pub async fn throttle(&self, download_id: &str, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let global_wait = self.global.lock().reserve_wait(bytes);
        let per_wait = self
            .per_download
            .lock()
            .get_mut(download_id)
            .and_then(|p| p.reserve_wait(bytes));
        let wait = match (global_wait, per_wait) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if let Some(d) = wait {
            tokio::time::sleep(d).await;
        }
    }
}
