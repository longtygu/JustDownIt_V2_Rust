<p align="center">
  <img src="assets/AppIconSource.png" width="128" height="128" alt="JustDownIt V2 Logo">
</p>

<h1 align="center">JustDownIt V2 (Pure Rust - TEST VERSION)</h1>
<h1 align="center">Note: This is a pre-release version; some features and details are not yet complete.</h1>

<p align="center">
  <b>High-Speed Cross-Platform Download Manager — Windows · Linux · macOS</b><br>
  Rebuilt 100% from scratch in Pure Rust for maximum disk & network throughput, ultra-low memory footprint, cross-OS visual parity, and strict memory & security hardening.
</p>

<p align="center">
  <a href="https://github.com/longtygu/JustDownIt_V2_Rust/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/longtygu/JustDownIt_V2_Rust/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/longtygu/JustDownIt_V2_Rust/releases/latest"><img alt="Latest Release" src="https://img.shields.io/github/v/release/longtygu/JustDownIt_V2_Rust?label=Release&color=2563EB"></a>
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/License-Apache_2.0-blue.svg"></a>
  <img alt="Platforms" src="https://img.shields.io/badge/Platforms-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-555555">
  <img alt="Memory Safety" src="https://img.shields.io/badge/Rust-forbid(unsafe__code)-DEA584">
</p>

<p align="center">
  <a href="#-tổng-quan--tiếng-việt">Tiếng Việt</a> ·
  <a href="#-key-features">Features</a> ·
  <a href="#-architecture">Architecture</a> ·
  <a href="#-installation--verification">Installation</a> ·
  <a href="#-ai-agents-stdio-mcp--cli">AI Agents (MCP) & CLI</a> ·
  <a href="#-building-from-source">Build from Source</a> ·
  <a href="#-legal-privacy--security">Legal & Security</a>
</p>

---

## 🇻🇳 Tổng quan (Tiếng Việt)

**JustDownIt V2** là phiên bản viết lại hoàn toàn bằng **Pure Rust** từ dự án gốc [JustDownIt](https://github.com/longtygu/JustDownIt) (kế thừa trọn vẹn toàn bộ tính năng tới bản `v0.3.1` và mở rộng thêm nhiều công nghệ mới), được thiết kế để chạy **đồng bộ trên cả Windows, Linux và macOS**:

- **Hiệu năng tối đa & siêu tiết kiệm RAM**: Lõi tải đa luồng bất đồng bộ (`Tokio`) kết hợp ghi đĩa trực tiếp **Zero-Merge Sparse I/O** (không cần bước ghép mảnh tốn thời gian/ổ cứng), kiểm soát áp lực RAM (**Disk Backpressure**) chống tràn bộ nhớ trên ổ HDD/USB chậm.
- **Đồ họa Pure Rust (`iced`) — Không dùng Electron/WebView**: Giao diện nhẹ, mặc định dùng CPU renderer `tiny-skia` ổn định tuyệt đối trên mọi card đồ họa (có nút bật tăng tốc GPU `wgpu` trong Cài đặt), đi kèm **25 giao diện & OS Skin** (Windows 11/10/8/7/XP/98, macOS Aqua/Liquid Glass, GNOME Adwaita, KDE Breeze, Ubuntu Yaru, Kali XFCE...) và **7 ngôn ngữ** chuyển đổi tức thì.
- **Đa giao thức & Hệ sinh thái Media toàn diện**: HTTP/HTTPS, FTP/FTPS (TLS thuần `rustls`), SFTP (`russh`), BitTorrent / Magnet / file `.torrent` (`librqbit`), tải video/nhạc từ 1.800+ trang (`yt-dlp` + **Embedded HLS/DASH/JSON-LD Resolver** + **SponsorBlock** bảo vệ riêng tư), cùng **FFmpeg Media Converter** tích hợp chế độ nén dung lượng đích **Shrink-to-Size** (Discord 10 MB, WhatsApp 16 MB, Email 25 MB).
- **Tích hợp Trình duyệt, AI Agents (MCP) & CLI**: Extension MV3 cho Chrome, Edge, Brave, Vivaldi, Cốc Cốc và Firefox; hỗ trợ **Stdio MCP Server** (không mở cổng TCP) và **CLI** ngay trong binary phụ `jdi-native-host` (~0.54 MB) để Claude Desktop, Cursor, VS Code và script điều khiển trực tiếp.
- **An toàn & Minh bạch pháp lý**: Phát hành theo giấy phép **Apache-2.0**, không telemetry, không tài khoản, xác thực bản dựng mật mã bằng **Sigstore Build Provenance Attestation** + **`SHA256SUMS.txt`**, tự động gắn **Mark-of-the-Web (`:Zone.Identifier`)** trên Windows NTFS.

> **Lưu ý phát hành `v1.0.0`**: Đây là phiên bản khởi đầu chính thức của thế hệ V2 Pure Rust (đồng nhất Windows/Linux/macOS và đạt tương đương toàn bộ tính năng JustDownIt v0.3.1 + bộ mở rộng MCP/CLI/Shrink/SponsorBlock/Sigstore). Các tính năng nâng cao tiếp theo sẽ tiếp tục hoàn thiện ở nhánh `v1.1.0+`.

---

## ✨ Key Features

### ⚡ Adaptive Multi-Segment Download Engine (`jdi-core`)
- **Dynamic 512 KiB Work-Stealing Scheduler**: Idle connections automatically split the largest remaining segment in half so every socket stays saturated until the last byte.
- **ACK-Paced Slow-Start (`1 → 32` connections) & Per-Host Cap Learning**: Ramps connections gracefully, learns server concurrency caps (e.g., `limit_conn=1` hosts) automatically, and rotates across multi-IP DNS endpoints.
- **One-Shot Relay Resilience**: Bounded `HEAD` (`10s`) / `Range` (`15s`) probe timeouts and automatic direct-stream bypass for live one-shot relay hosts (e.g., Send Anywhere) so single-use tokens are never burned.
- **Zero-Merge Sparse Disk Writer + Backpressure RAM Cap**: Writes segments directly at their final file offsets (`FSCTL_SET_SPARSE` + `OVERLAPPED` on Windows, `pread`/`pwrite` on Unix) — zero post-download merge stalls and strict bounded RAM usage on slow HDDs/USB drives.
- **Crash-Safe Resume & Verification**: SQLite WAL checkpointing, `ETag` / `Last-Modified` / `If-Range` validation, **64-byte Resume Overlap Verification**, multi-mirror byte matching, expired-link **Refresh Address**, and streaming MD5 / SHA-1 / SHA-256 / SHA-512 verification.
- **Remote ZIP Explorer & Live `.part` Streaming Preview**: Inspect and extract individual files from giant remote `.zip` archives over HTTP Range requests (with CRC-32 & Zip-Bomb guards), and preview downloading video `.jdi.part` files live via an authenticated loopback RFC 9110 suffix-range server.

### 🎬 Universal Media Suite, FFmpeg Converter & Protocols
- **All Core Protocols**: HTTP/HTTPS, FTP/FTPS (strict `rustls` TLS — zero plaintext downgrade), SFTP (`russh`), BitTorrent / Magnet / local `.torrent` file picker (`librqbit`), opt-in TLS Impersonation, and opt-in Debrid resolvers (RealDebrid, AllDebrid, Premiumize, TorBox).
- **Smart Video & Audio Capture (`yt-dlp` + Embedded Resolver)**:
  - Dedicated `yt-dlp` integration with **ephemeral `0600` zeroized cookie files** (cookies never appear in process `argv` or persist on disk).
  - **Universal Embedded Media Stream Resolver**: Automatically inspects HTML, 2-hop iframes, `data-*` player attributes, inline JS configs (JWPlayer/ArtPlayer/DPlayer/OphimCMS), JSON-LD (`contentUrl`/`embedUrl`), and OpenGraph (`og:video`/`og:audio`) when generic extractors fail.
  - Native audio extraction (`MP3`, `M4A`, `FLAC`, `OPUS`, `OGG`, `WAV`), **HLS HTTP 400 retry resilience**, and live speed chart with **Minimize to Main**.
  - **Privacy-Preserving SponsorBlock**: Queries `sponsor.ajay.app` via `SHA-256[:4]` hash-prefix (never disclosing the raw video ID) with `Off` / `Mark Chapters` / `Remove Sponsors` modes.
- **FFmpeg Media Converter & 2-Pass Shrink-to-Size**:
  - Full metadata probing (codec, resolution, FPS, duration, audio bitrate/sample rate), codec/CRF/max-height/audio-bitrate/trim controls, `-progress pipe:1` streaming progress, and atomic file replacement.
  - **Shrink to Target Size**: One-click 2-pass H.264/MP3 planner for **Discord (10 MB)**, **WhatsApp (16 MB)**, **Email (25 MB)**, or custom MB with pre-flight quality verdict (`Good` / `Ok` / `Low` / `TooLong`).

### ⚙️ Automation, Eco Power & Post-Processing
- **Domain-Scoped Custom Post-Processing Rules**: Target specific domains (e.g., `youtube.com, *.tiktok.com`) and extensions for automatic format conversion, moving, archive extraction, or commands.
- **Safe Archive Extraction & Malware Scanning**: `.zip`, `.7z`, `.tar.gz`, `.rar` extraction hardened against Zip-Slip, symlink escapes, and Zip-Bombs; optional Windows Defender / ClamAV scanning; automatic **Windows Mark-of-the-Web (`:Zone.Identifier`)** tagging on NTFS.
- **5-Mode Eco/Power Engine**: `Eco`, `Balance`, `Turbo`, `Heavy 24/7`, and `Auto` adaptive workload scaling with sleep prevention, power countdown actions, overnight queue scheduling, wildcard batch expansion (`ep_[01-12].mp4`), and clipboard URL monitoring.

### 🎨 Cross-OS Pure-Rust GUI (`jdi-desktop`)
- Built on `iced::daemon` defaulting to deterministic **CPU `tiny-skia`** rendering (zero GPU driver crashes) with an opt-in **`wgpu` GPU toggle** in Settings.
- **25 Built-In Themes** (15 authentic OS skins: Windows 11/10/8/7 Aero/XP/98 Classic, macOS Aqua/Graphite, Apple Liquid Glass, GNOME Adwaita, KDE Breeze, Ubuntu Yaru, Kali XFCE + 10 developer themes) + JSON / Base16 YAML / `pywal` importer.
- **7 Languages** with instant live switching (`vi`, `en`, `ru`, `ja`, `ko`, `th`, `de`).
- **17 Native Windows & Dialogs**: Main Manager with live Canvas Speed Graph & Dynamic Segments Inspector, Add/Batch/Media/Torrent/Remote ZIP/Refresh Address/Task Details/Queue Manager/Category Rules/Media Converter/8-Tab Settings Studio/Mini Widget/Drop Zone/Power Countdown/Donate/First-Run Legal Notice & License Viewer.

---

## 🏗 Architecture

```mermaid
flowchart LR
  subgraph Browser["Browser (Chrome / Edge / Brave / Vivaldi / CocCoc / Firefox)"]
    EXT["MV3 Extension<br/>Download Capture + Universal Video/Audio Sniffer"]
  end

  subgraph Agents["AI Agents & Scripts"]
    MCP["Claude Desktop / Cursor / VS Code<br/>(Stdio MCP JSON-RPC 2.0)"]
    CLI["Shell Scripts<br/>(jdi-native-host CLI)"]
  end

  EXT <-- "Native Messaging (stdio)" --> NH["jdi-native-host (~0.54 MiB)<br/>#![forbid(unsafe_code)]"]
  EXT -. "Loopback Fallback<br/>127.0.0.1:17891 + X-JDI-Client" .-> IPC
  MCP <-- "Stdio MCP" --> NH
  CLI --> NH
  NH <-- "Owner-SID Named Pipe (Win)<br/>0600 Unix Domain Socket (Linux/macOS)" --> IPC

  subgraph App["jdi-desktop (Pure Rust iced::daemon)"]
    UI["iced GUI (tiny-skia / opt-in wgpu)<br/>25 Themes · 7 Locales · 17 Windows"]
    IPC["jdi-web Local IPC + Opt-in LAN Web / Aria2 / HTTP MCP"]
    ENG["jdi-core DownloadEngine<br/>HTTP · FTPS · SFTP · Torrent · yt-dlp · FFmpeg"]
    DB[("jdi-data<br/>SQLite WAL + Encrypted Credentials")]
    PLAT["jdi-platform<br/>Sparse I/O · DPAPI/Keychain/SecretService · OS Power & Tray"]
    UI <--> ENG
    IPC <--> ENG
    ENG <--> DB
    ENG <--> PLAT
  end
```

### Workspace Crates

| Crate | Responsibility | `unsafe` Policy |
| :--- | :--- | :--- |
| [`crates/jdi-core`](crates/jdi-core) | Models, adaptive multi-segment engine, HTTP/FTPS/SFTP/Torrent/Media engines, Embedded Resolver, SponsorBlock, FFmpeg Converter & Shrink-to-Size, Post-Processor, Updater, `Zone.Identifier` | `#![forbid(unsafe_code)]` |
| [`crates/jdi-data`](crates/jdi-data) | SQLite WAL persistence, schema migrations, encrypted credential/cookie/header columns | `#![forbid(unsafe_code)]` |
| [`crates/jdi-platform`](crates/jdi-platform) | Cross-OS sparse positional I/O, DPAPI / Keychain / SecretService secrets, Owner-SID Named Pipe & `0600` Unix IPC, power, autostart, browser manifest auto-installer | Isolated OS FFI only |
| [`crates/jdi-web`](crates/jdi-web) | Local IPC + strict-origin loopback bridge, opt-in LAN Web UI, REST/WebSocket, Aria2 JSON-RPC, HTTP MCP | `#![forbid(unsafe_code)]` |
| [`crates/jdi-native-host`](crates/jdi-native-host) | Standalone ~0.54 MiB binary: Browser Native Messaging bridge + Stdio MCP Server + 11-command CLI | `#![forbid(unsafe_code)]` |
| [`crates/jdi-desktop`](crates/jdi-desktop) | Multi-window `iced` GUI, 25 themes/OS skins, 7 locales, Canvas widgets, System Tray, First-Run Legal Notice & Viewer | `#![forbid(unsafe_code)]` |

---

## 📦 Installation & Verification

Download the package for your OS from the **[Releases](https://github.com/longtygu/JustDownIt_V2_Rust/releases)** page:

| Platform | Artifact | Notes |
| :--- | :--- | :--- |
| **Windows x64** | `JustDownIt_v2_v1.0.0_Win_x64-Setup.exe` | Recommended per-user Inno Setup installer (no admin required) |
| **Windows x64 (Portable)** | `JustDownIt_v2_v1.0.0_Win_x64-Portable.zip` | Extract anywhere and run `jdi-desktop.exe` (stores data locally) |
| **Ubuntu / Debian Linux x64** | `JustDownIt_v2_v1.0.0_Ubuntu_x64.deb` | `sudo apt install ./JustDownIt_v2_v1.0.0_Ubuntu_x64.deb` |
| **Linux x64 (Portable)** | `JustDownIt_v2_v1.0.0_Linux_x64-Portable.tar.gz` | Extract & run `./jdi-desktop` (create `portable.flag` for portable mode) |
| **macOS Apple Silicon** | `JustDownIt_v2_v1.0.0_macOS_AppleSilicon_arm64.dmg` | Drag `JustDownIt V2.app` into `/Applications` |
| **macOS Intel** | `JustDownIt_v2_v1.0.0_macOS_Intel_x64.dmg` | Drag `JustDownIt V2.app` into `/Applications` |

### Verifying Authenticity (Sigstore Provenance + SHA-256)
Because JustDownIt V2 is a free, community open-source build without commercial code-signing certificates, every official release is built exclusively on GitHub Actions and cryptographically attested with **Sigstore** alongside **`SHA256SUMS.txt`**:

```bash
# 1. Verify cryptographic build provenance (GitHub CLI)
gh attestation verify <downloaded-file> -R longtygu/JustDownIt_V2_Rust

# 2. Verify SHA-256 checksum (Linux / macOS)
sha256sum -c SHA256SUMS.txt --ignore-missing

# Windows PowerShell checksum verification
Get-FileHash .\JustDownIt_v2_v1.0.0_Win_x64-Portable.zip -Algorithm SHA256
```

- **Windows SmartScreen**: After verifying the hash/attestation above, click **More info → Run anyway**.
- **macOS Gatekeeper (ad-hoc signed)**: After copying to `/Applications`, clear the browser download quarantine flag once:
  ```bash
  xattr -dr com.apple.quarantine "/Applications/JustDownIt V2.app"
  ```

### Browser Extension Setup (1 Minute)
1. Open **JustDownIt V2 → Settings → Integrations → Auto-Detect & Install NativeHost**.
2. Load the bundled `extension/` folder in your browser (`chrome://extensions` / `edge://extensions` → **Developer mode** → **Load unpacked**, or Firefox `about:debugging` → **Load Temporary Add-on**).
3. Click the JustDownIt toolbar icon to confirm **Connected** status.

---

## 🤖 AI Agents (Stdio MCP) & CLI

JustDownIt V2 includes a **zero-port Stdio MCP Server** and a **scriptable CLI** right inside `jdi-native-host` — disabled by default until you opt in via **Settings → Integrations → Enable Model Context Protocol Server**.

### Connect Claude Desktop, Cursor, VS Code, or Windsurf
Click **Copy MCP JSON Config** in **Settings → Integrations**, or add this block manually:

```json
{
  "mcpServers": {
    "justdownit": {
      "command": "/path/to/jdi-native-host",
      "args": ["mcp"]
    }
  }
}
```

Available MCP tools: `add_download`, `list_downloads`, `get_download`, `wait_for_download`, `pause_downloads`, `resume_downloads`, `remove_downloads` *(never deletes files on disk)*, `list_queues`, `set_speed_limit`, `get_statistics`, and `show_justdownit`.

### Command-Line Interface (CLI)
```bash
jdi-native-host add https://example.com/archive.zip --wait --json
jdi-native-host list --status active --json
jdi-native-host pause --all
jdi-native-host limit 2M      # Supports K / M / G / off
jdi-native-host stats --json
jdi-native-host open          # Focus JustDownIt V2 desktop window
```

---

## 🛠 Building from Source

### Prerequisites
- Rust stable toolchain (`1.82+`)
- **Linux (Debian/Ubuntu)** build packages:
  ```bash
  sudo apt-get install -y pkg-config libdbus-1-dev libgtk-3-dev libayatana-appindicator3-dev \
    libxdo-dev libxkbcommon-dev libwayland-dev libx11-dev libxi-dev libxcursor-dev libxrandr-dev
  ```

### Build, Lint & Test
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p jdi-desktop -p jdi-native-host
```

### Packaging Scripts

| Platform | Command | Output |
| :--- | :--- | :--- |
| **Windows x64** | `powershell -ExecutionPolicy Bypass -File .\packaging\windows\package-windows.ps1 -Version 1.0.0` *(pass `-SkipInstaller` if Inno Setup 6 is not installed)* | `.zip` portable & `.exe` setup |
| **Linux x64** | `./packaging/linux/package-linux.sh 1.0.0` | `.deb`, `.tar.gz`, `.AppImage` |
| **macOS arm64 / x64** | `./packaging/macos/package-macos.sh 1.0.0 arm64` | Ad-hoc signed `.app` inside `.dmg` |

---

## 🗺 Roadmap

- **`v1.0.0` (Current)**: Cross-platform Pure-Rust architecture (Windows/Linux/macOS), full parity with JustDownIt v0.3.1, Embedded Media Resolver, FFmpeg Converter + 2-Pass Shrink-to-Size, SponsorBlock, Stdio MCP + CLI, Windows `Zone.Identifier`, Sigstore Attestation, and Apache-2.0 legal compliance.
- **`v1.1.0+` (Planned)**:
  - Native Pure-Rust parallel HLS (`.m3u8` + AES-128) & DASH (`.mpd`) segment engine
  - Hugging Face AI model & GGUF quantization downloader (`hf-mirror.com` + SHA-256 verification)
  - HTTP Digest (RFC 7616) & NTLM enterprise proxy authentication
  - Polite Site Grabber / bounded web crawler & `cargo-fuzz` harness

---

## ⚖️ Legal, Privacy & Security

- **License**: Licensed under the **[Apache License, Version 2.0](LICENSE)** (see [NOTICE](NOTICE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
- **Legal Disclaimer & Acceptable Use**: [DISCLAIMER.md](DISCLAIMER.md) — JustDownIt V2 is a neutral client-side transfer utility with no hosted content and no DRM circumvention; users are solely responsible for copyright and website ToS compliance. Full terms are presented on first launch and remain accessible anytime in **Settings → About**.
- **Privacy Policy**: [PRIVACY.md](PRIVACY.md) — Zero telemetry, zero analytics, zero cloud accounts, local-only browser extension IPC.
- **Security Policy**: [SECURITY.md](SECURITY.md) — Private vulnerability reporting via GitHub Security Advisories and cryptographic release verification.
