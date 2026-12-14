use std::collections::HashMap;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use jdi_core::models::{PortableSettings, ProxyConfig, ProxyType};
use jdi_core::protocols::debrid::DebridService;
use jdi_core::protocols::ftp::{parse_ftp_target, FtpProtocolHandler};
use jdi_core::protocols::sftp::{parse_sftp_target, SftpProtocolHandler};
use jdi_core::protocols::tls_impersonation::{build_curl_stdin_config, TlsImpersonationService};
use serde_json::json;

#[tokio::test]
async fn test_debrid_real_debrid_unrestrict_and_verify_account() {
    #[derive(Clone)]
    struct MockState {
        expected_key: String,
    }

    async fn handle_user(State(st): State<MockState>, headers: HeaderMap) -> impl IntoResponse {
        let auth = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if auth != format!("Bearer {}", st.expected_key) {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "bad_token" })),
            )
                .into_response();
        }
        Json(json!({
            "username": "longtygu",
            "type": "premium"
        }))
        .into_response()
    }

    async fn handle_unrestrict(
        State(st): State<MockState>,
        headers: HeaderMap,
    ) -> impl IntoResponse {
        let auth = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        if auth != format!("Bearer {}", st.expected_key) {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "bad_token" })),
            )
                .into_response();
        }
        Json(json!({
            "download": "https://cdn.real-debrid.com/d/ABC/movie.mkv",
            "filename": "movie.mkv",
            "filesize": 1073741824i64
        }))
        .into_response()
    }

    let app = Router::new()
        .route("/rest/1.0/user", get(handle_user))
        .route("/rest/1.0/unrestrict/link", post(handle_unrestrict))
        .with_state(MockState {
            expected_key: "rd-secret-key".to_string(),
        });

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let settings = PortableSettings {
        enable_debrid: true,
        debrid_provider: "RealDebrid".to_string(),
        debrid_api_key: "rd-secret-key".to_string(),
        ..Default::default()
    };

    let svc = DebridService::with_base_url_override(
        settings,
        format!("http://127.0.0.1:{}", addr.port()),
    );
    assert!(svc.is_configured());

    let account = svc
        .verify_account("RealDebrid", "rd-secret-key")
        .await
        .unwrap();
    assert!(account.is_valid);
    assert_eq!(account.username.as_deref(), Some("longtygu"));
    assert_eq!(account.account_type.as_deref(), Some("premium"));

    let unrestricted = svc
        .unrestrict_link("https://hoster.example.com/file/123")
        .await
        .unwrap()
        .expect("expected unrestricted link");
    assert_eq!(
        unrestricted.direct_url,
        "https://cdn.real-debrid.com/d/ABC/movie.mkv"
    );
    assert_eq!(unrestricted.filename.as_deref(), Some("movie.mkv"));
    assert_eq!(unrestricted.file_size_bytes, Some(1_073_741_824));
}

#[test]
fn test_tls_impersonation_feeds_secrets_via_stdin_config_never_cli_args() {
    let mut headers = HashMap::new();
    headers.insert("Authorization".to_string(), "Bearer top-secret".to_string());
    headers.insert("X-Custom".to_string(), "value".to_string());

    let proxy = ProxyConfig {
        proxy_type: ProxyType::Socks5,
        host: "127.0.0.1".to_string(),
        port: 1080,
        username: Some("proxyuser".to_string()),
        password: Some("proxypass".to_string()),
    };

    let cfg = build_curl_stdin_config(
        "https://protected.example.com/file.bin",
        std::path::Path::new("/tmp/file.bin.jdi.part"),
        &headers,
        Some("sid=cookie-secret"),
        Some(&proxy),
    )
    .unwrap();

    assert!(cfg.contains("url = \"https://protected.example.com/file.bin\""));
    assert!(cfg.contains("Authorization: Bearer top-secret"));
    assert!(cfg.contains("cookie = \"sid=cookie-secret\""));
    assert!(cfg.contains("proxy = \"socks5h://127.0.0.1:1080\""));
    assert!(cfg.contains("proxy-user = \"proxyuser:proxypass\""));

    let svc = TlsImpersonationService::new(PortableSettings::default());
    // Default test environment without curl-impersonate binary reports cleanly.
    let _ = svc.resolve_executable_path();
}

#[test]
fn test_ftp_and_sftp_url_target_parsing() {
    let ftp = parse_ftp_target("ftps://alice:s3cr3t@ftp.example.com:2121/pub/release.zip").unwrap();
    assert!(ftp.use_tls);
    assert_eq!(ftp.host, "ftp.example.com");
    assert_eq!(ftp.port, 2121);
    assert_eq!(ftp.username, "alice");
    assert_eq!(ftp.password, "s3cr3t");
    assert_eq!(ftp.remote_path, "/pub/release.zip");
    assert!(FtpProtocolHandler::can_handle(
        "ftp://ftp.example.com/a.bin"
    ));
    assert!(FtpProtocolHandler::can_handle(
        "ftps://ftp.example.com/a.bin"
    ));
    assert!(!FtpProtocolHandler::can_handle("https://example.com/a.bin"));

    let sftp = parse_sftp_target("sftp://bob:pw@ssh.example.com/var/data/dump.tar.gz").unwrap();
    assert_eq!(sftp.host, "ssh.example.com");
    assert_eq!(sftp.port, 22);
    assert_eq!(sftp.username, "bob");
    assert_eq!(sftp.password.as_deref(), Some("pw"));
    assert_eq!(sftp.remote_path, "/var/data/dump.tar.gz");
    assert!(SftpProtocolHandler::can_handle(
        "sftp://ssh.example.com/a.bin"
    ));
    assert!(!SftpProtocolHandler::can_handle("http://example.com/a.bin"));
}
