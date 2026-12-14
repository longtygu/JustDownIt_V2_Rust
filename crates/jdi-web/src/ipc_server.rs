use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{options, post};
use axum::Router;
use jdi_core::automation::categorization::CategorizationService;
use jdi_core::engine::download_engine::DownloadEngine;
use jdi_core::models::{DownloadRequest, PortableSettings};
use jdi_core::text::sanitize_filename;
use jdi_core::{CoreError, Result};
use jdi_platform::ipc::{read_frame, write_frame, LocalIpcListener, MAX_FRAME_BYTES};
use parking_lot::RwLock;
use serde_json::json;
use tokio::sync::{broadcast, watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use url::Url;

use crate::ipc_contracts::{
    is_allowed_extension_origin, is_loopback_host_header, is_media_platform_or_stream_url,
    sanitize_user_headers, BrowserConfigSyncPayload, BrowserDownloadInterceptedEvent,
    BrowserMediaDownloadRequestedEvent, ExtensionFilterRules, IpcAckPayload, IpcEnvelope,
    SniffedMediaIpcPayload, DEFAULT_LOOPBACK_PORT, DEFAULT_MONITORED_EXTENSIONS,
};

const IPC_CLIENT_IO_TIMEOUT: Duration = Duration::from_secs(5);

struct IpcProcessor {
    engine: Arc<DownloadEngine>,
    categorizer: Arc<CategorizationService>,
    settings: RwLock<PortableSettings>,
    media_sniffed_tx: broadcast::Sender<SniffedMediaIpcPayload>,
    download_intercepted_tx: broadcast::Sender<BrowserDownloadInterceptedEvent>,
    media_download_tx: broadcast::Sender<BrowserMediaDownloadRequestedEvent>,
}

impl IpcProcessor {
    async fn process_message(&self, request_json: &str) -> String {
        let envelope: IpcEnvelope = match serde_json::from_str(request_json) {
            Ok(env) => env,
            Err(e) => {
                return serde_json::to_string(&IpcAckPayload {
                    msg_type: "error".into(),
                    request_id: None,
                    ok: false,
                    download_id: None,
                    message: Some(e.to_string()),
                })
                .unwrap_or_default();
            }
        };

        if envelope.msg_type.trim().is_empty() {
            return serde_json::to_string(&IpcAckPayload {
                msg_type: "error".into(),
                request_id: envelope.request_id,
                ok: false,
                download_id: None,
                message: Some("Missing message type.".into()),
            })
            .unwrap_or_default();
        }

        let settings = self.settings.read().clone();

        match envelope.msg_type.as_str() {
            "ping" => {
                let ver = env!("CARGO_PKG_VERSION");
                json!({
                    "type": "pong",
                    "requestId": envelope.request_id,
                    "version": ver,
                    "extensionVersion": ver
                })
                .to_string()
            }

            "get_config" => {
                let min_bytes =
                    i64::from(settings.extension_intercept_min_size_mb.clamp(0, 1024)) * 1_048_576;
                let monitored = ExtensionFilterRules::parse_extensions(
                    &settings.extension_monitored_extensions,
                    DEFAULT_MONITORED_EXTENSIONS,
                );
                let ignored =
                    ExtensionFilterRules::parse_domains(&settings.extension_ignored_domains);

                serde_json::to_string(&BrowserConfigSyncPayload {
                    msg_type: "config_sync".into(),
                    request_id: envelope.request_id,
                    intercept_enabled: true,
                    min_file_size_bytes: min_bytes,
                    monitored_extensions: monitored,
                    ignored_domains: ignored,
                })
                .unwrap_or_default()
            }

            "download_media" | "add_download" => {
                let Some(raw_url) = envelope
                    .url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return error_ack(envelope.request_id, "Invalid download URL.");
                };
                let Ok(parsed) = Url::parse(raw_url) else {
                    return error_ack(envelope.request_id, "Invalid download URL.");
                };

                let is_explicit_media = envelope.msg_type.eq_ignore_ascii_case("download_media");
                let scheme = parsed.scheme().to_ascii_lowercase();
                if is_explicit_media {
                    if !matches!(scheme.as_str(), "http" | "https") {
                        return error_ack(
                            envelope.request_id,
                            "download_media only supports http/https URLs.",
                        );
                    }
                } else if !matches!(
                    scheme.as_str(),
                    "http" | "https" | "ftp" | "ftps" | "sftp" | "magnet"
                ) {
                    return error_ack(envelope.request_id, "Unsupported download URL scheme.");
                }

                let is_media = is_explicit_media
                    || is_media_platform_or_stream_url(
                        &parsed,
                        envelope.stream_type.as_deref(),
                        envelope.mime_type.as_deref(),
                    );
                if is_media && self.media_download_tx.receiver_count() > 0 {
                    let _ = self
                        .media_download_tx
                        .send(BrowserMediaDownloadRequestedEvent {
                            url: parsed.to_string(),
                            title: envelope.page_title.or(envelope.filename),
                            cookies: envelope.cookies,
                            referer: envelope.referer,
                            user_agent: envelope.user_agent,
                            stream_type: envelope.stream_type,
                            format_preset: envelope.format_preset,
                        });
                    return serde_json::to_string(&IpcAckPayload {
                        msg_type: "ack".into(),
                        request_id: envelope.request_id,
                        ok: true,
                        download_id: None,
                        message: Some("Opening Media Downloader (yt-dlp).".into()),
                    })
                    .unwrap_or_default();
                }

                let mut headers: HashMap<String, String> =
                    sanitize_user_headers(envelope.headers.unwrap_or_default());
                if let Some(ua) = envelope
                    .user_agent
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                {
                    headers.insert("User-Agent".into(), ua.to_string());
                }
                if let Some(rf) = envelope
                    .referer
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                {
                    headers.insert("Referer".into(), rf.to_string());
                }

                let raw_name = envelope
                    .filename
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .and_then(|s| Path::new(s).file_name().and_then(|f| f.to_str()))
                    .map(ToOwned::to_owned)
                    .or_else(|| {
                        parsed
                            .path_segments()
                            .and_then(|mut segs| segs.next_back())
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_else(|| "download.bin".to_string());
                let filename = sanitize_filename(&raw_name);

                let default_root = Path::new(&settings.default_download_directory);
                let cat = match self
                    .categorizer
                    .resolve(&filename, parsed.as_str(), default_root)
                    .await
                {
                    Ok(c) => c,
                    Err(_) => jdi_core::automation::categorization::CategorizationResult {
                        category_name: "General".into(),
                        target_directory: settings.default_download_directory.clone(),
                        matched_rule_id: None,
                    },
                };

                if settings.prompt_on_browser_download
                    && self.download_intercepted_tx.receiver_count() > 0
                {
                    let _ = self
                        .download_intercepted_tx
                        .send(BrowserDownloadInterceptedEvent {
                            url: parsed.to_string(),
                            filename,
                            save_directory: cat.target_directory,
                            category: cat.category_name,
                            reported_file_size: envelope.file_size.unwrap_or(-1),
                            headers,
                            cookies: envelope.cookies,
                            mime_type: envelope.mime_type,
                        });
                    return serde_json::to_string(&IpcAckPayload {
                        msg_type: "ack".into(),
                        request_id: envelope.request_id,
                        ok: true,
                        download_id: None,
                        message: Some("Prompting user confirmation.".into()),
                    })
                    .unwrap_or_default();
                }

                match self
                    .engine
                    .enqueue(DownloadRequest {
                        url: parsed.to_string(),
                        save_directory: cat.target_directory,
                        filename: Some(filename),
                        category: Some(cat.category_name),
                        max_connections: Some(settings.default_max_connections),
                        headers,
                        cookies: envelope.cookies,
                        auto_start: true,
                        ..Default::default()
                    })
                    .await
                {
                    Ok(item) => serde_json::to_string(&IpcAckPayload {
                        msg_type: "ack".into(),
                        request_id: envelope.request_id,
                        ok: true,
                        download_id: Some(item.id),
                        message: None,
                    })
                    .unwrap_or_default(),
                    Err(e) => error_ack(envelope.request_id, &e.to_string()),
                }
            }

            "sniffed_media" => {
                let Some(stream_url) = envelope
                    .stream_url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return error_ack(envelope.request_id, "Missing streamUrl.");
                };
                let Ok(parsed_stream) = Url::parse(stream_url) else {
                    return error_ack(envelope.request_id, "Invalid streamUrl.");
                };
                if !matches!(parsed_stream.scheme(), "http" | "https") {
                    return error_ack(
                        envelope.request_id,
                        "sniffed_media streamUrl must use http/https.",
                    );
                }
                let _ = self.media_sniffed_tx.send(SniffedMediaIpcPayload {
                    page_url: envelope.page_url.unwrap_or_default(),
                    page_title: envelope.page_title.unwrap_or_default(),
                    stream_url: parsed_stream.to_string(),
                    stream_type: envelope.stream_type.unwrap_or_else(|| "stream".into()),
                    headers: envelope.headers.map(sanitize_user_headers),
                });
                serde_json::to_string(&IpcAckPayload {
                    msg_type: "ack".into(),
                    request_id: envelope.request_id,
                    ok: true,
                    download_id: None,
                    message: None,
                })
                .unwrap_or_default()
            }

            other => error_ack(envelope.request_id, &format!("Unknown type '{other}'.")),
        }
    }
}

fn error_ack(request_id: Option<String>, msg: &str) -> String {
    serde_json::to_string(&IpcAckPayload {
        msg_type: "error".into(),
        request_id,
        ok: false,
        download_id: None,
        message: Some(msg.to_string()),
    })
    .unwrap_or_default()
}

struct RunningState {
    shutdown_tx: watch::Sender<bool>,
    ipc_task: JoinHandle<()>,
    http_task: Option<JoinHandle<()>>,
    listening_loopback_port: Option<u16>,
}

/// Dual-transport browser integration server listening on BOTH:
/// 1. Local OS IPC (Windows Owner-SID Named Pipe / Unix `0600` Domain Socket)
/// 2. Loopback HTTP Bridge (`127.0.0.1:17891/ipc`, strict browser extension `Origin` + `Host` allowlist)
pub struct LocalIpcBridgeServer {
    endpoint: String,
    configured_loopback_port: Option<u16>,
    processor: Arc<IpcProcessor>,
    running: AsyncMutex<Option<RunningState>>,
}

impl LocalIpcBridgeServer {
    pub fn new(
        engine: Arc<DownloadEngine>,
        categorizer: Arc<CategorizationService>,
        settings: PortableSettings,
        endpoint: impl Into<String>,
        loopback_port: Option<u16>,
    ) -> Self {
        let ep = endpoint.into();
        let effective_ep = if ep.trim().is_empty() {
            jdi_platform::ipc::DEFAULT_PIPE_NAME.to_string()
        } else {
            ep
        };
        let resolved_port = loopback_port.or_else(|| {
            effective_ep
                .eq_ignore_ascii_case(jdi_platform::ipc::DEFAULT_PIPE_NAME)
                .then_some(DEFAULT_LOOPBACK_PORT)
        });

        let (media_sniffed_tx, _) = broadcast::channel(64);
        let (download_intercepted_tx, _) = broadcast::channel(64);
        let (media_download_tx, _) = broadcast::channel(64);

        Self {
            endpoint: effective_ep,
            configured_loopback_port: resolved_port,
            processor: Arc::new(IpcProcessor {
                engine,
                categorizer,
                settings: RwLock::new(settings),
                media_sniffed_tx,
                download_intercepted_tx,
                media_download_tx,
            }),
            running: AsyncMutex::new(None),
        }
    }

    pub fn update_settings(&self, settings: PortableSettings) {
        *self.processor.settings.write() = settings;
    }

    pub fn subscribe_media_sniffed(&self) -> broadcast::Receiver<SniffedMediaIpcPayload> {
        self.processor.media_sniffed_tx.subscribe()
    }

    pub fn subscribe_download_intercepted(
        &self,
    ) -> broadcast::Receiver<BrowserDownloadInterceptedEvent> {
        self.processor.download_intercepted_tx.subscribe()
    }

    pub fn subscribe_media_download_requested(
        &self,
    ) -> broadcast::Receiver<BrowserMediaDownloadRequestedEvent> {
        self.processor.media_download_tx.subscribe()
    }

    pub async fn is_running(&self) -> bool {
        self.running.lock().await.is_some()
    }

    pub async fn listening_loopback_port(&self) -> Option<u16> {
        self.running
            .lock()
            .await
            .as_ref()
            .and_then(|s| s.listening_loopback_port)
    }

    pub async fn start(&self) -> Result<()> {
        let mut guard = self.running.lock().await;
        if guard.is_some() {
            return Ok(());
        }

        let listener = LocalIpcListener::bind(&self.endpoint)?;
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let proc_ipc = Arc::clone(&self.processor);
        let ipc_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accept_res = listener.accept() => {
                        match accept_res {
                            Ok(mut stream) => {
                                let proc_c = Arc::clone(&proc_ipc);
                                tokio::spawn(async move {
                                    if let Ok(Ok(Some(req_json))) =
                                        tokio::time::timeout(IPC_CLIENT_IO_TIMEOUT, read_frame(&mut stream)).await
                                    {
                                        let resp = proc_c.process_message(&req_json).await;
                                        let _ = tokio::time::timeout(
                                            IPC_CLIENT_IO_TIMEOUT,
                                            write_frame(&mut stream, &resp),
                                        )
                                        .await;
                                    }
                                });
                            }
                            Err(_) => {
                                tokio::time::sleep(Duration::from_millis(50)).await;
                            }
                        }
                    }
                }
            }
        });

        let mut http_task = None;
        let mut listening_port = None;

        if let Some(port) = self.configured_loopback_port {
            let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
            match tokio::net::TcpListener::bind(bind_addr).await {
                Ok(tcp) => {
                    listening_port = tcp.local_addr().map(|a| a.port()).ok();

                    let app = Router::new()
                        .route("/ipc", post(handle_http_ipc).options(handle_http_options))
                        .route("/", post(handle_http_ipc).options(handle_http_options))
                        .route("/*any", options(handle_http_options))
                        .layer(DefaultBodyLimit::max(MAX_FRAME_BYTES))
                        .with_state(Arc::clone(&self.processor));

                    let mut http_shutdown = shutdown_tx.subscribe();
                    http_task = Some(tokio::spawn(async move {
                        let _ = axum::serve(tcp, app)
                            .with_graceful_shutdown(async move {
                                let _ = http_shutdown.wait_for(|&v| v).await;
                            })
                            .await;
                    }));
                }
                Err(e) => {
                    tracing::warn!(
                        port,
                        error = %e,
                        "Loopback HTTP browser bridge could not bind 127.0.0.1"
                    );
                }
            }
        }

        *guard = Some(RunningState {
            shutdown_tx,
            ipc_task,
            http_task,
            listening_loopback_port: listening_port,
        });

        Ok(())
    }

    pub async fn stop(&self) {
        let state = self.running.lock().await.take();
        if let Some(st) = state {
            let _ = st.shutdown_tx.send(true);
            st.ipc_task.abort();
            let _ = st.ipc_task.await;
            if let Some(mut ht) = st.http_task {
                if tokio::time::timeout(Duration::from_secs(2), &mut ht)
                    .await
                    .is_err()
                {
                    ht.abort();
                    let _ = ht.await;
                }
            }
        }
    }

    pub async fn process_raw_message(&self, json_str: &str) -> Result<String> {
        if json_str.len() > MAX_FRAME_BYTES {
            return Err(CoreError::InvalidArgument("IPC payload too large".into()));
        }
        Ok(self.processor.process_message(json_str).await)
    }
}

/// Validates both `Host` (loopback-only anti-DNS-rebinding) and strictly single `Origin` header
/// matching an authorized browser extension origin. Never reflects wildcards (`*`).
fn validate_loopback_headers(headers: &HeaderMap) -> std::result::Result<String, Response> {
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
    if !is_loopback_host_header(host) {
        return Err((
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            r#"{"ok":false,"message":"Invalid Host header."}"#,
        )
            .into_response());
    }

    let mut origins = headers.get_all(header::ORIGIN).iter();
    let first = origins.next().and_then(|v| v.to_str().ok());
    if origins.next().is_some() || !is_allowed_extension_origin(first) {
        return Err((
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            r#"{"ok":false,"message":"Untrusted origin."}"#,
        )
            .into_response());
    }
    Ok(first.unwrap().trim().to_string())
}

fn cors_headers(validated_origin: &str) -> HeaderMap {
    let mut map = HeaderMap::new();
    if let Ok(v) = HeaderValue::from_str(validated_origin) {
        map.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
    }
    map.insert(header::VARY, HeaderValue::from_static("Origin"));
    map.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("POST, OPTIONS"),
    );
    map.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type"),
    );
    map.insert(
        header::HeaderName::from_static("access-control-allow-private-network"),
        HeaderValue::from_static("true"),
    );
    map
}

async fn handle_http_options(headers: HeaderMap) -> Response {
    let validated_origin = match validate_loopback_headers(&headers) {
        Ok(o) => o,
        Err(resp) => return resp,
    };
    (StatusCode::NO_CONTENT, cors_headers(&validated_origin)).into_response()
}

async fn handle_http_ipc(
    State(processor): State<Arc<IpcProcessor>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let validated_origin = match validate_loopback_headers(&headers) {
        Ok(o) => o,
        Err(resp) => return resp,
    };

    let mut resp_headers = cors_headers(&validated_origin);
    resp_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );

    if body.is_empty() || body.len() > MAX_FRAME_BYTES {
        return (
            StatusCode::BAD_REQUEST,
            resp_headers,
            r#"{"ok":false,"message":"Invalid request body length."}"#.to_string(),
        )
            .into_response();
    }

    let Ok(text) = std::str::from_utf8(&body) else {
        return (
            StatusCode::BAD_REQUEST,
            resp_headers,
            r#"{"ok":false,"message":"Invalid UTF-8 body."}"#.to_string(),
        )
            .into_response();
    };

    let response_json = processor.process_message(text).await;
    (StatusCode::OK, resp_headers, response_json).into_response()
}
