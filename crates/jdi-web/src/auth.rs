use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use parking_lot::Mutex;
use serde_json::json;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub const MAX_FAILURES_PER_MINUTE: u32 = 20;
const WINDOW_DURATION: Duration = Duration::from_secs(60);
const MAX_TRACKED_IPS: usize = 512;

#[derive(Debug, Clone, Copy)]
pub struct ApiKeyAuthenticated;

struct FailureWindow {
    window_start: Instant,
    count: u32,
}

/// Constant-time API key authenticator with per-IP 20 failures/minute sliding rate limiter.
/// Compares fixed-length SHA-256 digests via `subtle::ConstantTimeEq` so neither key bytes
/// nor key length leak through timing side-channels.
pub struct ApiKeyAuth {
    expected_key_digest: [u8; 32],
    expected_aria2_token_digest: [u8; 32],
    failed_attempts: Mutex<HashMap<IpAddr, FailureWindow>>,
}

impl ApiKeyAuth {
    pub fn new(api_key: &str) -> Self {
        let key_digest: [u8; 32] = Sha256::digest(api_key.as_bytes()).into();
        let aria2_token = format!("token:{api_key}");
        let aria2_digest: [u8; 32] = Sha256::digest(aria2_token.as_bytes()).into();
        Self {
            expected_key_digest: key_digest,
            expected_aria2_token_digest: aria2_digest,
            failed_attempts: Mutex::new(HashMap::new()),
        }
    }

    pub fn verify_api_key(&self, provided: &str) -> bool {
        if provided.is_empty() {
            return false;
        }
        let digest: [u8; 32] = Sha256::digest(provided.as_bytes()).into();
        bool::from(digest.ct_eq(&self.expected_key_digest))
    }

    pub fn verify_aria2_token(&self, provided: &str) -> bool {
        if provided.is_empty() {
            return false;
        }
        let digest: [u8; 32] = Sha256::digest(provided.as_bytes()).into();
        bool::from(digest.ct_eq(&self.expected_aria2_token_digest))
    }

    pub fn is_rate_limited(&self, ip: IpAddr) -> bool {
        let mut map = self.failed_attempts.lock();
        let Some(win) = map.get(&ip) else {
            return false;
        };
        if win.window_start.elapsed() >= WINDOW_DURATION {
            map.remove(&ip);
            return false;
        }
        win.count >= MAX_FAILURES_PER_MINUTE
    }

    pub fn record_failure(&self, ip: IpAddr) {
        let mut map = self.failed_attempts.lock();
        let now = Instant::now();

        if map.len() >= MAX_TRACKED_IPS && !map.contains_key(&ip) {
            // Evict expired windows first; only drop the oldest entry if still full.
            map.retain(|_, w| now.duration_since(w.window_start) < WINDOW_DURATION);
            if map.len() >= MAX_TRACKED_IPS {
                if let Some((oldest_ip, _)) = map
                    .iter()
                    .min_by_key(|(_, w)| w.window_start)
                    .map(|(k, w)| (*k, w.window_start))
                {
                    map.remove(&oldest_ip);
                }
            }
        }

        map.entry(ip)
            .and_modify(|w| {
                if now.duration_since(w.window_start) >= WINDOW_DURATION {
                    w.window_start = now;
                    w.count = 1;
                } else {
                    w.count = w.count.saturating_add(1);
                }
            })
            .or_insert(FailureWindow {
                window_start: now,
                count: 1,
            });
    }

    pub fn clear_failures(&self, ip: IpAddr) {
        self.failed_attempts.lock().remove(&ip);
    }
}

pub async fn api_key_auth_middleware(
    State(auth): State<Arc<ApiKeyAuth>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    mut req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    if path == "/" {
        return next.run(req).await;
    }

    let client_ip = addr.ip();
    if auth.is_rate_limited(client_ip) {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "Too many failed authentication attempts. Try again later." })),
        )
            .into_response();
    }

    let mut provided: Option<String> = req
        .headers()
        .get("X-Api-Key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    // Browser WebSockets cannot send custom `X-Api-Key` headers during upgrade; allow
    // `?access_token=` strictly on `/ws/*` endpoints.
    if provided.is_none() && path.to_ascii_lowercase().starts_with("/ws/") {
        if let Some(query) = req.uri().query() {
            for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
                if k == "access_token" {
                    provided = Some(v.into_owned());
                    break;
                }
            }
        }
    }

    let Some(token) = provided.filter(|s| !s.is_empty()) else {
        // Aria2 JSON-RPC clients authenticate via `params[0] = "token:<secret>"` inside the body.
        if path.eq_ignore_ascii_case("/jsonrpc") {
            return next.run(req).await;
        }
        auth.record_failure(client_ip);
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Missing API key." })),
        )
            .into_response();
    };

    if !auth.verify_api_key(&token) {
        auth.record_failure(client_ip);
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid API key." })),
        )
            .into_response();
    }

    auth.clear_failures(client_ip);
    req.extensions_mut().insert(ApiKeyAuthenticated);
    next.run(req).await
}
