use std::collections::HashMap;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

const CAP_TTL: Duration = Duration::from_secs(600); // 10 minutes

struct HostCap {
    max_connections: usize,
    learned_at: Instant,
}

#[derive(Default)]
pub struct HostCapTracker {
    caps: Mutex<HashMap<String, HostCap>>,
}

impl HostCapTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn effective_cap(&self, host: &str, requested: usize) -> usize {
        let key = host.to_ascii_lowercase();
        let mut map = self.caps.lock();
        if let Some(entry) = map.get(&key) {
            if entry.learned_at.elapsed() < CAP_TTL {
                return requested.min(entry.max_connections).max(1);
            }
            map.remove(&key);
        }
        requested.max(1)
    }

    pub fn record_rate_limit(&self, host: &str, current_active: usize) -> usize {
        let key = host.to_ascii_lowercase();
        let new_cap = current_active.saturating_sub(1).max(1);
        self.lock_host_ceiling(&key, new_cap)
    }

    /// Locks the host's concurrency ceiling (clamped to `1..=48`) for 10 minutes when
    /// an excess worker yields on `403`/`429`/`503`/socket reset while healthy workers stream.
    pub fn lock_host_ceiling(&self, host: &str, ceiling: usize) -> usize {
        let key = host.trim().to_ascii_lowercase();
        if key.is_empty() {
            return ceiling.clamp(1, 48);
        }
        let clamped = ceiling.clamp(1, 48);
        let mut map = self.caps.lock();
        let final_cap = match map.get(&key) {
            Some(existing) if existing.learned_at.elapsed() < CAP_TTL => {
                existing.max_connections.min(clamped).max(1)
            }
            _ => clamped,
        };
        map.insert(
            key,
            HostCap {
                max_connections: final_cap,
                learned_at: Instant::now(),
            },
        );
        final_cap
    }
}
