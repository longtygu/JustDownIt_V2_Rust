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
use jdi_core::models::{DownloadRequest, DownloadStatus, PortableSettings};
use jdi_core::text::sanitize_filename;
use jdi_core::traits::QueueRepository;
use jdi_core::{CoreError, Result};
use jdi_platform::ipc::{read_frame, write_frame, LocalIpcListener, MAX_FRAME_BYTES};
use parking_lot::RwLock;
use serde_json::json;
use tokio::sync::{broadcast, watch, Mutex as AsyncMutex};
use tokio::task::JoinHandle;
use url::Url;

use crate::ipc_contracts::{
    is_allowed_extension_origin_with_ids, is_loopback_host_header, is_media_platform_or_stream_url,
    sanitize_user_headers, BrowserConfigSyncPayload, BrowserDownloadInterceptedEvent,
    BrowserMediaDownloadRequestedEvent, ExtensionFilterRules, IpcAckPayload, IpcEnvelope,
    SniffedMediaIpcPayload, BUNDLED_EXTENSION_VERSION, DEFAULT_LOOPBACK_PORT,
    DEFAULT_MONITORED_EXTENSIONS, EXT_CLIENT_HEADER, EXT_CLIENT_HEADER_VALUE,
};
use jdi_platform::browser_installer::{
    is_valid_chromium_extension_id, DEFAULT_DETERMINISTIC_EXTENSION_ID,
};

const IPC_CLIENT_IO_TIMEOUT: Duration = Duration::from_secs(5);

struct IpcProcessor {
    engine: Arc<DownloadEngine>,
    categorizer: Arc<CategorizationService>,
    queue_repo: RwLock<Option<Arc<dyn QueueRepository>>>,
    settings: RwLock<PortableSettings>,
    allowed_extension_ids: RwLock<Vec<String>>,
    media_sniffed_tx: broadcast::Sender<SniffedMediaIpcPayload>,
    download_intercepted_tx: broadcast::Sender<BrowserDownloadInterceptedEvent>,
    media_download_tx: broadcast::Sender<BrowserMediaDownloadRequestedEvent>,
    show_main_tx: broadcast::Sender<()>,
}

impl IpcProcessor {
    async fn process_message(&self, request_json: &str, from_local_ipc: bool) -> String {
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
                    "extensionVersion": BUNDLED_EXTENSION_VERSION
                })
                .to_string()
            }

            "show_main" => {
                let _ = self.show_main_tx.send(());
                serde_json::to_string(&IpcAckPayload {
                    msg_type: "ack".into(),
                    request_id: envelope.request_id,
                    ok: true,
                    download_id: None,
                    message: Some("Focusing main window.".into()),
                })
                .unwrap_or_default()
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

            // Local OS IPC control commands for `jdi-native-host mcp` & CLI (never accepted over HTTP).
            "ctl_list" | "ctl_get" | "ctl_add" | "ctl_pause" | "ctl_resume" | "ctl_remove"
            | "ctl_queues" | "ctl_limit" | "ctl_stats" => {
                if !from_local_ipc {
                    return error_ack(
                        envelope.request_id,
                        "Control commands are only permitted over Local OS IPC.",
                    );
                }
                if !settings.enable_mcp_server {
                    return error_ack(
                        envelope.request_id,
                        "MCP & CLI control is disabled. Enable it in JustDownIt V2 -> Settings -> Integrations -> MCP Server.",
                    );
                }
                self.handle_local_control(envelope, settings).await
            }

            other => error_ack(envelope.request_id, &format!("Unknown type '{other}'.")),
        }
    }

    async fn handle_local_control(&self, env: IpcEnvelope, settings: PortableSettings) -> String {
        let req_id = env.request_id.clone();
        match env.msg_type.as_str() {
            "ctl_list" => {
                let mut items = self
                    .engine
                    .repo()
                    .get_all_summaries()
                    .await
                    .unwrap_or_default();
                let snaps: HashMap<String, _> = self
                    .engine
                    .active_snapshots()
                    .into_iter()
                    .map(|s| (s.download_id.clone(), s))
                    .collect();

                if let Some(status_filter) = env
                    .status
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
                {
                    let sf = status_filter.to_ascii_lowercase();
                    items.retain(|d| match sf.as_str() {
                        "active" => matches!(
                            d.status,
                            DownloadStatus::Downloading
                                | DownloadStatus::Probing
                                | DownloadStatus::Verifying
                                | DownloadStatus::PostProcessing
                        ),
                        "unfinished" => !matches!(d.status, DownloadStatus::Completed),
                        "finished" | "completed" => d.status == DownloadStatus::Completed,
                        "paused" => d.status == DownloadStatus::Paused,
                        "queued" => d.status == DownloadStatus::Queued,
                        "failed" => {
                            matches!(d.status, DownloadStatus::Failed | DownloadStatus::Canceled)
                        }
                        "seeding" => d.status == DownloadStatus::Seeding,
                        _ => true,
                    });
                }
                if let Some(q) = env
                    .search
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let ql = q.to_ascii_lowercase();
                    items.retain(|d| {
                        d.filename.to_ascii_lowercase().contains(&ql)
                            || d.url.to_ascii_lowercase().contains(&ql)
                            || d.category.to_ascii_lowercase().contains(&ql)
                    });
                }
                let cap = env.limit.unwrap_or(50).clamp(1, 500);
                let out: Vec<serde_json::Value> = items
                    .into_iter()
                    .take(cap)
                    .map(|d| {
                        let snap = snaps.get(&d.id);
                        json!({
                            "id": d.id,
                            "filename": d.filename,
                            "url": d.url,
                            "status": format!("{:?}", d.status),
                            "category": d.category,
                            "queueId": d.queue_id,
                            "totalBytes": d.total_bytes,
                            "downloadedBytes": snap.map_or(d.downloaded_bytes, |s| s.downloaded_bytes),
                            "speedBps": snap.map_or(0.0, |s| s.speed_bytes_per_second),
                            "finalPath": d.final_path,
                            "error": d.error_message,
                        })
                    })
                    .collect();
                json!({ "type": "ctl_result", "requestId": req_id, "ok": true, "downloads": out })
                    .to_string()
            }

            "ctl_get" => {
                let Some(id) = env.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
                    return error_ack(req_id, "Missing download id.");
                };
                match self.engine.repo().get_by_id(id).await {
                    Ok(Some(d)) => {
                        let snap = self
                            .engine
                            .active_snapshots()
                            .into_iter()
                            .find(|s| s.download_id == d.id);
                        json!({
                            "type": "ctl_result",
                            "requestId": req_id,
                            "ok": true,
                            "download": {
                                "id": d.id,
                                "filename": d.filename,
                                "url": d.url,
                                "status": format!("{:?}", d.status),
                                "category": d.category,
                                "queueId": d.queue_id,
                                "totalBytes": d.total_bytes,
                                "downloadedBytes": snap.as_ref().map_or(d.downloaded_bytes, |s| s.downloaded_bytes),
                                "speedBps": snap.as_ref().map_or(0.0, |s| s.speed_bytes_per_second),
                                "etaSeconds": snap.and_then(|s| s.estimated_remaining).map(|dur| dur.as_secs()),
                                "finalPath": d.final_path,
                                "error": d.error_message,
                            }
                        })
                        .to_string()
                    }
                    Ok(None) => error_ack(req_id, &format!("Download '{id}' not found.")),
                    Err(e) => error_ack(req_id, &e.to_string()),
                }
            }

            "ctl_add" => {
                let Some(raw_url) = env.url.as_deref().map(str::trim).filter(|s| !s.is_empty())
                else {
                    return error_ack(req_id, "Missing download URL.");
                };
                if raw_url.chars().any(char::is_control) {
                    return error_ack(req_id, "Invalid download URL.");
                }
                let Ok(parsed_url) = Url::parse(raw_url) else {
                    return error_ack(req_id, "Invalid download URL.");
                };
                if !matches!(
                    parsed_url.scheme().to_ascii_lowercase().as_str(),
                    "http" | "https" | "ftp" | "ftps" | "sftp" | "magnet"
                ) {
                    return error_ack(req_id, "Unsupported download URL scheme.");
                }
                let filename = env
                    .filename
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(sanitize_filename);
                let default_root = Path::new(&settings.default_download_directory);
                let hint = filename.clone().unwrap_or_else(|| {
                    Url::parse(raw_url)
                        .ok()
                        .and_then(|u| {
                            u.path_segments()?
                                .rfind(|s| !s.is_empty())
                                .map(ToOwned::to_owned)
                        })
                        .unwrap_or_default()
                });
                let resolved = self
                    .categorizer
                    .resolve(&hint, raw_url, default_root)
                    .await
                    .ok();
                let save_directory = env
                    .save_directory
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .or_else(|| resolved.as_ref().map(|r| r.target_directory.clone()))
                    .unwrap_or_else(|| settings.default_download_directory.clone());

                match self
                    .engine
                    .enqueue(DownloadRequest {
                        url: raw_url.to_string(),
                        filename,
                        save_directory,
                        category: resolved.map(|r| r.category_name),
                        queue_id: env.queue_id.filter(|q| !q.trim().is_empty()),
                        max_connections: Some(settings.default_max_connections),
                        auto_start: env.auto_start.unwrap_or(true),
                        ..Default::default()
                    })
                    .await
                {
                    Ok(item) => json!({
                        "type": "ctl_result",
                        "requestId": req_id,
                        "ok": true,
                        "downloadId": item.id,
                        "filename": item.filename,
                        "finalPath": item.final_path,
                    })
                    .to_string(),
                    Err(e) => error_ack(req_id, &e.to_string()),
                }
            }

            "ctl_pause" => {
                let ids = collect_target_ids(&env, &self.engine, true).await;
                let mut count = 0usize;
                for id in ids {
                    if self.engine.pause(&id).await.is_ok() {
                        count += 1;
                    }
                }
                json!({ "type": "ctl_result", "requestId": req_id, "ok": true, "affected": count })
                    .to_string()
            }

            "ctl_resume" => {
                let ids = collect_target_ids(&env, &self.engine, false).await;
                let mut count = 0usize;
                for id in ids {
                    if self.engine.resume(&id).await.is_ok() {
                        count += 1;
                    }
                }
                json!({ "type": "ctl_result", "requestId": req_id, "ok": true, "affected": count })
                    .to_string()
            }

            "ctl_remove" => {
                // Safety guarantee: MCP/CLI remove NEVER deletes downloaded files on disk.
                let ids = env.ids.unwrap_or_else(|| env.id.into_iter().collect());
                let mut count = 0usize;
                for id in ids {
                    let _ = self.engine.cancel(&id, false).await;
                    if self.engine.repo().delete(&id).await.is_ok() {
                        count += 1;
                    }
                }
                json!({ "type": "ctl_result", "requestId": req_id, "ok": true, "affected": count })
                    .to_string()
            }

            "ctl_queues" => {
                let q_repo = self.queue_repo.read().clone();
                let queues = match q_repo {
                    Some(qr) => qr.get_all().await.unwrap_or_default(),
                    None => Vec::new(),
                };
                json!({ "type": "ctl_result", "requestId": req_id, "ok": true, "queues": queues })
                    .to_string()
            }

            "ctl_limit" => {
                let bps = env.bytes_per_sec.unwrap_or(0);
                self.engine.set_global_speed_limit_bps(bps);
                self.settings.write().global_speed_limit_bps = bps as i64;
                json!({ "type": "ctl_result", "requestId": req_id, "ok": true, "bytesPerSec": bps })
                    .to_string()
            }

            "ctl_stats" => {
                let items = self.engine.repo().get_all().await.unwrap_or_default();
                let snaps = self.engine.active_snapshots();
                let total_bytes: i64 = items.iter().map(|d| d.downloaded_bytes.max(0)).sum();
                let completed = items
                    .iter()
                    .filter(|d| d.status == DownloadStatus::Completed)
                    .count();
                let agg_speed: f64 = snaps.iter().map(|s| s.speed_bytes_per_second).sum();
                json!({
                    "type": "ctl_result",
                    "requestId": req_id,
                    "ok": true,
                    "stats": {
                        "totalDownloads": items.len(),
                        "completedDownloads": completed,
                        "activeDownloads": snaps.len(),
                        "totalDownloadedBytes": total_bytes,
                        "aggregateSpeedBps": agg_speed,
                        "globalSpeedLimitBps": settings.global_speed_limit_bps,
                    }
                })
                .to_string()
            }

            _ => error_ack(req_id, "Unsupported control action."),
        }
    }
}

async fn collect_target_ids(
    env: &IpcEnvelope,
    engine: &Arc<DownloadEngine>,
    for_pause: bool,
) -> Vec<String> {
    if let Some(ids) = &env.ids {
        if !ids.is_empty() {
            return ids.clone();
        }
    }
    if let Some(id) = env.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return vec![id.to_string()];
    }
    engine
        .repo()
        .get_all()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|d| {
            if for_pause {
                matches!(
                    d.status,
                    DownloadStatus::Downloading | DownloadStatus::Probing | DownloadStatus::Queued
                )
            } else {
                matches!(d.status, DownloadStatus::Paused | DownloadStatus::Queued)
            }
        })
        .map(|d| d.id)
        .collect()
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
/// 2. Loopback HTTP Bridge (`127.0.0.1:17892/ipc`, strict browser extension `Origin` + `Host` allowlist)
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
        let (show_main_tx, _) = broadcast::channel(16);

        Self {
            endpoint: effective_ep,
            configured_loopback_port: resolved_port,
            processor: Arc::new(IpcProcessor {
                engine,
                categorizer,
                queue_repo: RwLock::new(None),
                settings: RwLock::new(settings),
                allowed_extension_ids: RwLock::new(vec![
                    DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string()
                ]),
                media_sniffed_tx,
                download_intercepted_tx,
                media_download_tx,
                show_main_tx,
            }),
            running: AsyncMutex::new(None),
        }
    }

    pub fn update_settings(&self, settings: PortableSettings) {
        *self.processor.settings.write() = settings;
    }

    pub fn set_queue_repo(&self, queue_repo: Arc<dyn QueueRepository>) {
        *self.processor.queue_repo.write() = Some(queue_repo);
    }

    /// Updates the authorized Chromium/Edge extension ID allowlist for the loopback HTTP bridge
    /// (always preserving `DEFAULT_DETERMINISTIC_EXTENSION_ID`).
    pub fn set_allowed_extension_ids(&self, extra_ids: Vec<String>) {
        let mut list = vec![DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string()];
        for id in extra_ids {
            let trimmed = id.trim();
            if is_valid_chromium_extension_id(trimmed)
                && !list
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(trimmed))
            {
                list.push(trimmed.to_ascii_lowercase());
            }
        }
        *self.processor.allowed_extension_ids.write() = list;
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

    pub fn subscribe_show_main(&self) -> broadcast::Receiver<()> {
        self.processor.show_main_tx.subscribe()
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
                                        let resp = proc_c.process_message(&req_json, true).await;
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
        Ok(self.processor.process_message(json_str, true).await)
    }
}

/// Validates `Host` (loopback-only anti-DNS-rebinding) and `Origin` / `X-JDI-Client` headers:
/// - If `Origin` is present: must be a single `Origin` header matching an authorized browser
///   extension origin (`allowed_ids` for Chromium/Edge, UUID for Firefox `moz-extension://`).
/// - If `Origin` is omitted (privileged MV3 background service worker with `<all_urls>`):
///   rejected on `OPTIONS` preflight, and allowed on `POST` ONLY when accompanied by both
///   `Content-Type: application/json` AND the non-CORS-safelisted `X-JDI-Client` header
///   (which browsers forbid web pages / `<form>`s from sending without passing `OPTIONS` preflight).
fn validate_loopback_headers(
    headers: &HeaderMap,
    allowed_ids: &[String],
    is_preflight: bool,
) -> std::result::Result<Option<String>, Response> {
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
    if let Some(first_val) = origins.next() {
        let first = first_val.to_str().ok();
        let allowed_refs: Vec<&str> = allowed_ids.iter().map(String::as_str).collect();
        if origins.next().is_some() || !is_allowed_extension_origin_with_ids(first, &allowed_refs) {
            return Err((
                StatusCode::FORBIDDEN,
                [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                r#"{"ok":false,"message":"Untrusted origin."}"#,
            )
                .into_response());
        }
        return Ok(Some(first.unwrap().trim().to_string()));
    }

    if is_preflight {
        return Err((
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            r#"{"ok":false,"message":"Missing Origin on preflight."}"#,
        )
            .into_response());
    }

    if let Some(fetch_site) = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !fetch_site.eq_ignore_ascii_case("none") {
            return Err((
                StatusCode::FORBIDDEN,
                [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
                r#"{"ok":false,"message":"Untrusted Sec-Fetch-Site context."}"#,
            )
                .into_response());
        }
    }

    let client_hdr = headers
        .get(EXT_CLIENT_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim);
    let is_json = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| {
            ct.trim()
                .to_ascii_lowercase()
                .starts_with("application/json")
        });

    if client_hdr == Some(EXT_CLIENT_HEADER_VALUE) && is_json {
        Ok(None)
    } else {
        Err((
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            r#"{"ok":false,"message":"Untrusted origin."}"#,
        )
            .into_response())
    }
}

fn cors_headers(validated_origin: Option<&str>) -> HeaderMap {
    let mut map = HeaderMap::new();
    if let Some(origin) = validated_origin {
        if let Ok(v) = HeaderValue::from_str(origin) {
            map.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
        }
        map.insert(header::VARY, HeaderValue::from_static("Origin"));
        map.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("POST, OPTIONS"),
        );
        map.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Content-Type, X-JDI-Client"),
        );
        map.insert(
            header::HeaderName::from_static("access-control-allow-private-network"),
            HeaderValue::from_static("true"),
        );
    }
    map
}

async fn handle_http_options(
    State(processor): State<Arc<IpcProcessor>>,
    headers: HeaderMap,
) -> Response {
    let allowed = processor.allowed_extension_ids.read().clone();
    let validated_origin = match validate_loopback_headers(&headers, &allowed, true) {
        Ok(o) => o,
        Err(resp) => return resp,
    };
    (
        StatusCode::NO_CONTENT,
        cors_headers(validated_origin.as_deref()),
    )
        .into_response()
}

async fn handle_http_ipc(
    State(processor): State<Arc<IpcProcessor>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let allowed = processor.allowed_extension_ids.read().clone();
    let validated_origin = match validate_loopback_headers(&headers, &allowed, false) {
        Ok(o) => o,
        Err(resp) => return resp,
    };

    let mut resp_headers = cors_headers(validated_origin.as_deref());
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

    let response_json = processor.process_message(text, false).await;
    (StatusCode::OK, resp_headers, response_json).into_response()
}
