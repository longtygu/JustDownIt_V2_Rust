use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::RwLock;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};

const DNS_TTL: Duration = Duration::from_secs(300);

struct CachedEntry {
    addrs: Vec<SocketAddr>,
    fetched_at: Instant,
    cursor: AtomicUsize,
}

#[derive(Default)]
pub struct MultiIpDnsResolver {
    cache: RwLock<HashMap<String, Arc<CachedEntry>>>,
}

impl MultiIpDnsResolver {
    pub fn new() -> Self {
        Self::default()
    }

    fn rotated_addrs(entry: &CachedEntry) -> Vec<SocketAddr> {
        let len = entry.addrs.len();
        if len <= 1 {
            return entry.addrs.clone();
        }
        let start = entry.cursor.fetch_add(1, Ordering::Relaxed) % len;
        let mut rotated = Vec::with_capacity(len);
        rotated.extend_from_slice(&entry.addrs[start..]);
        rotated.extend_from_slice(&entry.addrs[..start]);
        rotated
    }
}

impl Resolve for MultiIpDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_ascii_lowercase();
        let cached = {
            let guard = self.cache.read();
            guard.get(&host).and_then(|e| {
                if e.fetched_at.elapsed() < DNS_TTL && !e.addrs.is_empty() {
                    Some(Self::rotated_addrs(e))
                } else {
                    None
                }
            })
        };

        if let Some(addrs) = cached {
            let iter: Addrs = Box::new(addrs.into_iter());
            return Box::pin(async move { Ok(iter) });
        }

        // We cannot capture `&self` across `'static`, so resolve fresh via tokio and return all A/AAAA records.
        // Callers using `resolve_round_robin` directly benefit from the persistent cache.
        Box::pin(async move {
            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();
            let iter: Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}

impl MultiIpDnsResolver {
    pub async fn resolve_round_robin(
        &self,
        host: &str,
        port: u16,
    ) -> std::io::Result<Vec<SocketAddr>> {
        let key = format!("{}:{port}", host.to_ascii_lowercase());
        if let Some(entry) = self.cache.read().get(&key) {
            if entry.fetched_at.elapsed() < DNS_TTL && !entry.addrs.is_empty() {
                return Ok(Self::rotated_addrs(entry));
            }
        }

        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host, port)).await?.collect();
        if !addrs.is_empty() {
            let entry = Arc::new(CachedEntry {
                addrs: addrs.clone(),
                fetched_at: Instant::now(),
                cursor: AtomicUsize::new(0),
            });
            let rotated = Self::rotated_addrs(&entry);
            self.cache.write().insert(key, entry);
            return Ok(rotated);
        }
        Ok(addrs)
    }
}
