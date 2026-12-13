use std::collections::HashMap;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

struct Bucket {
    rate_bps: u64,
    tokens: f64,
    capacity: f64,
    last_refill: Instant,
}

impl Bucket {
    fn new(rate_bps: u64) -> Self {
        let cap = (rate_bps as f64 / 4.0).clamp(16_384.0, 262_144.0);
        Self {
            rate_bps,
            tokens: cap.min(65_536.0),
            capacity: cap,
            last_refill: Instant::now(),
        }
    }

    fn consume_or_wait(&mut self, bytes: usize) -> Option<Duration> {
        if self.rate_bps == 0 {
            return None;
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_refill).as_secs_f64();
        self.last_refill = now;
        self.tokens = (self.tokens + elapsed * self.rate_bps as f64).min(self.capacity);

        let needed = bytes as f64;
        if self.tokens >= needed {
            self.tokens -= needed;
            None
        } else {
            let deficit = needed - self.tokens;
            self.tokens = 0.0;
            let wait_secs = deficit / self.rate_bps as f64;
            Some(Duration::from_secs_f64(wait_secs.min(2.0)))
        }
    }
}

pub struct TokenBucketBandwidthLimiter {
    global: Mutex<Bucket>,
    per_download: Mutex<HashMap<String, Bucket>>,
}

impl TokenBucketBandwidthLimiter {
    pub fn new(global_limit_bps: u64) -> Self {
        Self {
            global: Mutex::new(Bucket::new(global_limit_bps)),
            per_download: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_global_limit(&self, bps: u64) {
        let mut g = self.global.lock();
        *g = Bucket::new(bps);
    }

    pub fn set_download_limit(&self, download_id: &str, bps: u64) {
        let mut map = self.per_download.lock();
        if bps == 0 {
            map.remove(download_id);
        } else {
            map.insert(download_id.to_string(), Bucket::new(bps));
        }
    }

    pub async fn throttle(&self, download_id: &str, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let global_wait = self.global.lock().consume_or_wait(bytes);
        if let Some(d) = global_wait {
            tokio::time::sleep(d).await;
        }
        let per_wait = self
            .per_download
            .lock()
            .get_mut(download_id)
            .and_then(|b| b.consume_or_wait(bytes));
        if let Some(d) = per_wait {
            tokio::time::sleep(d).await;
        }
    }
}
