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
use bytes::Bytes;
use futures_util::stream;
use rand::RngCore;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::sync::oneshot;

use crate::Result;

const STREAM_CHUNK_BYTES: usize = 64 * 1024;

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

impl Drop for PreviewHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

pub struct HttpPartPreviewServer;

impl HttpPartPreviewServer {
    pub async fn start(part_path: PathBuf, total_bytes: u64) -> Result<PreviewHandle> {
        let mut token_bytes = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut token_bytes);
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

fn range_not_satisfiable(total_len: u64) -> Response {
    Response::builder()
        .status(StatusCode::RANGE_NOT_SATISFIABLE)
        .header(header::CONTENT_RANGE, format!("bytes */{total_len}"))
        .body(Body::empty())
        .unwrap()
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
    let disk_len = file.metadata().await.map(|m| m.len()).unwrap_or(0);
    if disk_len == 0 {
        return StatusCode::NO_CONTENT.into_response();
    }
    let total_len = disk_len.max(state.total_bytes);

    let (start, end, is_range) =
        if let Some(raw_header) = headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
            let Some(raw) = raw_header.trim().strip_prefix("bytes=") else {
                return range_not_satisfiable(total_len);
            };
            if raw.contains(',') {
                return range_not_satisfiable(total_len);
            }
            let Some((s, e)) = raw.split_once('-') else {
                return range_not_satisfiable(total_len);
            };
            let s = s.trim();
            let e = e.trim();

            if s.is_empty() {
                // Suffix byte-range: `bytes=-N` (last N bytes available on disk).
                let Ok(suffix_len) = e.parse::<u64>() else {
                    return range_not_satisfiable(total_len);
                };
                if suffix_len == 0 {
                    return range_not_satisfiable(total_len);
                }
                let take = suffix_len.min(disk_len);
                (disk_len - take, disk_len - 1, true)
            } else {
                let Ok(start) = s.parse::<u64>() else {
                    return range_not_satisfiable(total_len);
                };
                if start >= disk_len {
                    return range_not_satisfiable(total_len);
                }
                let end = if e.is_empty() {
                    disk_len - 1
                } else {
                    let Ok(parsed_end) = e.parse::<u64>() else {
                        return range_not_satisfiable(total_len);
                    };
                    parsed_end.min(disk_len - 1)
                };
                if start > end {
                    return range_not_satisfiable(total_len);
                }
                (start, end, true)
            }
        } else {
            (0, disk_len - 1, false)
        };

    let content_len = end - start + 1;
    if file.seek(SeekFrom::Start(start)).await.is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    let body_stream = stream::unfold((file, content_len), |(mut f, rem)| async move {
        if rem == 0 {
            return None;
        }
        let to_read = rem.min(STREAM_CHUNK_BYTES as u64) as usize;
        let mut buf = vec![0u8; to_read];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((
                    Ok::<Bytes, std::io::Error>(Bytes::from(buf)),
                    (f, rem - n as u64),
                ))
            }
            Err(e) => Some((Err(e), (f, 0))),
        }
    });

    if is_range {
        Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, content_len)
            .header(
                header::CONTENT_RANGE,
                format!("bytes {start}-{end}/{total_len}"),
            )
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::from_stream(body_stream))
            .unwrap()
    } else {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::ACCEPT_RANGES, "bytes")
            .header(header::CONTENT_LENGTH, content_len)
            .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
            .header(header::CACHE_CONTROL, "no-store")
            .body(Body::from_stream(body_stream))
            .unwrap()
    }
}
