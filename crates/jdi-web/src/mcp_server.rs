use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use jdi_core::automation::categorization::CategorizationService;
use jdi_core::eco::eco_power::EcoPowerService;
use jdi_core::engine::download_engine::DownloadEngine;
use jdi_core::engine::remote_zip::RemoteZipService;
use jdi_core::models::{DownloadProgressSnapshot, DownloadRequest, PortableSettings};
use jdi_core::text::sanitize_filename;
use jdi_core::traits::DownloadRepository;
use parking_lot::RwLock;
use serde_json::{json, Value};
use url::Url;

use crate::remote_server::{
    is_allowed_remote_scheme, is_blocked_metadata_url, try_resolve_allowed_save_directory,
};

pub const MCP_PROTOCOL_VERSION: &str = "2024-11-05";

pub struct McpServerHandler {
    engine: Arc<DownloadEngine>,
    repo: Arc<dyn DownloadRepository>,
    categorizer: Arc<CategorizationService>,
    eco_power: Arc<EcoPowerService>,
    settings: Arc<RwLock<PortableSettings>>,
}

impl McpServerHandler {
    pub fn new(
        engine: Arc<DownloadEngine>,
        repo: Arc<dyn DownloadRepository>,
        categorizer: Arc<CategorizationService>,
        eco_power: Arc<EcoPowerService>,
        settings: Arc<RwLock<PortableSettings>>,
    ) -> Self {
        Self {
            engine,
            repo,
            categorizer,
            eco_power,
            settings,
        }
    }

    pub async fn handle(&self, body: &[u8]) -> Response {
        if !self.settings.read().enable_mcp_server {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "MCP server endpoint is disabled." })),
            )
                .into_response();
        }

        let root: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(_) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(build_error(Value::Null, -32700, "Parse error")),
                )
                    .into_response();
            }
        };

        let id = root.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = root
            .get("method")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        else {
            return (
                StatusCode::OK,
                Json(build_error(id, -32600, "Invalid Request")),
            )
                .into_response();
        };

        if method.starts_with("notifications/") {
            return StatusCode::NO_CONTENT.into_response();
        }

        let response = match method {
            "initialize" => build_result(
                id,
                json!({
                    "protocolVersion": MCP_PROTOCOL_VERSION,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "JustDownIt V2", "version": env!("CARGO_PKG_VERSION") }
                }),
            ),
            "ping" => build_result(id, json!({})),
            "tools/list" => build_result(id, json!({ "tools": build_tool_definitions() })),
            "tools/call" => self.handle_tool_call(id, &root).await,
            _ => build_error(id, -32601, &format!("Unsupported MCP method: {method}")),
        };

        (StatusCode::OK, Json(response)).into_response()
    }

    async fn handle_tool_call(&self, id: Value, root: &Value) -> Value {
        let Some(params) = root.get("params").and_then(Value::as_object) else {
            return build_error(id, -32602, "Missing params object.");
        };
        let Some(tool_name) = params
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        else {
            return build_error(id, -32602, "Missing tool name.");
        };
        let empty = Value::Object(serde_json::Map::new());
        let args = params
            .get("arguments")
            .filter(|v| v.is_object())
            .unwrap_or(&empty);

        let result: std::result::Result<Value, String> = match tool_name {
            "list_downloads" => self.tool_list_downloads(args).await,
            "get_download_stats" => self.tool_get_stats().await,
            "add_download" => self.tool_add_download(args).await,
            "pause_download" => self.tool_pause(args).await,
            "resume_download" => self.tool_resume(args).await,
            "remove_download" => self.tool_remove(args).await,
            "inspect_remote_zip" => self.tool_inspect_remote_zip(args).await,
            _ => Err(format!("Unknown MCP tool '{tool_name}'.")),
        };

        match result {
            Ok(payload) => build_result(
                id,
                json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string(&payload).unwrap_or_default()
                    }],
                    "isError": false
                }),
            ),
            Err(msg) => build_result(
                id,
                json!({
                    "content": [{ "type": "text", "text": msg }],
                    "isError": true
                }),
            ),
        }
    }

    async fn tool_list_downloads(&self, args: &Value) -> std::result::Result<Value, String> {
        let status_filter = args
            .get("status")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let all = self
            .repo
            .get_all_summaries()
            .await
            .map_err(|e| e.to_string())?;
        let snapshots = self.engine.active_snapshots();
        let active_map: HashMap<&str, &DownloadProgressSnapshot> = snapshots
            .iter()
            .map(|s| (s.download_id.as_str(), s))
            .collect();

        let mut items = Vec::new();
        for d in all {
            let snap = active_map.get(d.id.as_str()).copied();
            let status = format!("{:?}", snap.map(|s| s.status).unwrap_or(d.status));
            if let Some(f) = status_filter {
                if !status.eq_ignore_ascii_case(f) {
                    continue;
                }
            }
            items.push(json!({
                "id": d.id,
                "filename": d.filename,
                "url": d.url,
                "status": status,
                "totalBytes": snap.map(|s| s.total_bytes).unwrap_or(d.total_bytes),
                "downloadedBytes": snap.map(|s| s.downloaded_bytes).unwrap_or(d.downloaded_bytes),
                "speedBps": snap.map(|s| s.speed_bytes_per_second).unwrap_or(0.0),
                "category": d.category,
                "sequentialMode": d.sequential_mode
            }));
        }
        Ok(Value::Array(items))
    }

    async fn tool_get_stats(&self) -> std::result::Result<Value, String> {
        let snapshots = self.engine.active_snapshots();
        let all = self
            .repo
            .get_all_summaries()
            .await
            .map_err(|e| e.to_string())?;
        let agg: f64 = snapshots.iter().map(|s| s.speed_bytes_per_second).sum();
        Ok(json!({
            "activeCount": snapshots.len(),
            "totalCount": all.len(),
            "aggregateSpeedBps": agg,
            "powerProfile": format!("{:?}", self.eco_power.current_profile())
        }))
    }

    async fn tool_add_download(&self, args: &Value) -> std::result::Result<Value, String> {
        let url_str = args
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Valid absolute 'url' is required.".to_string())?;
        let uri =
            Url::parse(url_str).map_err(|_| "Valid absolute 'url' is required.".to_string())?;
        if !is_allowed_remote_scheme(uri.scheme()) {
            return Err("Only http/https/ftp/ftps/sftp URLs are supported.".to_string());
        }
        if is_blocked_metadata_url(&uri) {
            return Err("Link-local/metadata and unspecified addresses are blocked.".to_string());
        }

        let settings = self.settings.read().clone();
        let raw_name = args
            .get("filename")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or_else(|| {
                uri.path_segments()
                    .and_then(|mut s| s.next_back())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
            })
            .unwrap_or_else(|| "download.bin".to_string());
        let filename = sanitize_filename(&raw_name);

        let default_root = Path::new(&settings.default_download_directory);
        let cat = self
            .categorizer
            .resolve(&filename, uri.as_str(), default_root)
            .await
            .map_err(|e| e.to_string())?;
        let mut save_dir = cat.target_directory;

        if let Some(req_dir) = args
            .get("saveDirectory")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            save_dir = try_resolve_allowed_save_directory(
                &settings.default_download_directory,
                Some(req_dir),
            )?;
        }

        let max_conn = args
            .get("maxConnections")
            .and_then(Value::as_i64)
            .filter(|&n| n > 0)
            .map(|n| (n.min(48)) as i32)
            .unwrap_or(settings.default_max_connections);
        let sequential = args
            .get("sequentialMode")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mirrors: Vec<String> = args
            .get("mirrorUrls")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|u| {
                        Url::parse(u).is_ok_and(|p| {
                            is_allowed_remote_scheme(p.scheme()) && !is_blocked_metadata_url(&p)
                        })
                    })
                    .map(ToOwned::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        let item = self
            .engine
            .enqueue(DownloadRequest {
                url: uri.to_string(),
                save_directory: save_dir,
                filename: Some(filename),
                category: Some(cat.category_name),
                max_connections: Some(max_conn),
                mirror_urls: mirrors,
                sequential_mode: sequential,
                auto_start: true,
                ..Default::default()
            })
            .await
            .map_err(|e| e.to_string())?;

        Ok(json!({
            "id": item.id,
            "filename": item.filename,
            "saveDirectory": item.save_directory,
            "status": format!("{:?}", item.status)
        }))
    }

    async fn tool_pause(&self, args: &Value) -> std::result::Result<Value, String> {
        let id = require_id(args)?;
        self.engine.pause(&id).await.map_err(|e| e.to_string())?;
        Ok(json!({ "id": id, "status": "Paused" }))
    }

    async fn tool_resume(&self, args: &Value) -> std::result::Result<Value, String> {
        let id = require_id(args)?;
        self.engine.resume(&id).await.map_err(|e| e.to_string())?;
        Ok(json!({ "id": id, "status": "Resumed" }))
    }

    async fn tool_remove(&self, args: &Value) -> std::result::Result<Value, String> {
        let id = require_id(args)?;
        let delete_files = args
            .get("deleteFiles")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.engine
            .cancel(&id, delete_files)
            .await
            .map_err(|e| e.to_string())?;
        self.repo.delete(&id).await.map_err(|e| e.to_string())?;
        Ok(json!({ "id": id, "removed": true }))
    }

    async fn tool_inspect_remote_zip(&self, args: &Value) -> std::result::Result<Value, String> {
        let url_str = args
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Missing 'url' argument.".to_string())?;
        let uri = Url::parse(url_str).map_err(|_| "Invalid URL.".to_string())?;
        if !matches!(uri.scheme(), "http" | "https") {
            return Err("Remote ZIP inspection only supports http/https URLs.".to_string());
        }

        let svc = RemoteZipService::new_public_only();
        let raw_entries = svc
            .list_entries(uri.as_str(), &HashMap::new())
            .await
            .map_err(|e| match e {
                jdi_core::CoreError::Security(msg) => msg,
                jdi_core::CoreError::InvalidArgument(msg) => msg,
                other => {
                    tracing::warn!(error = %other, "MCP inspect_remote_zip failed");
                    "Failed to inspect remote ZIP archive.".to_string()
                }
            })?;

        let total_archive_bytes: u64 = raw_entries
            .iter()
            .fold(0u64, |acc, e| acc.saturating_add(e.compressed_size));
        let entries: Vec<Value> = raw_entries
            .iter()
            .enumerate()
            .take(200)
            .map(|(idx, e)| {
                json!({
                    "index": idx,
                    "fullName": e.name,
                    "compressedSize": e.compressed_size,
                    "uncompressedSize": e.uncompressed_size,
                    "isDirectory": e.is_directory
                })
            })
            .collect();

        Ok(json!({
            "url": uri.as_str(),
            "totalArchiveBytes": total_archive_bytes,
            "entryCount": raw_entries.len(),
            "entries": entries
        }))
    }
}

fn require_id(args: &Value) -> std::result::Result<String, String> {
    args.get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| "Missing 'id' argument.".to_string())
}

fn build_tool_definitions() -> Value {
    json!([
        {
            "name": "list_downloads",
            "description": "List downloads in JustDownIt with live progress and speeds.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "status": {
                        "type": "string",
                        "description": "Optional status filter (Downloading, Paused, Completed, Failed, Queued)."
                    }
                }
            }
        },
        {
            "name": "get_download_stats",
            "description": "Return aggregate active download count, speed, and power profile.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "add_download",
            "description": "Enqueue and start a download in JustDownIt, optionally with mirror URLs and sequential mode.",
            "inputSchema": {
                "type": "object",
                "required": ["url"],
                "properties": {
                    "url": { "type": "string" },
                    "filename": { "type": "string" },
                    "saveDirectory": { "type": "string" },
                    "maxConnections": { "type": "integer" },
                    "sequentialMode": { "type": "boolean" },
                    "mirrorUrls": { "type": "array", "items": { "type": "string" } }
                }
            }
        },
        {
            "name": "pause_download",
            "description": "Pause a download by ID.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } }
            }
        },
        {
            "name": "resume_download",
            "description": "Resume a paused or failed download by ID.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } }
            }
        },
        {
            "name": "remove_download",
            "description": "Cancel and remove a download by ID.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": {
                    "id": { "type": "string" },
                    "deleteFiles": { "type": "boolean" }
                }
            }
        },
        {
            "name": "inspect_remote_zip",
            "description": "Inspect entries inside a remote HTTP/HTTPS .zip archive via HTTP Range without downloading the entire file.",
            "inputSchema": {
                "type": "object",
                "required": ["url"],
                "properties": { "url": { "type": "string" } }
            }
        }
    ])
}

fn build_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn build_error(id: Value, code: i32, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message }
    })
}
