use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use url::Url;

use crate::models::{ProxyConfig, ProxyType};
use crate::{CoreError, Result};

const SAMPLE_LEN: u64 = 512;

pub fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme().eq_ignore_ascii_case(b.scheme())
        && a.host_str().map(str::to_ascii_lowercase) == b.host_str().map(str::to_ascii_lowercase)
        && a.port_or_known_default() == b.port_or_known_default()
}

pub fn build_headers_for_url(
    base_origin: &Url,
    target_url: &Url,
    headers: &HashMap<String, String>,
    cookies: Option<&str>,
) -> HeaderMap {
    let same = same_origin(base_origin, target_url);
    let mut map = HeaderMap::new();

    for (k, v) in headers {
        let lower = k.to_ascii_lowercase();
        if !same && matches!(lower.as_str(), "authorization" | "cookie" | "referer") {
            continue;
        }
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(v),
        ) {
            map.insert(name, val);
        }
    }

    if same {
        if let Some(c) = cookies.filter(|s| !s.trim().is_empty()) {
            if let Ok(val) = HeaderValue::from_str(c) {
                map.insert(reqwest::header::COOKIE, val);
            }
        }
    }

    map
}

pub struct MirrorPool {
    primary_origin: Url,
    mirrors: Mutex<Vec<String>>,
    cursor: AtomicUsize,
}

impl MirrorPool {
    pub async fn verify_same_bytes(
        primary_url: &str,
        candidate_mirrors: &[String],
        total_bytes: u64,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
    ) -> Result<Self> {
        Self::verify_same_bytes_with_proxy(
            primary_url,
            candidate_mirrors,
            total_bytes,
            headers,
            cookies,
            None,
        )
        .await
    }

    pub async fn verify_same_bytes_with_proxy(
        primary_url: &str,
        candidate_mirrors: &[String],
        total_bytes: u64,
        headers: &HashMap<String, String>,
        cookies: Option<&str>,
        proxy: Option<&ProxyConfig>,
    ) -> Result<Self> {
        let primary_origin = Url::parse(primary_url)
            .map_err(|e| CoreError::InvalidArgument(format!("invalid primary url: {e}")))?;

        let mut builder = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(20))
            .no_gzip()
            .no_deflate()
            .no_brotli();

        if let Some(p) = proxy {
            if p.proxy_type != ProxyType::None && !p.host.trim().is_empty() && p.port > 0 {
                let scheme = match p.proxy_type {
                    ProxyType::Http => "http",
                    ProxyType::Https => "https",
                    ProxyType::Socks5 => "socks5h",
                    ProxyType::None => "http",
                };
                let proxy_url = format!("{scheme}://{}:{}", p.host.trim(), p.port);
                let mut req_proxy = reqwest::Proxy::all(&proxy_url).map_err(|e| {
                    CoreError::InvalidArgument(format!("invalid mirror proxy config: {e}"))
                })?;
                if let (Some(u), Some(pw)) = (&p.username, &p.password) {
                    req_proxy = req_proxy.basic_auth(u, pw);
                }
                builder = builder.proxy(req_proxy);
            }
        }

        let client = builder.build().map_err(|e| CoreError::Http {
            status: None,
            message: e.to_string(),
        })?;

        let mut verified = vec![primary_url.to_string()];

        if !candidate_mirrors.is_empty() && total_bytes > 0 {
            let sample_offsets = sample_points(total_bytes);
            let mut primary_samples = Vec::with_capacity(sample_offsets.len());

            for &(start, end) in &sample_offsets {
                let h = build_headers_for_url(&primary_origin, &primary_origin, headers, cookies);
                let bytes = fetch_range(&client, primary_url, start, end, h).await?;
                primary_samples.push(bytes);
            }

            for mirror in candidate_mirrors {
                let Ok(mirror_url) = Url::parse(mirror) else {
                    continue;
                };
                let mut matches_all = true;
                for (idx, &(start, end)) in sample_offsets.iter().enumerate() {
                    let h = build_headers_for_url(&primary_origin, &mirror_url, headers, cookies);
                    match fetch_range(&client, mirror, start, end, h).await {
                        Ok(bytes) if bytes == primary_samples[idx] => {}
                        _ => {
                            matches_all = false;
                            break;
                        }
                    }
                }
                if matches_all && !verified.iter().any(|u| u == mirror) {
                    verified.push(mirror.clone());
                }
            }
        }

        Ok(Self {
            primary_origin,
            mirrors: Mutex::new(verified),
            cursor: AtomicUsize::new(0),
        })
    }

    pub fn primary_origin(&self) -> &Url {
        &self.primary_origin
    }

    pub fn healthy_mirrors(&self) -> Vec<String> {
        self.mirrors.lock().clone()
    }

    pub fn next_mirror(&self) -> Option<String> {
        let list = self.mirrors.lock();
        if list.is_empty() {
            return None;
        }
        let idx = self.cursor.fetch_add(1, Ordering::Relaxed) % list.len();
        Some(list[idx].clone())
    }

    pub fn evict(&self, mirror_url: &str) {
        let mut list = self.mirrors.lock();
        if list.len() > 1 {
            list.retain(|u| u != mirror_url);
        }
    }
}

fn sample_points(total_bytes: u64) -> Vec<(u64, u64)> {
    let last = total_bytes - 1;
    let head = (0, (SAMPLE_LEN - 1).min(last));
    if total_bytes <= SAMPLE_LEN * 3 {
        return vec![head];
    }
    let mid_start = total_bytes / 2;
    let mid = (mid_start, (mid_start + SAMPLE_LEN - 1).min(last));
    let tail_start = total_bytes.saturating_sub(SAMPLE_LEN);
    let tail = (tail_start, last);
    vec![head, mid, tail]
}

async fn fetch_range(
    client: &reqwest::Client,
    url: &str,
    start: u64,
    end: u64,
    mut headers: HeaderMap,
) -> Result<Vec<u8>> {
    headers.insert(
        reqwest::header::RANGE,
        HeaderValue::from_str(&format!("bytes={start}-{end}"))
            .map_err(|e| CoreError::InvalidArgument(format!("invalid range header: {e}")))?,
    );
    let resp = client
        .get(url)
        .headers(headers)
        .send()
        .await
        .map_err(|e| CoreError::Http {
            status: e.status().map(|s| s.as_u16()),
            message: e.to_string(),
        })?;
    if !resp.status().is_success() {
        return Err(CoreError::Http {
            status: Some(resp.status().as_u16()),
            message: format!("mirror probe HTTP {}", resp.status()),
        });
    }
    let data = resp.bytes().await.map_err(|e| CoreError::Http {
        status: None,
        message: e.to_string(),
    })?;
    Ok(data.to_vec())
}
