use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path as AxumPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Extension, Json, Router};
use jdi_core::automation::categorization::CategorizationService;
use jdi_core::eco::eco_power::EcoPowerService;
use jdi_core::engine::download_engine::DownloadEngine;
use jdi_core::models::{DownloadProgressSnapshot, DownloadRequest, PortableSettings};
use jdi_core::text::sanitize_filename;
use jdi_core::traits::DownloadRepository;
use jdi_core::{CoreError, Result};
use parking_lot::RwLock;
use rand::RngCore;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::{watch, Mutex as AsyncMutex, OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinHandle;
use url::Url;

use crate::aria2_rpc::Aria2JsonRpcHandler;
use crate::auth::{api_key_auth_middleware, ApiKeyAuth, ApiKeyAuthenticated};
use crate::mcp_server::McpServerHandler;
use crate::web_ui::INDEX_HTML;

pub const DEFAULT_REMOTE_WEB_PORT: u16 = 17890;
const MAX_HTTP_BODY_BYTES: usize = 1_048_576;
const MAX_CONCURRENT_WS_CLIENTS: usize = 64;
const WS_SEND_TIMEOUT: Duration = Duration::from_secs(5);

pub fn generate_api_key() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub fn is_allowed_remote_scheme(scheme: &str) -> bool {
    matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "ftp" | "ftps" | "sftp"
    )
}

/// Blocks cloud metadata (`169.254.0.0/16`, `fe80::/10`, `fd00:ec2::254`) and unspecified (`0.0.0.0`, `::`)
/// addresses on remote APIs.
pub fn is_blocked_metadata_url(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return true;
    };
    let clean = host.trim_matches(['[', ']']);
    let lower = clean.to_ascii_lowercase();
    if lower == "metadata.google.internal" || lower == "instance-data" {
        return true;
    }
    if let Ok(ip) = clean.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                v4.octets()[0] == 0
                    || v4.is_link_local()
                    || v4.is_unspecified()
                    || v4.is_broadcast()
                    || v4.is_multicast()
            }
            IpAddr::V6(v6) => {
                if let Some(mapped) = v6.to_ipv4_mapped() {
                    return mapped.octets()[0] == 0
                        || mapped.is_link_local()
                        || mapped.is_unspecified()
                        || mapped.is_broadcast()
                        || mapped.is_multicast();
                }
                v6.is_unspecified()
                    || v6.is_multicast()
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
                    || clean.eq_ignore_ascii_case("fd00:ec2::254")
            }
        };
    }
    false
}

/// Enforces that any user-supplied `saveDirectory` from LAN REST / Aria2 / MCP remains strictly
/// inside `allowed_root` (`PortableSettings.default_download_directory`), rejecting UNC/device/
/// drive-relative paths BEFORE touching the filesystem (no SMB probe!) and defeating `..` and
/// dangling/existing symlink escapes.
pub fn try_resolve_allowed_save_directory(
    allowed_root: &str,
    requested_directory: Option<&str>,
) -> std::result::Result<String, String> {
    let root_path = if allowed_root.trim().is_empty() {
        std::env::current_dir().map_err(|e| format!("failed to resolve root dir: {e}"))?
    } else {
        PathBuf::from(allowed_root.trim())
    };
    let _ = std::fs::create_dir_all(&root_path);
    let canon_root = std::fs::canonicalize(&root_path)
        .map_err(|_| "DefaultDownloadDirectory is invalid or inaccessible.".to_string())?;

    let Some(req_raw) = requested_directory.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(strip_win_verbatim(&canon_root));
    };

    // Reject NUL/control chars and UNC / device / drive-relative / root-without-drive paths
    // BEFORE touching the filesystem so Windows never triggers outbound SMB/NTLM connections.
    if req_raw.chars().any(char::is_control)
        || req_raw.starts_with(r"\\")
        || req_raw.starts_with("//")
    {
        return Err("SaveDirectory contains disallowed UNC, device, or control characters.".into());
    }

    let req_path = Path::new(req_raw);
    let mut has_prefix = false;
    let mut has_root = false;
    for comp in req_path.components() {
        match comp {
            Component::Prefix(p) => {
                has_prefix = true;
                match p.kind() {
                    Prefix::Disk(_) | Prefix::VerbatimDisk(_) => {}
                    _ => {
                        return Err(
                            "SaveDirectory must stay within the configured DefaultDownloadDirectory."
                                .into(),
                        );
                    }
                }
            }
            Component::RootDir => {
                has_root = true;
            }
            _ => {}
        }
    }

    // Reject Windows drive-relative (`C:foo`) and root-relative (`\foo`) paths.
    if cfg!(windows) && (has_prefix != has_root) {
        return Err(
            "SaveDirectory must stay within the configured DefaultDownloadDirectory.".into(),
        );
    }

    let candidate = if req_path.is_absolute() {
        normalize_lexical(req_path)
    } else {
        normalize_lexical(&canon_root.join(req_path))
    };

    // Check `symlink_metadata` (not `exists()`) so dangling symlinks cannot slip past canonicalize!
    let mut probe = candidate.as_path();
    let mut suffix_parts = Vec::new();
    while std::fs::symlink_metadata(probe).is_err() {
        if let Some(name) = probe.file_name() {
            suffix_parts.push(name.to_os_string());
        }
        match probe.parent() {
            Some(p) => probe = p,
            None => {
                return Err(
                    "SaveDirectory must stay within the configured DefaultDownloadDirectory."
                        .into(),
                );
            }
        }
    }

    let meta = std::fs::symlink_metadata(probe).map_err(|_| {
        "SaveDirectory must stay within the configured DefaultDownloadDirectory.".to_string()
    })?;
    if meta.file_type().is_symlink() {
        return Err("SaveDirectory cannot traverse through symbolic links.".into());
    }

    let mut resolved = std::fs::canonicalize(probe).map_err(|_| {
        "SaveDirectory must stay within the configured DefaultDownloadDirectory.".to_string()
    })?;
    for part in suffix_parts.into_iter().rev() {
        resolved.push(part);
    }

    if !is_path_within(&resolved, &canon_root) {
        return Err(
            "SaveDirectory must stay within the configured DefaultDownloadDirectory.".into(),
        );
    }

    Ok(strip_win_verbatim(&resolved))
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn is_path_within(candidate: &Path, root: &Path) -> bool {
    #[cfg(windows)]
    {
        let c = strip_win_verbatim(candidate)
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        let r = strip_win_verbatim(root)
            .trim_end_matches(['\\', '/'])
            .to_ascii_lowercase();
        c == r || c.starts_with(&format!("{r}\\")) || c.starts_with(&format!("{r}/"))
    }
    #[cfg(not(windows))]
    {
        candidate == root || candidate.starts_with(root)
    }
}

fn strip_win_verbatim(p: &Path) -> String {
    let s = p.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return stripped.to_string();
        }
    }
    s.into_owned()
}

fn map_core_error(err: CoreError) -> Response {
    match err {
        CoreError::NotFound(msg) => {
            (StatusCode::NOT_FOUND, Json(json!({ "error": msg }))).into_response()
        }
        CoreError::InvalidArgument(msg) => {
            (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response()
        }
        CoreError::Security(msg) => {
            (StatusCode::FORBIDDEN, Json(json!({ "error": msg }))).into_response()
        }
        other => {
            tracing::warn!(error = %other, "Remote Web API internal error");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": "Internal server error." })),
            )
                .into_response()
        }
    }
}

struct WebAppState {
    engine: Arc<DownloadEngine>,
    repo: Arc<dyn DownloadRepository>,
    categorizer: Arc<CategorizationService>,
    eco_power: Arc<EcoPowerService>,
    settings: Arc<RwLock<PortableSettings>>,
    aria2: Arc<Aria2JsonRpcHandler>,
    mcp: Arc<McpServerHandler>,
    ws_semaphore: Arc<Semaphore>,
    shutdown_rx: watch::Receiver<bool>,
}

struct RunningServer {
    shutdown_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
    listening_url: String,
    listening_addr: SocketAddr,
}

/// Optional embedded Axum + WebSocket remote control server for LAN access, Aria2 JSON-RPC,
/// and AI Agent MCP server. Disabled by default until explicitly started by the user.
pub struct RemoteWebHostService {
    engine: Arc<DownloadEngine>,
    repo: Arc<dyn DownloadRepository>,
    categorizer: Arc<CategorizationService>,
    eco_power: Arc<EcoPowerService>,
    settings: Arc<RwLock<PortableSettings>>,
    lifecycle: AsyncMutex<Option<RunningServer>>,
}

impl RemoteWebHostService {
    pub fn new(
        engine: Arc<DownloadEngine>,
        repo: Arc<dyn DownloadRepository>,
        categorizer: Arc<CategorizationService>,
        eco_power: Arc<EcoPowerService>,
        settings: PortableSettings,
    ) -> Self {
        Self {
            engine,
            repo,
            categorizer,
            eco_power,
            settings: Arc::new(RwLock::new(settings)),
            lifecycle: AsyncMutex::new(None),
        }
    }

    pub fn update_settings(&self, settings: PortableSettings) {
        *self.settings.write() = settings;
    }

    pub async fn is_running(&self) -> bool {
        self.lifecycle.lock().await.is_some()
    }

    pub async fn listening_url(&self) -> Option<String> {
        self.lifecycle
            .lock()
            .await
            .as_ref()
            .map(|s| s.listening_url.clone())
    }

    pub async fn listening_addr(&self) -> Option<SocketAddr> {
        self.lifecycle
            .lock()
            .await
            .as_ref()
            .map(|s| s.listening_addr)
    }

    pub async fn start(&self, bind_address: &str, port: u16, api_key: &str) -> Result<String> {
        if api_key.trim().is_empty() {
            return Err(CoreError::InvalidArgument("API key cannot be empty".into()));
        }

        let mut guard = self.lifecycle.lock().await;
        if let Some(mut prev) = guard.take() {
            let _ = prev.shutdown_tx.send(true);
            if tokio::time::timeout(Duration::from_secs(3), &mut prev.task)
                .await
                .is_err()
            {
                prev.task.abort();
                let _ = prev.task.await;
            }
        }

        let ip: IpAddr = if bind_address.trim().is_empty() || bind_address.trim() == "0.0.0.0" {
            IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            bind_address.trim().parse::<IpAddr>().map_err(|_| {
                CoreError::InvalidArgument(format!("invalid bind address '{bind_address}'"))
            })?
        };

        let listener = tokio::net::TcpListener::bind(SocketAddr::new(ip, port)).await?;
        let local_addr = listener.local_addr()?;
        let listening_url = format!("http://{local_addr}");

        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);

        let auth = Arc::new(ApiKeyAuth::new(api_key.trim()));
        let aria2 = Arc::new(Aria2JsonRpcHandler::new(
            Arc::clone(&self.engine),
            Arc::clone(&self.repo),
            Arc::clone(&self.categorizer),
            Arc::clone(&self.settings),
            Arc::clone(&auth),
        ));
        let mcp = Arc::new(McpServerHandler::new(
            Arc::clone(&self.engine),
            Arc::clone(&self.repo),
            Arc::clone(&self.categorizer),
            Arc::clone(&self.eco_power),
            Arc::clone(&self.settings),
        ));

        let state = Arc::new(WebAppState {
            engine: Arc::clone(&self.engine),
            repo: Arc::clone(&self.repo),
            categorizer: Arc::clone(&self.categorizer),
            eco_power: Arc::clone(&self.eco_power),
            settings: Arc::clone(&self.settings),
            aria2,
            mcp,
            ws_semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_WS_CLIENTS)),
            shutdown_rx: shutdown_tx.subscribe(),
        });

        let app = Router::new()
            .route("/", get(serve_index_html))
            .route("/api/downloads", get(list_downloads).post(add_download))
            .route("/api/downloads/:id/pause", post(pause_download))
            .route("/api/downloads/:id/resume", post(resume_download))
            .route("/api/downloads/:id", delete(delete_download))
            .route("/api/stats", get(get_stats))
            .route("/ws/downloads", get(ws_downloads))
            .route("/jsonrpc", post(handle_aria2))
            .route("/mcp", post(handle_mcp))
            .layer(middleware::from_fn_with_state(
                auth,
                api_key_auth_middleware,
            ))
            .layer(DefaultBodyLimit::max(MAX_HTTP_BODY_BYTES))
            .with_state(state);

        let task = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.wait_for(|&v| v).await;
            })
            .await;
        });

        *guard = Some(RunningServer {
            shutdown_tx,
            task,
            listening_url: listening_url.clone(),
            listening_addr: local_addr,
        });

        Ok(listening_url)
    }

    pub async fn stop(&self) {
        let mut guard = self.lifecycle.lock().await;
        if let Some(mut prev) = guard.take() {
            let _ = prev.shutdown_tx.send(true);
            if tokio::time::timeout(Duration::from_secs(3), &mut prev.task)
                .await
                .is_err()
            {
                prev.task.abort();
                let _ = prev.task.await;
            }
        }
    }
}

async fn serve_index_html() -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'self'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; connect-src 'self' ws: wss:; frame-ancestors 'none'",
        ),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    (headers, Html(INDEX_HTML)).into_response()
}

async fn list_downloads(State(st): State<Arc<WebAppState>>) -> Response {
    let items = match st.repo.get_all_summaries().await {
        Ok(i) => i,
        Err(e) => return map_core_error(e),
    };
    let snapshots = st.engine.active_snapshots();
    let active: HashMap<&str, &DownloadProgressSnapshot> = snapshots
        .iter()
        .map(|s| (s.download_id.as_str(), s))
        .collect();

    let dto: Vec<_> = items
        .into_iter()
        .map(|d| {
            let snap = active.get(d.id.as_str()).copied();
            json!({
                "id": d.id,
                "filename": d.filename,
                "url": d.url,
                "status": format!("{:?}", snap.map(|s| s.status).unwrap_or(d.status)),
                "totalBytes": snap.map(|s| s.total_bytes).unwrap_or(d.total_bytes),
                "downloadedBytes": snap.map(|s| s.downloaded_bytes).unwrap_or(d.downloaded_bytes),
                "speedBps": snap.map(|s| s.speed_bytes_per_second).unwrap_or(0.0),
                "category": d.category
            })
        })
        .collect();

    (StatusCode::OK, Json(dto)).into_response()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddDownloadRemoteDto {
    url: String,
    filename: Option<String>,
    save_directory: Option<String>,
    #[serde(default)]
    max_connections: i32,
}

async fn add_download(
    State(st): State<Arc<WebAppState>>,
    Json(body): Json<AddDownloadRemoteDto>,
) -> Response {
    let trimmed = body.url.trim();
    let Ok(uri) = Url::parse(trimmed) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Valid absolute URL required." })),
        )
            .into_response();
    };
    if !is_allowed_remote_scheme(uri.scheme()) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Only http, https, ftp, ftps, and sftp URLs are allowed." })),
        )
            .into_response();
    }
    if is_blocked_metadata_url(&uri) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Link-local/metadata and unspecified target addresses are blocked." })),
        )
            .into_response();
    }

    let settings = st.settings.read().clone();
    let raw_name = body
        .filename
        .as_deref()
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
    let cat = match st
        .categorizer
        .resolve(&filename, uri.as_str(), default_root)
        .await
    {
        Ok(c) => c,
        Err(e) => return map_core_error(e),
    };

    let mut target_dir = cat.target_directory;
    if let Some(req_dir) = body
        .save_directory
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        match try_resolve_allowed_save_directory(
            &settings.default_download_directory,
            Some(req_dir),
        ) {
            Ok(safe) => target_dir = safe,
            Err(msg) => {
                return (StatusCode::BAD_REQUEST, Json(json!({ "error": msg }))).into_response();
            }
        }
    }

    let max_conn = if body.max_connections > 0 {
        body.max_connections.clamp(1, 48)
    } else {
        settings.default_max_connections
    };

    match st
        .engine
        .enqueue(DownloadRequest {
            url: uri.to_string(),
            save_directory: target_dir,
            filename: Some(filename),
            category: Some(cat.category_name),
            max_connections: Some(max_conn),
            auto_start: true,
            ..Default::default()
        })
        .await
    {
        Ok(created) => (
            StatusCode::CREATED,
            Json(json!({ "id": created.id, "filename": created.filename })),
        )
            .into_response(),
        Err(e) => map_core_error(e),
    }
}

async fn pause_download(
    State(st): State<Arc<WebAppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match st.engine.pause(&id).await {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "id": id, "status": "Paused" })),
        )
            .into_response(),
        Err(e) => map_core_error(e),
    }
}

async fn resume_download(
    State(st): State<Arc<WebAppState>>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match st.engine.resume(&id).await {
        Ok(()) => (
            StatusCode::OK,
            Json(json!({ "id": id, "status": "Resumed" })),
        )
            .into_response(),
        Err(e) => map_core_error(e),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteQuery {
    #[serde(default)]
    delete_files: bool,
}

async fn delete_download(
    State(st): State<Arc<WebAppState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<DeleteQuery>,
) -> Response {
    let _ = st.engine.cancel(&id, q.delete_files).await;
    match st.repo.delete(&id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => map_core_error(e),
    }
}

async fn get_stats(State(st): State<Arc<WebAppState>>) -> Response {
    let snapshots = st.engine.active_snapshots();
    let total_count = st
        .repo
        .get_all_summaries()
        .await
        .map(|v| v.len())
        .unwrap_or(0);
    let agg_speed: f64 = snapshots.iter().map(|s| s.speed_bytes_per_second).sum();
    let settings = st.settings.read().clone();

    (
        StatusCode::OK,
        Json(json!({
            "activeCount": snapshots.len(),
            "totalCount": total_count,
            "aggregateSpeedBps": agg_speed,
            "powerProfile": format!("{:?}", st.eco_power.current_profile()),
            "aria2RpcEnabled": settings.enable_aria2_rpc,
            "mcpServerEnabled": settings.enable_mcp_server
        })),
    )
        .into_response()
}

async fn ws_downloads(ws: WebSocketUpgrade, State(st): State<Arc<WebAppState>>) -> Response {
    let Ok(permit) = Arc::clone(&st.ws_semaphore).try_acquire_owned() else {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(json!({ "error": "Too many concurrent WebSocket connections." })),
        )
            .into_response();
    };
    ws.on_upgrade(move |socket| handle_ws_client(socket, st, permit))
}

async fn handle_ws_client(
    mut socket: WebSocket,
    st: Arc<WebAppState>,
    _permit: OwnedSemaphorePermit,
) {
    let mut rx = st.engine.subscribe_snapshots();
    let mut shutdown_rx = st.shutdown_rx.clone();
    let mut last_sent = Instant::now() - Duration::from_secs(1);

    let initial = st.engine.active_snapshots();
    if let Ok(payload) = serde_json::to_string(&json!({
        "type": "snapshot",
        "activeDownloadCount": initial.len(),
        "aggregateSpeedBytesPerSecond": initial.iter().map(|i| i.speed_bytes_per_second).sum::<f64>(),
        "items": initial
    })) {
        if tokio::time::timeout(WS_SEND_TIMEOUT, socket.send(Message::Text(payload)))
            .await
            .is_err()
        {
            return;
        }
    }

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    let _ = socket.close().await;
                    break;
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(Message::Ping(p))) => {
                        if tokio::time::timeout(WS_SEND_TIMEOUT, socket.send(Message::Pong(p))).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
            snap_res = rx.recv() => {
                match snap_res {
                    Ok(snap) => {
                        if last_sent.elapsed() < Duration::from_millis(500) {
                            continue;
                        }
                        last_sent = Instant::now();
                        if let Ok(payload) = serde_json::to_string(&json!({
                            "type": "snapshot",
                            "activeDownloadCount": snap.active_download_count,
                            "aggregateSpeedBytesPerSecond": snap.aggregate_speed_bytes_per_second,
                            "items": snap.items
                        })) {
                            match tokio::time::timeout(WS_SEND_TIMEOUT, socket.send(Message::Text(payload))).await {
                                Ok(Ok(())) => {}
                                _ => break,
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    }
}

async fn handle_aria2(
    State(st): State<Arc<WebAppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    header_auth: Option<Extension<ApiKeyAuthenticated>>,
    body: Bytes,
) -> Response {
    st.aria2
        .handle(&body, header_auth.is_some(), addr.ip())
        .await
}

async fn handle_mcp(State(st): State<Arc<WebAppState>>, body: Bytes) -> Response {
    st.mcp.handle(&body).await
}
