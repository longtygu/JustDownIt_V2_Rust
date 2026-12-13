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
    cache: Arc<RwLock<HashMap<String, Arc<CachedEntry>>>>,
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
        let cache = Arc::clone(&self.cache);

        Box::pin(async move {
            if let Some(entry) = cache.read().get(&host).cloned() {
                if entry.fetched_at.elapsed() < DNS_TTL && !entry.addrs.is_empty() {
                    let iter: Addrs = Box::new(Self::rotated_addrs(&entry).into_iter());
                    return Ok(iter);
                }
            }

            let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();

            if !addrs.is_empty() {
                let entry = Arc::new(CachedEntry {
                    addrs: addrs.clone(),
                    fetched_at: Instant::now(),
                    cursor: AtomicUsize::new(0),
                });
                let rotated = Self::rotated_addrs(&entry);
                cache.write().insert(host, entry);
                let iter: Addrs = Box::new(rotated.into_iter());
                return Ok(iter);
            }

            let iter: Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}
