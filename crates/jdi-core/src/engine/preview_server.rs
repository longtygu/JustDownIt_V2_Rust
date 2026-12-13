use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use rand::RngCore;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::oneshot;

use crate::Result;

#[derive(Clone)]
struct PreviewState {
    part_path: PathBuf,
    total_bytes: u64,
    token: Arc<String>,
}

pub struct PreviewHandle {
    url: String,
    token: String,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl PreviewHandle {
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

pub struct HttpPartPreviewServer;

impl HttpPartPreviewServer {
    pub async fn start(part_path: PathBuf, total_bytes: u64) -> Result<PreviewHandle> {
        let mut token_bytes = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut token_bytes);
        let token = hex::encode(token_bytes);

        let state = PreviewState {
            part_path,
            total_bytes,
            token: Arc::new(token.clone()),
        };

        let app = Router::new()
            .route("/preview", get(handle_preview))
            .with_state(state);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let (tx, rx) = oneshot::channel::<()>();

        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await;
        });

        Ok(PreviewHandle {
            url: format!("http://127.0.0.1:{port}/preview?token={token}"),
            token,
            shutdown_tx: Some(tx),
        })
    }
}

async fn handle_preview(
    State(state): State<PreviewState>,
    Query(query): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let provided = query.get("token").map(String::as_str).unwrap_or_default();
    let authorized = provided.len() == state.token.len()
        && bool::from(provided.as_bytes().ct_eq(state.token.as_bytes()));
    if !authorized {
        return StatusCode::FORBIDDEN.into_response();
    }

    let Ok(mut file) = tokio::fs::File::open(&state.part_path).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let disk_len = file
        .metadata()
        .await
        .map(|m| m.len())
        .unwrap_or(state.total_bytes);
    let effective_len = disk_len.max(state.total_bytes);
    if effective_len == 0 {
        return StatusCode::NO_CONTENT.into_response();
    }

    let (start, end, is_range) = if let Some(raw) = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("bytes="))
    {
        if let Some((s, e)) = raw.split_once('-') {
            let start = s.parse::<u64>().unwrap_or(0);
            let end = if e.is_empty() {
                effective_len - 1
            } else {
                e.parse::<u64>()
                    .unwrap_or(effective_len - 1)
                    .min(effective_len - 1)
            };
            if start > end || start >= effective_len {
                return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
            }
            (start, end, true)
        } else {
            (0, effective_len - 1, false)
        }
    } else {
        (0, effective_len - 1, false)
    };

    let len = (end - start + 1).min(4 * 1024 * 1024) as usize;
    if file.seek(SeekFrom::Start(start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let mut buf = vec![0u8; len];
    let mut read_total = 0usize;
    while read_total < len {
        match file.read(&mut buf[read_total..]).await {
            Ok(0) => break,
            Ok(n) => read_total += n,
            Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
    buf.truncate(read_total);

    let actual_end = if read_total == 0 {
        start
    } else {
        start + (read_total as u64) - 1
    };

    if is_range {
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, buf.len())
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{actual_end}/{effective_len}"),
            )
            .body(Body::from(buf))
            .unwrap()
    } else {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, buf.len())
            .body(Body::from(buf))
            .unwrap()
    }
}
