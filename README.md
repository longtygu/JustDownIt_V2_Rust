# JustDownIt V2 (Pure Rust)

[![CI](https://github.com/longtygu/JustDownIt_V2_Rust/actions/workflows/ci.yml/badge.svg)](https://github.com/longtygu/JustDownIt_V2_Rust/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

**JustDownIt V2** is a complete 1:1 Pure-Rust rewrite of JustDownIt engineered simultaneously for **Windows, Linux, and macOS** — built for peak disk & network throughput, ultra-low memory footprint, cross-OS visual parity, and strict memory & security hardening.

---

## Highlights

- **Adaptive Multi-Segment Engine (`jdi-core`)**:
  - Dynamic **512 KiB work-stealing** segment scheduler with ACK-paced slow-start (`1 -> 2 -> 4 -> ... -> 32` connections), per-host rate-limit auto-capping, multi-IP DNS rotation, and multi-mirror byte verification.
  - **Zero-Merge Sparse Disk Writer** (`pread`/`pwrite` on Unix, `FILE_FLAG_OVERLAPPED` + `FSCTL_SET_SPARSE` on Windows) + **Disk Backpressure Controller** (strict RAM cap preventing OOM on slow HDDs/USB drives).
  - **64-byte Resume Overlap Verification**, `ETag`/`Last-Modified` validation, and expired-URL **Refresh Address** without losing downloaded chunks.
  - **Remote ZIP Explorer**: inspect and extract single files from massive remote `.zip` archives over HTTP Range requests with CRC-32 & Zip-Bomb protection.
  - **Live Media Preview**: authenticated loopback `HttpPartPreviewServer` with full RFC 9110 suffix range (`bytes=-N`) streaming for watching `.part` videos while downloading.
- **Full Protocol, Media & Automation Suite**:
  - **HTTP/HTTPS** (with bounded HEAD/Range timeouts & one-shot relay bypass for Send Anywhere), **FTP/FTPS** (strict `rustls` TLS — zero plaintext downgrade), **SFTP** (`russh`), **BitTorrent / Magnet / local `.torrent`** (`librqbit`), opt-in **TLS Impersonation**, and opt-in **Debrid** (RealDebrid, AllDebrid, Premiumize, TorBox).
  - **Universal Media Suite**: `yt-dlp` + `ffmpeg` (ephemeral `0600` zeroized cookie files, native audio extraction `mp3`/`flac`/`m4a`/`opus`/`ogg`/`wav`, HLS HTTP 400 resilience, privacy-preserving **SponsorBlock** `SHA-256[:4]` hash-prefix support, and **Embedded Media Stream Resolver** for generic HLS/DASH/JSON-LD/iframe pages).
  - **FFmpeg Media Converter & Shrink-to-Size**: full metadata probe, codec/CRF/resolution/trim controls, plus **2-pass Target-Size Compression** (Discord 10 MB, WhatsApp 16 MB, Email 25 MB, or custom MB) with pre-flight quality grading.
  - **Post-Processing & Windows Security**: safe archive extraction (`.zip`, `.7z`, `.tar.gz`, `.rar` with Zip-Slip & Zip-Bomb guards), Windows **Mark-of-the-Web (`:Zone.Identifier` ADS)** tagging, OS antivirus scanning (Defender / ClamAV), and **Domain-Scoped Custom Post-Processing Rules**.
  - **Queues, Overnight Scheduler, 5-Mode Eco/Power Policy** (`Eco`, `Balance`, `Turbo`, `24/7`, `Auto`), **Wildcard Batch Expander**, and **Clipboard Monitor**.
- **Browser Extension, Native Host, Stdio MCP & CLI (`jdi-native-host`, `jdi-web`)**:
  - Ultra-light standalone `jdi-native-host` binary (~370 KB, `#![forbid(unsafe_code)]`) bridging MV3 Chrome/Edge/Brave/Vivaldi/Cốc Cốc/Firefox extensions (universal video & audio sniffing engine) to local OS IPC (Windows Owner-SID Named Pipe / Unix `0600` Domain Socket).
  - **Zero-Port AI Agent Stdio MCP & Scriptable CLI**: run `jdi-native-host mcp` (for Claude Desktop, Cursor, VS Code, Windsurf) or `jdi-native-host add/list/wait/pause/resume/limit/stats/open` directly over local IPC with zero open TCP ports (opt-in via Settings → Integrations).
  - Opt-in **LAN Remote Web UI**, live WebSocket telemetry, **Aria2 JSON-RPC** (`/jsonrpc`), and HTTP **MCP** (`/mcp`) protected by constant-time SHA-256 API keys & per-IP rate limiting.
- **Pure-Rust Multi-Window GUI (`jdi-desktop`)**:
  - Built on `iced::daemon` defaulting to deterministic **CPU `tiny-skia`** rendering (zero GPU driver crashes) with an opt-in **`wgpu` GPU toggle** in Settings.
  - **25 Built-In Themes** (15 authentic OS skins including Win11, Win10, WinXP, Win7 Aero, Win8 Metro, Win98 Classic, macOS Aqua/Graphite, Apple Liquid Glass, GNOME Adwaita, KDE Breeze, Ubuntu Yaru, Kali XFCE + 10 developer styles) + JSON/Base16/pywal importer.
  - **7 Languages** with instant runtime switching (`vi`, `en`, `ru`, `ja`, `ko`, `th`, `de`).

---

## Workspace Architecture

| Crate | Responsibility | `unsafe` Policy |
| :--- | :--- | :--- |
| `crates/jdi-core` | Domain models, adaptive multi-segment engine, protocols, media, torrent, automation, updater | `#![forbid(unsafe_code)]` |
| `crates/jdi-data` | SQLite WAL persistence, schema migrations (100% v0.2.7 schema compatible), encrypted credential columns | `#![forbid(unsafe_code)]` |
| `crates/jdi-platform` | Cross-OS sparse positional I/O, DPAPI / Keychain / SecretService secrets, OS IPC, power, browser manifest installer | Isolated OS FFI only |
| `crates/jdi-web` | Local IPC + loopback bridge, opt-in LAN Web UI, REST/WS, Aria2 JSON-RPC, MCP server | `#![forbid(unsafe_code)]` |
| `crates/jdi-native-host` | Standalone zero-bloat Native Messaging stdio <-> local IPC bridge | `#![forbid(unsafe_code)]` |
| `crates/jdi-desktop` | Multi-window `iced` GUI, 25 themes/OS skins, i18n, Canvas graphs, System Tray, 16 windows/dialogs | `#![forbid(unsafe_code)]` |

---

## Building from Source

### Prerequisites
- Rust stable toolchain (`1.82+`)
- **Linux (Debian/Ubuntu)** system packages:
  ```bash
  sudo apt-get install -y pkg-config libdbus-1-dev libgtk-3-dev libayatana-appindicator3-dev \
    libxdo-dev libxkbcommon-dev libwayland-dev libx11-dev libxi-dev libxcursor-dev libxrandr-dev
  ```

### Build & Test
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p jdi-desktop -p jdi-native-host
```

---

## Packaging & Release Verification

| Platform | Packaging Script | Artifacts |
| :--- | :--- | :--- |
| **Windows x64** | `powershell -ExecutionPolicy Bypass -File .\packaging\windows\package-windows.ps1 -Version 1.0.0` (pass `-SkipInstaller` if Inno Setup 6 is not installed) | `JustDownIt-V2-v1.0.0-win-x64-portable.zip`, `JustDownIt-V2-v1.0.0-win-x64-setup.exe` |
| **Linux x64** | `./packaging/linux/package-linux.sh 1.0.0` | `JustDownIt-V2-v1.0.0-linux-x64.deb`, `.tar.gz`, `.AppImage` |
| **macOS arm64 / x64** | `./packaging/macos/package-macos.sh 1.0.0 arm64` | `JustDownIt-V2-v1.0.0-macos-arm64.dmg`, `JustDownIt-V2-v1.0.0-macos-x64.dmg` |

### Verifying Checksums & Sigstore Provenance
Every GitHub Release includes both **`SHA256SUMS.txt`** and a cryptographic **Sigstore Build Provenance Attestation**:
- **Cryptographic Provenance (GitHub CLI)**: `gh attestation verify <file> -R longtygu/JustDownIt_V2_Rust`
- **Windows PowerShell**: `Get-FileHash .\JustDownIt-V2-v1.0.0-win-x64-portable.zip -Algorithm SHA256`
- **macOS / Linux**: `sha256sum -c SHA256SUMS.txt --ignore-missing`

On **macOS** (ad-hoc signed open-source build), if Gatekeeper displays an unidentified developer warning after copying to `/Applications`:
```bash
xattr -dr com.apple.quarantine "/Applications/JustDownIt V2.app"
```

---

## Legal, Privacy & License

- **License**: Licensed under the [Apache License, Version 2.0](LICENSE) (see [NOTICE](NOTICE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
- **Disclaimer & Acceptable Use**: [DISCLAIMER.md](DISCLAIMER.md) — JustDownIt V2 is a neutral client-side download utility; users are solely responsible for copyright and site ToS compliance.
- **Privacy Policy**: [PRIVACY.md](PRIVACY.md) — Zero telemetry, zero accounts, local-only browser extension IPC.
- **Security Policy**: [SECURITY.md](SECURITY.md) — Private vulnerability reporting via GitHub Security Advisories and Sigstore verification.
