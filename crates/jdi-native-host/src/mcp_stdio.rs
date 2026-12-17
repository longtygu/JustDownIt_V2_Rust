//! Stdio Model Context Protocol (MCP) JSON-RPC 2.0 server (`jdi-native-host mcp`).
//! Lets AI agents (Claude Desktop, Cursor, VS Code, Windsurf) drive JustDownIt V2 over
//! Local OS IPC with zero open TCP ports, auto-launching the desktop daemon if offline.
//! (Adapted from MIT-licensed Prism Download Manager MCP/CLI UX.)

use std::io::{self, BufRead, Write};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::LocalIpcBridge;

pub const STDIO_MCP_PROTOCOL_VERSION: &str = "2025-03-26";

pub fn run_mcp_stdio<R: BufRead, W: Write>(
    input: &mut R,
    output: &mut W,
    bridge: &LocalIpcBridge,
) -> io::Result<()> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = input.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            let err = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": "Parse error" }
            });
            writeln!(output, "{err}")?;
            output.flush()?;
            continue;
        };

        if let Some(resp) = handle_mcp_request(&req, bridge) {
            writeln!(output, "{resp}")?;
            output.flush()?;
        }
    }
    Ok(())
}

pub fn handle_mcp_request(req: &Value, bridge: &LocalIpcBridge) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();

    // JSON-RPC notifications (no `id`) receive no response.
    if id.is_none() && method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap_or(Value::Null);

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": STDIO_MCP_PROTOCOL_VERSION,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": {
                    "name": "justdownit-v2",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        })),

        "ping" => Some(json!({ "jsonrpc": "2.0", "id": id, "result": {} })),

        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": mcp_tool_definitions() }
        })),

        "tools/call" => {
            let params = req.get("params").cloned().unwrap_or(Value::Null);
            let tool = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (is_error, payload) = execute_mcp_tool(tool, &args, bridge);
            Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": payload.to_string() }],
                    "isError": is_error
                }
            }))
        }

        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("Method not found: {method}") }
        })),
    }
}

pub fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "add_download",
            "description": "Add a file URL, video page URL, magnet link, or local .torrent path to JustDownIt V2.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "Download URL or magnet link" },
                    "folder": { "type": "string", "description": "Optional save directory" },
                    "filename": { "type": "string", "description": "Optional file name" },
                    "queue": { "type": "string", "description": "Optional queue ID" },
                    "start": { "type": "boolean", "description": "Start immediately (default true)" }
                },
                "required": ["url"]
            }
        },
        {
            "name": "list_downloads",
            "description": "List downloads in JustDownIt V2 filtered by status or search query.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "status": { "type": "string", "enum": ["all", "active", "unfinished", "completed", "paused", "queued", "failed", "seeding"] },
                    "search": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 500 }
                }
            }
        },
        {
            "name": "get_download",
            "description": "Get live status, speed, ETA, and file path for a single download ID.",
            "inputSchema": {
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"]
            }
        },
        {
            "name": "wait_for_download",
            "description": "Wait until a download finishes, fails, or pauses (up to 1800 seconds).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string" },
                    "timeoutSeconds": { "type": "integer", "minimum": 1, "maximum": 1800 }
                },
                "required": ["id"]
            }
        },
        {
            "name": "pause_downloads",
            "description": "Pause specific download IDs, or pause all active downloads when ids is omitted.",
            "inputSchema": {
                "type": "object",
                "properties": { "ids": { "type": "array", "items": { "type": "string" } } }
            }
        },
        {
            "name": "resume_downloads",
            "description": "Resume specific download IDs, or resume all paused downloads when ids is omitted.",
            "inputSchema": {
                "type": "object",
                "properties": { "ids": { "type": "array", "items": { "type": "string" } } }
            }
        },
        {
            "name": "remove_downloads",
            "description": "Remove download entries from the list (never deletes files on disk).",
            "inputSchema": {
                "type": "object",
                "properties": { "ids": { "type": "array", "items": { "type": "string" } } },
                "required": ["ids"]
            }
        },
        {
            "name": "list_queues",
            "description": "List configured download queues and schedules.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "set_speed_limit",
            "description": "Set global download speed limit in bytes/sec (0 = unlimited).",
            "inputSchema": {
                "type": "object",
                "properties": { "bytesPerSec": { "type": "integer", "minimum": 0 } },
                "required": ["bytesPerSec"]
            }
        },
        {
            "name": "get_statistics",
            "description": "Return aggregate download counts, bytes transferred, and live speed.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "show_justdownit",
            "description": "Bring the JustDownIt V2 desktop window to the foreground.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

fn call_ipc(bridge: &LocalIpcBridge, payload: Value) -> (bool, Value) {
    let raw = bridge.send_and_receive(&payload.to_string());
    match serde_json::from_str::<Value>(&raw) {
        Ok(v) => {
            let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);
            (!ok, v)
        }
        Err(_) => (
            true,
            json!({ "ok": false, "message": format!("Invalid IPC response: {raw}") }),
        ),
    }
}

fn execute_mcp_tool(tool: &str, args: &Value, bridge: &LocalIpcBridge) -> (bool, Value) {
    match tool {
        "add_download" => call_ipc(
            bridge,
            json!({
                "type": "ctl_add",
                "url": args.get("url").and_then(Value::as_str).unwrap_or(""),
                "saveDirectory": args.get("folder").and_then(Value::as_str),
                "filename": args.get("filename").and_then(Value::as_str),
                "queueId": args.get("queue").and_then(Value::as_str),
                "autoStart": args.get("start").and_then(Value::as_bool).unwrap_or(true),
            }),
        ),
        "list_downloads" => call_ipc(
            bridge,
            json!({
                "type": "ctl_list",
                "status": args.get("status").and_then(Value::as_str),
                "search": args.get("search").and_then(Value::as_str),
                "limit": args.get("limit").and_then(Value::as_u64),
            }),
        ),
        "get_download" => call_ipc(
            bridge,
            json!({
                "type": "ctl_get",
                "id": args.get("id").and_then(Value::as_str).unwrap_or(""),
            }),
        ),
        "wait_for_download" => {
            let Some(id) = args
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            else {
                return (true, json!({ "ok": false, "message": "Missing id" }));
            };
            let timeout = args
                .get("timeoutSeconds")
                .and_then(Value::as_u64)
                .unwrap_or(600)
                .clamp(1, 1800);
            wait_for_download_id(bridge, id, Duration::from_secs(timeout))
        }
        "pause_downloads" => call_ipc(
            bridge,
            json!({ "type": "ctl_pause", "ids": args.get("ids") }),
        ),
        "resume_downloads" => call_ipc(
            bridge,
            json!({ "type": "ctl_resume", "ids": args.get("ids") }),
        ),
        "remove_downloads" => call_ipc(
            bridge,
            json!({ "type": "ctl_remove", "ids": args.get("ids") }),
        ),
        "list_queues" => call_ipc(bridge, json!({ "type": "ctl_queues" })),
        "set_speed_limit" => call_ipc(
            bridge,
            json!({
                "type": "ctl_limit",
                "bytesPerSec": args.get("bytesPerSec").and_then(Value::as_u64).unwrap_or(0)
            }),
        ),
        "get_statistics" => call_ipc(bridge, json!({ "type": "ctl_stats" })),
        "show_justdownit" => call_ipc(bridge, json!({ "type": "show_main" })),
        _ => (
            true,
            json!({ "ok": false, "message": format!("Unknown MCP tool '{tool}'") }),
        ),
    }
}

pub(crate) fn wait_for_download_id(
    bridge: &LocalIpcBridge,
    id: &str,
    timeout: Duration,
) -> (bool, Value) {
    let deadline = Instant::now() + timeout;
    loop {
        let (is_err, val) = call_ipc(bridge, json!({ "type": "ctl_get", "id": id }));
        if is_err {
            return (true, val);
        }
        let status = val
            .get("download")
            .and_then(|d| d.get("status"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if matches!(
            status,
            "Completed" | "Failed" | "Canceled" | "Paused" | "Seeding"
        ) {
            return (status == "Failed" || status == "Canceled", val);
        }
        if Instant::now() >= deadline {
            return (
                true,
                json!({ "ok": false, "message": "Timed out waiting for download", "last": val }),
            );
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}
