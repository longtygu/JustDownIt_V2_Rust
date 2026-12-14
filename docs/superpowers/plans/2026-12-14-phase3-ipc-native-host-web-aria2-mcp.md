# Phase 3 Implementation Plan: Local IPC, `jdi-native-host`, Browser Installer & `jdi-web`

**Goal:** Build the complete browser integration stack and remote/automation API layer 1:1 with JustDownIt v0.2.7 across Windows, Linux, and macOS:
1. Cross-OS Browser Native Messaging Auto-Installer (`jdi-platform::browser_installer`).
2. Ultra-lightweight standalone `jdi-native-host` binary (< 2 MB, `#![forbid(unsafe_code)]`, zero heavy deps) bridging browser stdin/stdout <-> local IPC with `--minimized` auto-launch.
3. `jdi-web` (`#![forbid(unsafe_code)]`):
   - `LocalIpcBridgeServer`: OS Named Pipe / Unix Socket listener + `127.0.0.1:17891/ipc` Loopback HTTP Bridge with strict extension `Origin` allowlist.
   - `RemoteWebHostService`: opt-in LAN Web UI (`0.0.0.0:17890`), constant-time `X-Api-Key` (`subtle`) + 20/min per-IP `429` rate limiter, REST `/api/downloads` & `/api/stats`, live WebSocket `/ws/downloads`, Aria2 JSON-RPC `/jsonrpc` (all 11 methods + batch), and MCP `/mcp` (`2024-11-05`, all 7 tools).

## Tasks
1. **Task 1 — `jdi-platform::browser_installer`**: Manifest builders, extension directory sync, Chrome/Edge/Brave/Cốc Cốc/Vivaldi/Opera/Firefox detection & registration across Win HKCU, Linux `~/.config`/`~/.mozilla`, macOS `~/Library/Application Support`.
2. **Task 2 — `jdi-native-host`**: 4-byte LE stdin/stdout framing, direct Named Pipe / Unix socket transport without pulling `jdi-core`, `--minimized` desktop auto-launch + 5s retry, integration tests against `LocalIpcListener`.
3. **Task 3 — `jdi-web` Local IPC & Loopback Bridge**: `ipc_contracts.rs` + `ipc_server.rs` (`ping`, `get_config`, `add_download`, `download_media`, `sniffed_media`, strict `Origin` allowlist).
4. **Task 4 — `jdi-web` Remote LAN Web Server, Aria2 JSON-RPC & MCP**: `auth.rs`, `web_ui.rs`, `aria2_rpc.rs`, `mcp_server.rs`, `remote_server.rs` + comprehensive integration tests.
5. **Phase 3 Whole-Branch Review & Hardening**: Fresh `pro` subagent review + single TDD hardening pass.
