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
