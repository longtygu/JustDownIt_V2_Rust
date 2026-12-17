//! Command-line interface built into `jdi-native-host` so scripts and power users can control
//! JustDownIt V2 directly over Local OS IPC (`add`, `list`, `get`, `wait`, `pause`, `resume`,
//! `remove`, `queues`, `limit`, `stats`, `open`). Exit codes: 0 = ok, 1 = app error, 2 = usage.

use std::io::Write;
use std::time::Duration;

use serde_json::{json, Value};

use crate::mcp_stdio::wait_for_download_id;
use crate::LocalIpcBridge;

pub fn is_cli_subcommand(arg: &str) -> bool {
    matches!(
        arg,
        "add"
            | "list"
            | "get"
            | "wait"
            | "pause"
            | "resume"
            | "remove"
            | "queues"
            | "limit"
            | "stats"
            | "open"
            | "help"
            | "--help"
            | "-h"
            | "--version"
            | "-V"
    )
}

pub fn parse_rate_bytes_per_sec(raw: &str) -> Option<u64> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() || s == "0" || s == "off" || s == "unlimited" {
        return Some(0);
    }
    let (num_str, mult) = if let Some(v) = s.strip_suffix("gb").or_else(|| s.strip_suffix('g')) {
        (v, 1024 * 1024 * 1024)
    } else if let Some(v) = s.strip_suffix("mb").or_else(|| s.strip_suffix('m')) {
        (v, 1024 * 1024)
    } else if let Some(v) = s.strip_suffix("kb").or_else(|| s.strip_suffix('k')) {
        (v, 1024)
    } else if let Some(v) = s.strip_suffix('b') {
        (v, 1)
    } else {
        (s.as_str(), 1)
    };
    let n: f64 = num_str.trim().parse().ok()?;
    if !n.is_finite() || n < 0.0 {
        return None;
    }
    Some((n * (mult as f64)).round() as u64)
}

pub fn run_cli<W: Write>(args: &[String], out: &mut W, bridge: &LocalIpcBridge) -> i32 {
    let Some(cmd) = args.first().map(String::as_str) else {
        print_help(out);
        return 2;
    };
    let as_json = args.iter().any(|a| a == "--json");
    let rest = &args[1..];

    match cmd {
        "help" | "--help" | "-h" => {
            print_help(out);
            0
        }
        "--version" | "-V" => {
            let _ = writeln!(out, "jdi-native-host {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "open" => emit_response(bridge, json!({ "type": "show_main" }), as_json, out),
        "stats" => emit_response(bridge, json!({ "type": "ctl_stats" }), as_json, out),
        "queues" => emit_response(bridge, json!({ "type": "ctl_queues" }), as_json, out),
        "limit" => {
            let Some(rate_str) = rest.iter().find(|a| !a.starts_with('-')) else {
                let _ = writeln!(
                    out,
                    "Usage: jdi-native-host limit <rate|off> (e.g. 2M, 500K, off)"
                );
                return 2;
            };
            let Some(bps) = parse_rate_bytes_per_sec(rate_str) else {
                let _ = writeln!(out, "Invalid speed rate: '{rate_str}'");
                return 2;
            };
            emit_response(
                bridge,
                json!({ "type": "ctl_limit", "bytesPerSec": bps }),
                as_json,
                out,
            )
        }
        "list" => {
            let status = flag_value(rest, "--status");
            let search = flag_value(rest, "--search");
            let limit = flag_value(rest, "--limit").and_then(|s| s.parse::<u64>().ok());
            emit_response(
                bridge,
                json!({ "type": "ctl_list", "status": status, "search": search, "limit": limit }),
                as_json,
                out,
            )
        }
        "get" => {
            let Some(id) = rest.iter().find(|a| !a.starts_with('-')) else {
                let _ = writeln!(out, "Usage: jdi-native-host get <id> [--json]");
                return 2;
            };
            emit_response(bridge, json!({ "type": "ctl_get", "id": id }), as_json, out)
        }
        "wait" => {
            let Some(id) = rest.iter().find(|a| !a.starts_with('-')) else {
                let _ = writeln!(
                    out,
                    "Usage: jdi-native-host wait <id> [--timeout <secs>] [--json]"
                );
                return 2;
            };
            let timeout = flag_value(rest, "--timeout")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(600)
                .clamp(1, 1800);
            let (is_err, val) = wait_for_download_id(bridge, id, Duration::from_secs(timeout));
            let _ = writeln!(out, "{}", format_value(&val, as_json));
            if is_err {
                1
            } else {
                0
            }
        }
        "pause" | "resume" => {
            let all = rest.iter().any(|a| a == "--all");
            let ids: Vec<String> = rest
                .iter()
                .filter(|a| !a.starts_with('-'))
                .cloned()
                .collect();
            if !all && ids.is_empty() {
                let _ = writeln!(out, "Usage: jdi-native-host {cmd} <id>... | --all");
                return 2;
            }
            let msg_type = if cmd == "pause" {
                "ctl_pause"
            } else {
                "ctl_resume"
            };
            let payload = if all {
                json!({ "type": msg_type })
            } else {
                json!({ "type": msg_type, "ids": ids })
            };
            emit_response(bridge, payload, as_json, out)
        }
        "remove" => {
            let ids: Vec<String> = rest
                .iter()
                .filter(|a| !a.starts_with('-'))
                .cloned()
                .collect();
            if ids.is_empty() {
                let _ = writeln!(out, "Usage: jdi-native-host remove <id>...");
                return 2;
            }
            emit_response(
                bridge,
                json!({ "type": "ctl_remove", "ids": ids }),
                as_json,
                out,
            )
        }
        "add" => {
            let folder = flag_value(rest, "--folder");
            let name = flag_value(rest, "--name");
            let queue = flag_value(rest, "--queue");
            let later = rest.iter().any(|a| a == "--later");
            let wait = rest.iter().any(|a| a == "--wait");
            let urls = positional_args(rest, &["--folder", "--name", "--queue"]);
            if urls.is_empty() {
                let _ = writeln!(
                    out,
                    "Usage: jdi-native-host add <url>... [--folder <dir>] [--name <file>] [--queue <id>] [--later] [--wait] [--json]"
                );
                return 2;
            }
            let mut exit_code = 0;
            for url in urls {
                let raw = bridge.send_and_receive(
                    &json!({
                        "type": "ctl_add",
                        "url": url,
                        "saveDirectory": folder,
                        "filename": name,
                        "queueId": queue,
                        "autoStart": !later,
                    })
                    .to_string(),
                );
                let parsed: Value = serde_json::from_str(&raw)
                    .unwrap_or_else(|_| json!({ "ok": false, "message": raw }));
                let ok = parsed.get("ok").and_then(Value::as_bool).unwrap_or(false);
                if !ok {
                    let _ = writeln!(out, "{}", format_value(&parsed, as_json));
                    exit_code = 1;
                    continue;
                }
                if wait {
                    if let Some(id) = parsed.get("downloadId").and_then(Value::as_str) {
                        let (is_err, done) =
                            wait_for_download_id(bridge, id, Duration::from_secs(1800));
                        let _ = writeln!(out, "{}", format_value(&done, as_json));
                        if is_err {
                            exit_code = 1;
                        }
                        continue;
                    }
                }
                let _ = writeln!(out, "{}", format_value(&parsed, as_json));
            }
            exit_code
        }
        _ => {
            print_help(out);
            2
        }
    }
}

fn emit_response<W: Write>(
    bridge: &LocalIpcBridge,
    payload: Value,
    as_json: bool,
    out: &mut W,
) -> i32 {
    let raw = bridge.send_and_receive(&payload.to_string());
    let parsed: Value =
        serde_json::from_str(&raw).unwrap_or_else(|_| json!({ "ok": false, "message": raw }));
    let ok = parsed.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let _ = writeln!(out, "{}", format_value(&parsed, as_json));
    if ok {
        0
    } else {
        1
    }
}

fn format_value(v: &Value, as_json: bool) -> String {
    if as_json {
        v.to_string()
    } else {
        serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
    }
}

fn flag_value(args: &[String], flag: &str) -> Option<String> {
    let mut iter = args.iter();
    while let Some(a) = iter.next() {
        if a == flag {
            return iter.next().cloned();
        }
        if let Some(val) = a.strip_prefix(&format!("{flag}=")) {
            return Some(val.to_string());
        }
    }
    None
}

fn positional_args(args: &[String], value_flags: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for a in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if value_flags.iter().any(|f| a == f) {
            skip_next = true;
            continue;
        }
        if a.starts_with('-') {
            continue;
        }
        out.push(a.clone());
    }
    out
}

fn print_help<W: Write>(out: &mut W) {
    let _ = writeln!(
        out,
        "JustDownIt V2 Native Host, CLI & Stdio MCP Server (v{})\n\n\
         Usage:\n  \
           jdi-native-host                      Browser Native Messaging stdio mode (default)\n  \
           jdi-native-host mcp                  Stdio MCP JSON-RPC 2.0 server for AI agents\n  \
           jdi-native-host add <url>...         Add downloads [--folder --name --queue --later --wait --json]\n  \
           jdi-native-host list                 List downloads [--status --search --limit --json]\n  \
           jdi-native-host get <id>             Inspect one download [--json]\n  \
           jdi-native-host wait <id>            Wait until download finishes [--timeout <secs> --json]\n  \
           jdi-native-host pause <id>...|--all  Pause downloads\n  \
           jdi-native-host resume <id>...|--all Resume downloads\n  \
           jdi-native-host remove <id>...       Remove from list (keeps files on disk)\n  \
           jdi-native-host queues               List download queues\n  \
           jdi-native-host limit <rate|off>     Set global speed limit (e.g. 2M, 500K, off)\n  \
           jdi-native-host stats                Show aggregate statistics\n  \
           jdi-native-host open                 Bring JustDownIt V2 window to front",
        env!("CARGO_PKG_VERSION")
    );
}
