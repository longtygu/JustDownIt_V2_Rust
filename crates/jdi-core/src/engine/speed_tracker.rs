use std::time::{Duration, Instant};

use parking_lot::Mutex;

const BUCKET_MS: u64 = 250;
const NUM_BUCKETS: usize = 12; // 12 x 250ms = 3.0s rolling window
const EXTERNAL_TELEMETRY_TTL: Duration = Duration::from_millis(3500);

struct ExternalTelemetry {
    speed_bps: f64,
    eta: Option<Duration>,
    updated_at: Instant,
}

struct SpeedWindowState {
    origin: Instant,
    last_slot: u64,
    buckets: [u64; NUM_BUCKETS],
    smoothed_bps: f64,
    external: Option<ExternalTelemetry>,
}

/// Sliding 3-second rolling-window throughput tracker (matching V1's live speed sampler).
/// Unlike cumulative `downloaded / total_elapsed`, throughput responds immediately to speed
/// surges and decays cleanly to `0 B/s` within 3 seconds when a transfer stalls.
pub struct SpeedTracker {
    state: Mutex<SpeedWindowState>,
}

impl Default for SpeedTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl SpeedTracker {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(SpeedWindowState {
                origin: Instant::now(),
                last_slot: 0,
                buckets: [0; NUM_BUCKETS],
                smoothed_bps: 0.0,
                external: None,
            }),
        }
    }

    fn advance_locked(st: &mut SpeedWindowState, now: Instant) -> u64 {
        let slot = (now.saturating_duration_since(st.origin).as_millis() as u64) / BUCKET_MS;
        if slot > st.last_slot {
            let diff = slot - st.last_slot;
            if diff >= NUM_BUCKETS as u64 {
                st.buckets = [0; NUM_BUCKETS];
            } else {
                for s in (st.last_slot + 1)..=slot {
                    st.buckets[(s as usize) % NUM_BUCKETS] = 0;
                }
            }
            st.last_slot = slot;
        }
        slot
    }

    pub fn record_bytes(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let now = Instant::now();
        let mut st = self.state.lock();
        let slot = Self::advance_locked(&mut st, now);
        st.buckets[(slot as usize) % NUM_BUCKETS] =
            st.buckets[(slot as usize) % NUM_BUCKETS].saturating_add(bytes as u64);
    }

    /// Sets live speed & ETA reported directly by external engines (`yt-dlp`, `librqbit`).
    pub fn set_external_telemetry(&self, speed_bps: f64, eta: Option<Duration>) {
        let mut st = self.state.lock();
        st.external = Some(ExternalTelemetry {
            speed_bps: if speed_bps.is_finite() && speed_bps > 0.0 {
                speed_bps
            } else {
                0.0
            },
            eta,
            updated_at: Instant::now(),
        });
    }

    pub fn current_speed_bps(&self) -> f64 {
        let now = Instant::now();
        let mut st = self.state.lock();

        if let Some(ext) = &st.external {
            if now.saturating_duration_since(ext.updated_at) <= EXTERNAL_TELEMETRY_TTL {
                return ext.speed_bps;
            }
        }

        Self::advance_locked(&mut st, now);
        let sum: u64 = st.buckets.iter().sum();
        if sum == 0 {
            st.smoothed_bps = 0.0;
            return 0.0;
        }

        let elapsed = now.saturating_duration_since(st.origin).as_secs_f64();
        let window_secs = elapsed.clamp(0.25, (NUM_BUCKETS as f64 * BUCKET_MS as f64) / 1000.0);
        let instant_bps = (sum as f64) / window_secs;
        st.smoothed_bps = if st.smoothed_bps <= 1.0 {
            instant_bps
        } else {
            st.smoothed_bps * 0.35 + instant_bps * 0.65
        };
        st.smoothed_bps
    }

    pub fn current_eta(&self, total_bytes: i64, downloaded_bytes: i64) -> Option<Duration> {
        let now = Instant::now();
        {
            let st = self.state.lock();
            if let Some(ext) = &st.external {
                if now.saturating_duration_since(ext.updated_at) <= EXTERNAL_TELEMETRY_TTL {
                    if let Some(eta) = ext.eta {
                        return Some(eta);
                    }
                    if total_bytes > 0 && downloaded_bytes < total_bytes && ext.speed_bps > 1.0 {
                        return Some(Duration::from_secs_f64(
                            ((total_bytes - downloaded_bytes) as f64) / ext.speed_bps,
                        ));
                    }
                    return None;
                }
            }
        }

        let speed = self.current_speed_bps();
        if total_bytes > 0 && downloaded_bytes < total_bytes && speed > 1.0 {
            Some(Duration::from_secs_f64(
                ((total_bytes - downloaded_bytes) as f64) / speed,
            ))
        } else {
            None
        }
    }
}
