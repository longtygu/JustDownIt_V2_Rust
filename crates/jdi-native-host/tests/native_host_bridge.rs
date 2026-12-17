use std::io::Cursor;

use jdi_native_host::{read_frame, run_stdio_loop, write_frame, LocalIpcBridge};
use jdi_platform::ipc::{
    read_frame as async_read_frame, write_frame as async_write_frame, LocalIpcListener,
};

#[tokio::test]
async fn test_native_host_bridges_stdio_frames_to_local_ipc_listener() {
    let endpoint = format!("jdi_nh_test_{}", std::process::id());
    let listener = LocalIpcListener::bind(&endpoint).unwrap();

    let server = tokio::spawn(async move {
        let mut stream = listener.accept().await.unwrap();
        let req = async_read_frame(&mut stream).await.unwrap().unwrap();
        assert!(req.contains("\"ping\""));
        async_write_frame(&mut stream, r#"{"type":"pong","version":"1.0.0"}"#)
            .await
            .unwrap();
    });

    // Encode a Chrome/Firefox Native Messaging stdin frame.
    let mut stdin_bytes = Vec::new();
    write_frame(&mut stdin_bytes, r#"{"type":"ping","requestId":"r1"}"#).unwrap();

    let ep_clone = endpoint.clone();
    let stdout_bytes = tokio::task::spawn_blocking(move || {
        let mut input = Cursor::new(stdin_bytes);
        let mut output = Vec::new();
        let bridge = LocalIpcBridge::new(ep_clone, false);
        run_stdio_loop(&mut input, &mut output, &bridge).unwrap();
        output
    })
    .await
    .unwrap();

    server.await.unwrap();

    let mut out_cursor = Cursor::new(stdout_bytes);
    let reply = read_frame(&mut out_cursor).unwrap().unwrap();
    assert!(reply.contains("\"pong\""));
    assert!(reply.contains("1.0.0"));
}

#[test]
fn test_native_host_returns_pipe_unavailable_json_when_desktop_offline() {
    let bridge = LocalIpcBridge::new("jdi_nonexistent_endpoint_xyz_999", false);
    let resp = bridge.send_and_receive(r#"{"type":"ping"}"#);
    assert!(resp.contains("PIPE_UNAVAILABLE"));
}

#[tokio::test]
async fn test_stdio_mcp_server_and_cli_over_local_ipc() {
    use jdi_native_host::cli::{parse_rate_bytes_per_sec, run_cli};
    use jdi_native_host::mcp_stdio::run_mcp_stdio;
    use serde_json::Value;

    assert_eq!(parse_rate_bytes_per_sec("2M"), Some(2 * 1024 * 1024));
    assert_eq!(parse_rate_bytes_per_sec("500K"), Some(500 * 1024));
    assert_eq!(parse_rate_bytes_per_sec("off"), Some(0));
    assert_eq!(parse_rate_bytes_per_sec("invalid"), None);

    let endpoint = format!("jdi_nh_mcp_{}", std::process::id());
    let listener = LocalIpcListener::bind(&endpoint).unwrap();

    // Mock desktop Local IPC answering two requests (1 MCP tool call + 1 CLI command).
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let mut stream = listener.accept().await.unwrap();
            let req = async_read_frame(&mut stream).await.unwrap().unwrap();
            let parsed: Value = serde_json::from_str(&req).unwrap();
            let reply = match parsed["type"].as_str().unwrap_or("") {
                "ctl_stats" => {
                    r#"{"type":"ctl_result","ok":true,"stats":{"totalDownloads":3,"activeDownloads":1}}"#
                }
                "ctl_limit" => r#"{"type":"ctl_result","ok":true,"bytesPerSec":2097152}"#,
                _ => r#"{"type":"ack","ok":true}"#,
            };
            async_write_frame(&mut stream, reply).await.unwrap();
        }
    });

    let ep_clone = endpoint.clone();
    let (mcp_out, cli_out, cli_code) = tokio::task::spawn_blocking(move || {
        let bridge = LocalIpcBridge::new(ep_clone, false);

        // 1. Stdio MCP: initialize -> tools/list -> tools/call get_statistics
        let mcp_in = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_statistics","arguments":{}}}"#,
            "\n"
        );
        let mut cursor = Cursor::new(mcp_in.as_bytes());
        let mut out_buf = Vec::new();
        run_mcp_stdio(&mut cursor, &mut out_buf, &bridge).unwrap();

        // 2. CLI: limit 2M --json
        let mut cli_buf = Vec::new();
        let code = run_cli(
            &["limit".into(), "2M".into(), "--json".into()],
            &mut cli_buf,
            &bridge,
        );
        (
            String::from_utf8(out_buf).unwrap(),
            String::from_utf8(cli_buf).unwrap(),
            code,
        )
    })
    .await
    .unwrap();

    server.await.unwrap();

    let lines: Vec<Value> = mcp_out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3); // notifications/initialized emits no response
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "justdownit-v2");
    assert!(lines[1]["result"]["tools"].as_array().unwrap().len() >= 10);
    assert_eq!(lines[2]["result"]["isError"], false);
    assert!(lines[2]["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("totalDownloads"));

    assert_eq!(cli_code, 0);
    assert!(cli_out.contains("2097152"));
}
