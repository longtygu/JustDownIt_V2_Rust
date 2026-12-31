use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::Path;
use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use jdi_core::automation::categorization::CategorizationService;
use jdi_core::engine::download_engine::DownloadEngine;
use jdi_core::models::{
    DownloadItem, DownloadProgressSnapshot, DownloadRequest, DownloadStatus, PortableSettings,
};
use jdi_core::text::sanitize_filename;
use jdi_core::traits::DownloadRepository;
use parking_lot::RwLock;
use serde_json::{json, Value};
use url::Url;

use crate::auth::ApiKeyAuth;
use crate::ipc_contracts::sanitize_user_headers;
use crate::remote_server::{
    is_allowed_remote_scheme, is_blocked_metadata_url, try_resolve_allowed_save_directory,
};

const MAX_BATCH_REQUESTS: usize = 64;
const ARIA2_ENABLED_FEATURES: &[&str] = &["Async DNS", "BitTorrent", "HTTPS", "Message Digest"];

pub struct Aria2JsonRpcHandler {
    engine: Arc<DownloadEngine>,
    repo: Arc<dyn DownloadRepository>,
    categorizer: Arc<CategorizationService>,
    settings: Arc<RwLock<PortableSettings>>,
    auth: Arc<ApiKeyAuth>,
}

impl Aria2JsonRpcHandler {
    pub fn new(
        engine: Arc<DownloadEngine>,
        repo: Arc<dyn DownloadRepository>,
        categorizer: Arc<CategorizationService>,
        settings: Arc<RwLock<PortableSettings>>,
        auth: Arc<ApiKeyAuth>,
    ) -> Self {
        Self {
            engine,
            repo,
            categorizer,
            settings,
            auth,
        }
    }

    pub async fn handle(
        &self,
        body: &[u8],
        header_authenticated: bool,
        client_ip: IpAddr,
    ) -> Response {
        if self.auth.is_rate_limited(client_ip) {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Json(json!({ "error": "Too many failed authentication attempts." })),
            )
                .into_response();
        }

        let root: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(_) => {
                if !header_authenticated {
                    self.auth.record_failure(client_ip);
                }
                return (
                    StatusCode::BAD_REQUEST,
                    Json(build_error(Value::Null, -32700, "Parse error")),
                )
                    .into_response();
            }
        };

        // Prevent unauthenticated LAN callers from probing whether Aria2 RPC is enabled.
        if !self.settings.read().enable_aria2_rpc {
            if !header_authenticated && !body_carries_valid_aria2_token(&root, &self.auth) {
                self.auth.record_failure(client_ip);
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "Unauthorized." })),
                )
                    .into_response();
            }
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "Aria2 JSON-RPC compatibility layer is disabled." })),
            )
                .into_response();
        }

        if let Some(arr) = root.as_array() {
            if arr.is_empty() {
                if !header_authenticated {
                    self.auth.record_failure(client_ip);
                }
                return (
                    StatusCode::BAD_REQUEST,
                    Json(build_error(
                        Value::Null,
                        -32600,
                        "Invalid Request: empty JSON-RPC batch.",
                    )),
                )
                    .into_response();
            }
            if arr.len() > MAX_BATCH_REQUESTS {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(build_error(
                        Value::Null,
                        -32600,
                        "JSON-RPC batch exceeds maximum allowed items.",
                    )),
                )
                    .into_response();
            }

            let mut results = Vec::with_capacity(arr.len());
            for item in arr {
                let (maybe_resp, auth_failed) = self
                    .dispatch_single(item, header_authenticated, client_ip)
                    .await;
                if let Some(r) = maybe_resp {
                    results.push(r);
                }
                if auth_failed {
                    // Abort batch immediately on first invalid token to prevent 64x brute-force amplification.
                    break;
                }
            }
            if results.is_empty() {
                return StatusCode::NO_CONTENT.into_response();
            }
            return (StatusCode::OK, Json(Value::Array(results))).into_response();
        }

        let (maybe_resp, _) = self
            .dispatch_single(&root, header_authenticated, client_ip)
            .await;
        match maybe_resp {
            Some(resp) => (StatusCode::OK, Json(resp)).into_response(),
            None => StatusCode::NO_CONTENT.into_response(),
        }
    }

    async fn dispatch_single(
        &self,
        req: &Value,
        header_authenticated: bool,
        client_ip: IpAddr,
    ) -> (Option<Value>, bool) {
        let has_id = req.get("id").is_some();
        let id = req.get("id").cloned().unwrap_or(Value::Null);

        let raw_params: Vec<&Value> = req
            .get("params")
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default();

        // Authenticate BEFORE validating `method` so invalid method probes still trigger rate limiting.
        let param_offset = if !header_authenticated {
            let Some(token) = raw_params.first().and_then(|v| v.as_str()) else {
                self.auth.record_failure(client_ip);
                return (Some(build_error(id, 1, "Unauthorized")), true);
            };
            if !self.auth.verify_aria2_token(token) {
                self.auth.record_failure(client_ip);
                return (Some(build_error(id, 1, "Unauthorized")), true);
            }
            1
        } else if raw_params
            .first()
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.starts_with("token:"))
        {
            1
        } else {
            0
        };

        let Some(method) = req
            .get("method")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        else {
            return (
                Some(build_error(id, -32600, "Invalid Request: missing method.")),
                false,
            );
        };

        let args = &raw_params[param_offset..];

        let outcome: std::result::Result<Value, (i32, String)> = match method {
            "aria2.getVersion" => Ok(json!({
                "version": "1.37.0-justdownit",
                "enabledFeatures": ARIA2_ENABLED_FEATURES
            })),
            "aria2.addUri" => self.handle_add_uri(args).await.map(Value::String),
            "aria2.pause" | "aria2.forcePause" => self.handle_pause(args).await.map(Value::String),
            "aria2.pauseAll" | "aria2.forcePauseAll" => {
                self.handle_pause_all().await.map(Value::String)
            }
            "aria2.unpause" => self.handle_unpause(args).await.map(Value::String),
            "aria2.remove" | "aria2.forceRemove" | "aria2.removeDownloadResult" => {
                self.handle_remove(args).await.map(Value::String)
            }
            "aria2.tellStatus" => self.handle_tell_status(args).await,
            "aria2.tellActive" => self.handle_tell_by_bucket("active").await,
            "aria2.tellWaiting" => self.handle_tell_by_bucket("waiting").await,
            "aria2.tellStopped" => self.handle_tell_by_bucket("stopped").await,
            "aria2.getGlobalStat" => self.handle_get_global_stat().await,
            _ => Err((-32601, format!("Method not found: {method}"))),
        };

        if !has_id {
            return (None, false);
        }

        let resp = match outcome {
            Ok(result) => build_result(id, result),
            Err((code, msg)) => build_error(id, code, &msg),
        };
        (Some(resp), false)
    }

    async fn handle_add_uri(&self, args: &[&Value]) -> std::result::Result<String, (i32, String)> {
        let uris_arr = args.first().and_then(|v| v.as_array()).ok_or_else(|| {
            (
                -32602,
                "aria2.addUri requires a non-empty URI array.".into(),
            )
        })?;

        let uris: Vec<String> = uris_arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();

        let primary_str = uris
            .first()
            .ok_or_else(|| (-32602, "Valid absolute URI required.".into()))?;
        let primary_uri =
            Url::parse(primary_str).map_err(|_| (-32602, "Valid absolute URI required.".into()))?;

        if !is_allowed_remote_scheme(primary_uri.scheme()) {
            return Err((
                -32602,
                "Only http, https, ftp, ftps, and sftp URIs are allowed.".into(),
            ));
        }
        if is_blocked_metadata_url(&primary_uri) {
            return Err((
                -32602,
                "Link-local/metadata and unspecified target addresses are blocked.".into(),
            ));
        }

        let mirrors: Vec<String> = uris
            .iter()
            .skip(1)
            .filter(|u| {
                Url::parse(u).is_ok_and(|p| {
                    is_allowed_remote_scheme(p.scheme()) && !is_blocked_metadata_url(&p)
                })
            })
            .cloned()
            .collect();

        let settings = self.settings.read().clone();
        let mut out_filename: Option<String> = None;
        let mut requested_dir: Option<String> = None;
        let mut max_conn = settings.default_max_connections;
        let mut headers = HashMap::new();

        if let Some(opts) = args.get(1).and_then(|v| v.as_object()) {
            if let Some(out_s) = opts
                .get("out")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                out_filename = Some(out_s.to_string());
            }
            if let Some(dir_s) = opts
                .get("dir")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                requested_dir = Some(dir_s.to_string());
            }
            if let Some(split) = parse_positive_i32(opts.get("split"))
                .or_else(|| parse_positive_i32(opts.get("max-connection-per-server")))
            {
                max_conn = split.clamp(1, 48);
            }
            if let Some(hdr_el) = opts.get("header") {
                headers = sanitize_user_headers(parse_aria2_headers(hdr_el));
            }
        }

        let raw_name = out_filename
            .or_else(|| {
                primary_uri
                    .path_segments()
                    .and_then(|mut segs| segs.next_back())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| "download.bin".to_string());
        let filename = sanitize_filename(&raw_name);

        let default_root = Path::new(&settings.default_download_directory);
        let cat = self
            .categorizer
            .resolve(&filename, primary_uri.as_str(), default_root)
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "aria2 categorization error");
                (-32000, "Failed to categorize download.".into())
            })?;

        let mut target_dir = cat.target_directory;
        if let Some(req_dir) = requested_dir {
            let safe = try_resolve_allowed_save_directory(
                &settings.default_download_directory,
                Some(&req_dir),
            )
            .map_err(|e| (-32602, e))?;
            target_dir = safe;
        }

        let created = self
            .engine
            .enqueue(DownloadRequest {
                url: primary_uri.to_string(),
                save_directory: target_dir,
                filename: Some(filename),
                category: Some(cat.category_name),
                max_connections: Some(max_conn),
                headers,
                mirror_urls: mirrors,
                auto_start: true,
                ..Default::default()
            })
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "aria2 enqueue error");
                (-32000, "Failed to enqueue download.".into())
            })?;

        Ok(created.id)
    }

    async fn handle_pause(&self, args: &[&Value]) -> std::result::Result<String, (i32, String)> {
        let gid = require_gid(args)?;
        self.engine.pause(&gid).await.map_err(|e| {
            tracing::warn!(error = %e, gid = %gid, "aria2 pause error");
            (-32000, "Failed to pause download.".into())
        })?;
        Ok(gid)
    }

    async fn handle_pause_all(&self) -> std::result::Result<String, (i32, String)> {
        self.engine.pause_all().await.map_err(|e| {
            tracing::warn!(error = %e, "aria2 pauseAll error");
            (-32000, "Failed to pause downloads.".into())
        })?;
        Ok("OK".to_string())
    }

    async fn handle_unpause(&self, args: &[&Value]) -> std::result::Result<String, (i32, String)> {
        let gid = require_gid(args)?;
        self.engine.resume(&gid).await.map_err(|e| {
            tracing::warn!(error = %e, gid = %gid, "aria2 unpause error");
            (-32000, "Failed to resume download.".into())
        })?;
        Ok(gid)
    }

    async fn handle_remove(&self, args: &[&Value]) -> std::result::Result<String, (i32, String)> {
        let gid = require_gid(args)?;
        self.engine.cancel(&gid, false).await.map_err(|e| {
            tracing::warn!(error = %e, gid = %gid, "aria2 cancel error");
            (-32000, "Failed to remove download.".into())
        })?;
        self.repo.delete(&gid).await.map_err(|e| {
            tracing::warn!(error = %e, gid = %gid, "aria2 delete error");
            (-32000, "Failed to remove download.".into())
        })?;
        Ok(gid)
    }

    async fn handle_tell_status(
        &self,
        args: &[&Value],
    ) -> std::result::Result<Value, (i32, String)> {
        let gid = require_gid(args)?;
        let item = self
            .repo
            .get_by_id(&gid)
            .await
            .map_err(|_| (-32000, "Failed to query download.".into()))?
            .ok_or_else(|| (1, format!("Download '{gid}' not found.")))?;
        let snapshots = self.engine.active_snapshots();
        let snap = snapshots.iter().find(|s| s.download_id == gid);
        Ok(map_aria2_status(&item, snap))
    }

    async fn handle_tell_by_bucket(
        &self,
        bucket: &str,
    ) -> std::result::Result<Value, (i32, String)> {
        let all = self
            .repo
            .get_all_summaries()
            .await
            .map_err(|_| (-32000, "Failed to list downloads.".into()))?;
        let snapshots = self.engine.active_snapshots();
        let active_map: HashMap<&str, &DownloadProgressSnapshot> = snapshots
            .iter()
            .map(|s| (s.download_id.as_str(), s))
            .collect();

        let filtered: Vec<Value> = all
            .iter()
            .filter(|item| {
                let st = active_map
                    .get(item.id.as_str())
                    .map(|s| s.status)
                    .unwrap_or(item.status);
                match bucket {
                    "active" => matches!(
                        st,
                        DownloadStatus::Downloading
                            | DownloadStatus::Probing
                            | DownloadStatus::Verifying
                            | DownloadStatus::PostProcessing
                            | DownloadStatus::Seeding
                    ),
                    "waiting" => matches!(st, DownloadStatus::Queued | DownloadStatus::Paused),
                    "stopped" => matches!(
                        st,
                        DownloadStatus::Completed
                            | DownloadStatus::Failed
                            | DownloadStatus::Canceled
                    ),
                    _ => false,
                }
            })
            .map(|item| map_aria2_status(item, active_map.get(item.id.as_str()).copied()))
            .collect();

        Ok(Value::Array(filtered))
    }

    async fn handle_get_global_stat(&self) -> std::result::Result<Value, (i32, String)> {
        let snapshots = self.engine.active_snapshots();
        let all = self
            .repo
            .get_all_summaries()
            .await
            .map_err(|_| (-32000, "Failed to query stats.".into()))?;
        let active_ids: HashSet<&str> = snapshots.iter().map(|s| s.download_id.as_str()).collect();
        let waiting = all
            .iter()
            .filter(|d| {
                !active_ids.contains(d.id.as_str())
                    && matches!(d.status, DownloadStatus::Queued | DownloadStatus::Paused)
            })
            .count();
        let stopped = all
            .iter()
            .filter(|d| {
                !active_ids.contains(d.id.as_str())
                    && matches!(
                        d.status,
                        DownloadStatus::Completed
                            | DownloadStatus::Failed
                            | DownloadStatus::Canceled
                    )
            })
            .count();
        let agg_speed = snapshots
            .iter()
            .map(|s| s.speed_bytes_per_second)
            .sum::<f64>()
            .round() as i64;

        Ok(json!({
            "downloadSpeed": agg_speed.to_string(),
            "uploadSpeed": "0",
            "numActive": snapshots.len().to_string(),
            "numWaiting": waiting.to_string(),
            "numStopped": stopped.to_string(),
            "numStoppedTotal": stopped.to_string()
        }))
    }
}

fn body_carries_valid_aria2_token(root: &Value, auth: &ApiKeyAuth) -> bool {
    let first = match root {
        Value::Array(arr) => arr.first(),
        obj => Some(obj),
    };
    first
        .and_then(|v| v.get("params"))
        .and_then(Value::as_array)
        .and_then(|p| p.first())
        .and_then(Value::as_str)
        .is_some_and(|tok| auth.verify_aria2_token(tok))
}

fn map_aria2_status(item: &DownloadItem, snap: Option<&DownloadProgressSnapshot>) -> Value {
    let status = snap.map(|s| s.status).unwrap_or(item.status);
    let total = snap
        .map(|s| s.total_bytes)
        .unwrap_or(item.total_bytes)
        .max(0);
    let completed = snap
        .map(|s| s.downloaded_bytes)
        .unwrap_or(item.downloaded_bytes)
        .max(0);
    let speed = snap
        .map(|s| s.speed_bytes_per_second.round() as i64)
        .unwrap_or(0);

    let aria_status = match status {
        DownloadStatus::Downloading
        | DownloadStatus::Probing
        | DownloadStatus::Verifying
        | DownloadStatus::PostProcessing
        | DownloadStatus::Seeding => "active",
        DownloadStatus::Queued => "waiting",
        DownloadStatus::Paused => "paused",
        DownloadStatus::Completed => "complete",
        DownloadStatus::Failed => "error",
        DownloadStatus::Canceled => "removed",
    };

    json!({
        "gid": item.id,
        "status": aria_status,
        "totalLength": total.to_string(),
        "completedLength": completed.to_string(),
        "uploadLength": "0",
        "downloadSpeed": speed.to_string(),
        "uploadSpeed": "0",
        "connections": snap.map(|s| s.active_connections).unwrap_or(0).to_string(),
        "dir": item.save_directory,
        "errorMessage": item.error_message.clone().unwrap_or_default(),
        "files": [
            {
                "index": "1",
                "path": item.final_path,
                "length": total.to_string(),
                "completedLength": completed.to_string(),
                "selected": "true",
                "uris": [ { "uri": item.url, "status": "used" } ]
            }
        ]
    })
}

fn require_gid(args: &[&Value]) -> std::result::Result<String, (i32, String)> {
    args.first()
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| (-32602, "Missing gid parameter.".into()))
}

fn parse_positive_i32(val: Option<&Value>) -> Option<i32> {
    let v = val?;
    if let Some(n) = v.as_i64() {
        return (n > 0).then_some(n.min(i32::MAX as i64) as i32);
    }
    if let Some(s) = v.as_str() {
        if let Ok(n) = s.trim().parse::<i32>() {
            return (n > 0).then_some(n);
        }
    }
    None
}

fn parse_aria2_headers(hdr: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let lines: Vec<&str> = match hdr {
        Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
        Value::String(s) => vec![s.as_str()],
        _ => Vec::new(),
    };
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let kt = k.trim();
            if !kt.is_empty() {
                map.insert(kt.to_string(), v.trim().to_string());
            }
        }
    }
    map
}

fn build_result(id: Value, result: Value) -> Value {
    json!({ "id": id, "jsonrpc": "2.0", "result": result })
}

fn build_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "id": id,
        "jsonrpc": "2.0",
        "error": { "code": code, "message": message }
    })
}
