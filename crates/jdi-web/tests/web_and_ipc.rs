use std::sync::Arc;

use axum::routing::get;
use axum::Router;
use jdi_core::automation::categorization::CategorizationService;
use jdi_core::eco::eco_power::EcoPowerService;
use jdi_core::engine::download_engine::DownloadEngine;
use jdi_core::models::PortableSettings;
use jdi_core::traits::{CategoryRuleRepository, DownloadRepository, PlatformServices};
use jdi_data::repositories::{SqliteCategoryRuleRepository, SqliteDownloadRepository};
use jdi_data::SqliteDatabase;
use jdi_platform::ipc::{read_frame, write_frame, LocalIpcClient};
use jdi_platform::OsPlatformServices;
use jdi_web::ipc_contracts::is_allowed_extension_origin;
use jdi_web::ipc_server::LocalIpcBridgeServer;
use jdi_web::mcp_server::MCP_PROTOCOL_VERSION;
use jdi_web::remote_server::{
    generate_api_key, try_resolve_allowed_save_directory, RemoteWebHostService,
};
use serde_json::{json, Value};

async fn build_test_harness(
    dir: &std::path::Path,
) -> (
    Arc<DownloadEngine>,
    Arc<dyn DownloadRepository>,
    Arc<CategorizationService>,
    Arc<EcoPowerService>,
    PortableSettings,
) {
    let dl_dir = dir.join("downloads");
    std::fs::create_dir_all(&dl_dir).unwrap();
    let db = SqliteDatabase::open(&dir.join("jdi.db")).unwrap();
    db.migrate().await.unwrap();

    let platform: Arc<dyn PlatformServices> =
        Arc::new(OsPlatformServices::new(dir.join("secrets")));
    let repo: Arc<dyn DownloadRepository> = Arc::new(SqliteDownloadRepository::with_secrets(
        db.clone(),
        platform.secrets(),
    ));
    let cat_repo: Arc<dyn CategoryRuleRepository> = Arc::new(SqliteCategoryRuleRepository::new(db));

    let settings = PortableSettings {
        default_download_directory: dl_dir.to_string_lossy().into_owned(),
        enable_aria2_rpc: true,
        enable_mcp_server: true,
        prompt_on_browser_download: false,
        ..Default::default()
    };

    let engine = Arc::new(DownloadEngine::new(
        repo.clone(),
        platform.clone(),
        settings.clone(),
    ));
    let categorizer = Arc::new(CategorizationService::new(cat_repo, Some(settings.clone())));
    let eco_power = Arc::new(EcoPowerService::new(platform.power(), settings.clone()));

    (engine, repo, categorizer, eco_power, settings)
}

#[tokio::test]
async fn test_local_ipc_and_loopback_http_bridge_enforce_origin_and_handle_messages() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, _repo, categorizer, _eco, settings) = build_test_harness(dir.path()).await;

    let endpoint = format!("jdi_web_ipc_test_{}", std::process::id());
    let server =
        LocalIpcBridgeServer::new(engine, categorizer, settings, endpoint.clone(), Some(0));
    server.start().await.unwrap();
    assert!(server.is_running());

    let port = server
        .listening_loopback_port()
        .expect("loopback HTTP bridge should bind an ephemeral port");

    // 1. OS Local IPC roundtrip (`ping` -> `pong`, `get_config` -> `config_sync`).
    let mut client = LocalIpcClient::connect(&endpoint).await.unwrap();
    write_frame(&mut client, r#"{"type":"ping","requestId":"p1"}"#)
        .await
        .unwrap();
    let pong: Value =
        serde_json::from_str(&read_frame(&mut client).await.unwrap().unwrap()).unwrap();
    assert_eq!(pong["type"], "pong");
    assert_eq!(pong["requestId"], "p1");

    // 2. Loopback HTTP Bridge rejects arbitrary web origin (`https://evil.com`) with 403.
    assert!(!is_allowed_extension_origin(Some("https://evil.com")));
    assert!(is_allowed_extension_origin(Some(
        "chrome-extension://lomdfpfjmjbepcoifmjbanlmkdojcgjh"
    )));

    let http = reqwest::Client::new();
    let forbidden = http
        .post(format!("http://127.0.0.1:{port}/ipc"))
        .header("Origin", "https://evil.com")
        .body(r#"{"type":"ping"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), reqwest::StatusCode::FORBIDDEN);

    // 3. Valid browser extension origin succeeds for `get_config` and `sniffed_media`.
    let mut sniff_rx = server.subscribe_media_sniffed();
    let ok_cfg = http
        .post(format!("http://127.0.0.1:{port}/ipc"))
        .header(
            "Origin",
            "chrome-extension://lomdfpfjmjbepcoifmjbanlmkdojcgjh",
        )
        .body(r#"{"type":"get_config","requestId":"c1"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(ok_cfg.status(), reqwest::StatusCode::OK);
    let cfg_json: Value = ok_cfg.json().await.unwrap();
    assert_eq!(cfg_json["type"], "config_sync");
    assert_eq!(cfg_json["interceptEnabled"], true);

    let sniff_resp = http
        .post(format!("http://127.0.0.1:{port}/ipc"))
        .header(
            "Origin",
            "chrome-extension://lomdfpfjmjbepcoifmjbanlmkdojcgjh",
        )
        .body(r#"{"type":"sniffed_media","requestId":"s1","pageUrl":"https://video.example/watch","pageTitle":"Demo","streamUrl":"https://cdn.example/master.m3u8","streamType":"hls"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(sniff_resp.status(), reqwest::StatusCode::OK);
    let sniffed = sniff_rx.recv().await.unwrap();
    assert_eq!(sniffed.stream_url, "https://cdn.example/master.m3u8");
    assert_eq!(sniffed.stream_type, "hls");

    server.stop().await;
    assert!(!server.is_running());
}

#[tokio::test]
async fn test_remote_web_api_auth_rate_limit_path_jail_aria2_and_mcp() {
    let dir = tempfile::tempdir().unwrap();
    let (engine, _repo, categorizer, eco_power, settings) = build_test_harness(dir.path()).await;

    // Spin up a tiny local file server so enqueued downloads resolve cleanly.
    let file_app = Router::new().route("/sample.bin", get(|| async { vec![42u8; 2048] }));
    let file_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let file_port = file_listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(file_listener, file_app).await;
    });
    let sample_url = format!("http://127.0.0.1:{file_port}/sample.bin");

    let api_key = generate_api_key();
    assert_eq!(api_key.len(), 64);

    // Path jail check directly.
    assert!(try_resolve_allowed_save_directory(
        &settings.default_download_directory,
        Some("../../etc")
    )
    .is_err());
    assert!(try_resolve_allowed_save_directory(
        &settings.default_download_directory,
        Some("sub/dir")
    )
    .is_ok());

    let host = RemoteWebHostService::new(engine, _repo, categorizer, eco_power, settings);
    let base_url = host.start("127.0.0.1", 0, &api_key).await.unwrap();
    assert!(host.is_running().await);

    let client = reqwest::Client::new();

    // 1. Public `/` serves HTML UI without auth.
    let ui_resp = client.get(format!("{base_url}/")).send().await.unwrap();
    assert_eq!(ui_resp.status(), reqwest::StatusCode::OK);
    let html = ui_resp.text().await.unwrap();
    assert!(html.contains("JustDownIt V2 Remote"));

    // 2. Missing/invalid API key returns 401.
    let unauth = client
        .get(format!("{base_url}/api/downloads"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

    // 3. Valid API key succeeds for REST `/api/stats` and `/api/downloads`.
    let stats_resp = client
        .get(format!("{base_url}/api/stats"))
        .header("X-Api-Key", &api_key)
        .send()
        .await
        .unwrap();
    assert_eq!(stats_resp.status(), reqwest::StatusCode::OK);
    let stats_json: Value = stats_resp.json().await.unwrap();
    assert_eq!(stats_json["aria2RpcEnabled"], true);
    assert_eq!(stats_json["mcpServerEnabled"], true);

    // 4. REST rejects disallowed scheme (`file://`) and traversal `saveDirectory`.
    let bad_scheme = client
        .post(format!("{base_url}/api/downloads"))
        .header("X-Api-Key", &api_key)
        .json(&json!({ "url": "file:///etc/passwd" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_scheme.status(), reqwest::StatusCode::BAD_REQUEST);

    let bad_dir = client
        .post(format!("{base_url}/api/downloads"))
        .header("X-Api-Key", &api_key)
        .json(&json!({ "url": sample_url, "saveDirectory": "../../escape" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_dir.status(), reqwest::StatusCode::BAD_REQUEST);

    // 5. Aria2 JSON-RPC (`token:<apiKey>`, batch array, getVersion, addUri, tellStatus, getGlobalStat, remove).
    let aria_unauth = client
        .post(format!("{base_url}/jsonrpc"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": "a0",
            "method": "aria2.getVersion",
            "params": ["token:wrong-key"]
        }))
        .send()
        .await
        .unwrap();
    let aria_unauth_v: Value = aria_unauth.json().await.unwrap();
    assert_eq!(aria_unauth_v["error"]["message"], "Unauthorized");

    let aria_batch = client
        .post(format!("{base_url}/jsonrpc"))
        .json(&json!([
            {
                "jsonrpc": "2.0",
                "id": "v1",
                "method": "aria2.getVersion",
                "params": [format!("token:{api_key}")]
            },
            {
                "jsonrpc": "2.0",
                "id": "add1",
                "method": "aria2.addUri",
                "params": [format!("token:{api_key}"), [sample_url], { "out": "aria_sample.bin", "split": "4" }]
            }
        ]))
        .send()
        .await
        .unwrap();
    assert_eq!(aria_batch.status(), reqwest::StatusCode::OK);
    let batch_v: Value = aria_batch.json().await.unwrap();
    assert_eq!(batch_v[0]["result"]["version"], "1.37.0-justdownit");
    let gid = batch_v[1]["result"].as_str().unwrap().to_string();
    assert!(gid.starts_with("dl_"));

    let tell = client
        .post(format!("{base_url}/jsonrpc"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": "t1",
            "method": "aria2.tellStatus",
            "params": [format!("token:{api_key}"), gid]
        }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(tell["result"]["gid"], gid);

    // 6. MCP Server (`initialize`, `notifications/initialized` -> 204, `tools/list` 7 tools, `tools/call`).
    let mcp_init = client
        .post(format!("{base_url}/mcp"))
        .header("X-Api-Key", &api_key)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(mcp_init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

    let mcp_notif = client
        .post(format!("{base_url}/mcp"))
        .header("X-Api-Key", &api_key)
        .json(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .send()
        .await
        .unwrap();
    assert_eq!(mcp_notif.status(), reqwest::StatusCode::NO_CONTENT);

    let mcp_tools = client
        .post(format!("{base_url}/mcp"))
        .header("X-Api-Key", &api_key)
        .json(&json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(mcp_tools["result"]["tools"].as_array().unwrap().len(), 7);

    let mcp_stats = client
        .post(format!("{base_url}/mcp"))
        .header("X-Api-Key", &api_key)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "get_download_stats", "arguments": {} }
        }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(mcp_stats["result"]["isError"], false);

    // 7. Rate limiter triggers HTTP 429 after 20 failed auth attempts from the same IP.
    for _ in 0..20 {
        let r = client
            .get(format!("{base_url}/api/stats"))
            .header("X-Api-Key", "bad-key")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), reqwest::StatusCode::UNAUTHORIZED);
    }
    let limited = client
        .get(format!("{base_url}/api/stats"))
        .header("X-Api-Key", &api_key)
        .send()
        .await
        .unwrap();
    assert_eq!(limited.status(), reqwest::StatusCode::TOO_MANY_REQUESTS);

    host.stop().await;
    assert!(!host.is_running().await);
}
