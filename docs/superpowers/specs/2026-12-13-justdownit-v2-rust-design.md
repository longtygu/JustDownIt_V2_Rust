# JustDownIt V2 (Rust Cross-Platform) — System Design Specification

**Date:** 2026-12-13  
**Product Name:** JustDownIt V2  
**Repository:** `https://github.com/longtygu/JustDownIt_V2_Rust.git` (`longtygu/JustDownIt_V2_Rust`, initial release `v1.0.0`)  
**Workspace:** `JustDownIt_V2`  
**Reference Baseline:** Sibling repository `../JustDownIt` (`JustDownIt` v0.2.7, `.NET 8.0 / C# 12 / WPF`, Windows-only)  
**Target Platforms (Initial 4 Targets):** Windows 10 (19041+) / Windows 11 (`x86_64`), Linux (`x86_64` — X11 & Wayland), macOS 13+ (`aarch64` Apple Silicon & `x86_64` Intel). CI and `jdi-platform` are structured to add `win-arm64` and `linux-arm64` cleanly in a follow-up without architectural changes.  
**License *(Builder Call)*:** MIT (with `cargo deny` permissive allowlist: `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `MPL-2.0`, `Zlib`, `Unicode-3.0`).

---

## 1. Intent & Why

JustDownIt v0.2.7 is a mature, feature-rich Windows download manager (~43,300 LOC across 6 .NET projects), but it is bound to the .NET 8 runtime (heavy self-contained payload ~70–98 MB, GC pauses/higher baseline memory) and Windows-only WPF/Win32 APIs.

**Why rebuild in Rust for Windows, Linux, and macOS simultaneously:**
1. **Performance & low memory footprint:** Zero GC overhead, predictable memory allocation, target ~25–50 MB RAM with Desktop UI open and ~10–20 MB while minimized to System Tray, saturating 100+ MB/s multi-IP CDNs with near-zero idle CPU.
2. **Superior disk & filesystem control:** Direct positional I/O (`pwrite` on Unix, `seek_write` / overlapped I/O on Windows), OS-native sparse/preallocation (`FSCTL_SET_SPARSE`, `fallocate`, `F_PREALLOCATE`), zero-copy/pooled double-buffering, and strict slow-disk RAM backpressure.
3. **Cross-platform consistency & stability:** One shared Rust core and one unified GPU/CPU UI renderer across Windows, Linux (X11/Wayland), and macOS—eliminating cross-browser WebView discrepancies (such as Linux WebKitGTK rendering bugs).
4. **Minimal security attack surface:** Memory-safe Rust across engine and UI, zero embedded browser/WebView engine in the desktop UI (eliminating XSS/DOM injection and `npm` supply-chain surface), OS-native credential protection, and `unsafe` strictly isolated to thin OS FFI wrappers.

---

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- **1:1 feature parity** with JustDownIt v0.2.7 across engine, protocols, automation, post-processing, browser extension integration, remote APIs (Web UI, Aria2 JSON-RPC, MCP), and desktop UI (all 15+ windows/dialogs, 22 themes / 12 OS skins, EN/VI localization).
- **Simultaneous first-class support** for Windows, Linux, and macOS from day one, verified by a 3-OS CI matrix (`win-x64`, `linux-x64`, `macos-arm64`, `macos-x64`).
- **One-way forward data compatibility** with v0.2.7 *(Builder Call)*: `justdownit.db` (SQLite WAL migrations `001` & `002`) and `config.json` (camelCase JSON keys) can be read/migrated directly from v0.2.7 without data loss; `torrent-cache/` starts fresh in `librqbit` format (no MonoTorrent binary FastResume converter).
- **Portable-first + System-Install safe** storage layout on all three operating systems.

### Non-Goals
- Rewriting the Manifest V3 Browser Extension in Rust/WASM — browsers require JS/HTML/CSS for MV3 extensions; `extension/` is reused and synchronized from v0.2.7 while `jdi-native-host` and the desktop bridge are 100% Rust.
- Bypassing CAPTCHAs, DRM, or site access controls (TLS impersonation remains strictly an opt-in `curl-impersonate` fallback, identical to v0.2.7).
- Supporting Windows 7/8 or macOS < 13.

### Anti-Goals (Failure Conditions Even If Code Compiles)
- Shipping a UI that consumes > 100 MB RAM at idle or introduces a WebView dependency.
- Letting `unsafe` code leak into networking, parsing, database, or UI crates.
- Breaking Linux Wayland or macOS builds due to Windows-assumed paths, case-insensitive filesystem assumptions, or unguarded Win32 calls.
- Dropping crash-safe resume or corrupting partial files on sudden power loss.

---

## 3. Constraints, Reference Baseline & Environment

- **Direct access to v0.2.7 baseline:** The builder has direct read access to the sibling v0.2.7 repository (`../JustDownIt`, i.e., `E:\WORK\GoogleAntiGravity\JustDownIt`) containing all authoritative source contracts:
  - SQLite DDL & migrations (`src/JustDownIt.Data/DatabaseMigrator.cs`), enum discriminants (`src/JustDownIt.Core/Models/Enums.cs`), and `PortableSettings` schema (`src/JustDownIt.Core/Models/DomainSupportModels.cs`).
  - Browser Extension MV3 source (`src/JustDownIt.BrowserExtension/`), IPC envelopes (`src/JustDownIt.Core/Ipc/IpcContracts.cs`), and loopback bridge (`src/JustDownIt.Desktop/Services/NamedPipeIpcServer.cs`).
  - All 22 themes / 12 OS skins (`src/JustDownIt.Desktop/Services/AppearancePalette.cs`), EN/VI string packs (`src/JustDownIt.Desktop/Localization/LocalizationPacks.cs`), app icons (`src/JustDownIt.Desktop/Resources/AppIconSource.png`), and Donate QR assets (`src/JustDownIt.Desktop/Resources/Donate/`).
  - Phase 1 of implementation copies/synchronizes `extension/` and `assets/` into `JustDownIt_V2` and generates golden compatibility test fixtures (SQLite DB, `config.json`, DPAPI payload, IPC JSON) directly from v0.2.7 contracts.
- **Developer workstation:** Currently Windows 10/11 without `rustc`/`cargo` or MSVC C++ Build Tools on `PATH` (`winget`, `wsl`, `git`, `gh`, `node` are available). Bootstrapping requires installing Rust (`rustup` + MSVC Build Tools) locally, using WSL for local Linux testing, and **GitHub Actions CI matrix** (`windows-latest`, `ubuntu-22.04`, `macos-14` ARM64, `macos-15-intel` or cross-target `x86_64-apple-darwin`) for simultaneous native builds, tests, and installers across all 3 OSes.
- **Code signing & distribution:** No commercial Apple Developer ID or Windows Authenticode certificates yet. Releases are published to `longtygu/JustDownIt_V2_Rust` unsigned (Windows/Linux) and ad-hoc signed (`codesign --sign -` for Apple Silicon compatibility on macOS), accompanied by CI-generated `SHA256SUMS.txt` and OS verification instructions (SmartScreen / Gatekeeper).
- **Native Messaging Extension IDs:** Must preserve v0.2.7 deterministic Chromium Extension ID (`lomdfpfjmjbepcoifmjbanlmkdojcgjh`), Firefox Add-on ID (`justdownit@justdownit.local`), NativeHost name (`com.justdownit.nativehost`), loopback bridge port (`17891`), and default LAN Web API port (`17890`).
- **Wayland platform restriction:** Wayland compositors prohibit client apps from setting absolute screen coordinates; the Taskbar Mini-Widget must adapt cleanly per OS rather than failing or crashing.

---

## 4. Approaches Considered & Chosen Approach

Three UI architectures were evaluated on top of the same 100% Rust core workspace (`jdi-core`, `jdi-data`, `jdi-platform`, `jdi-web`, `jdi-native-host`):

| Approach | Summary | Trade-offs | Outcome |
| :--- | :--- | :--- | :--- |
| **1. Pure Rust with `iced` (Single-process, `tiny-skia` default + opt-in `wgpu`)** | 100% Rust Elm/MVU multi-window daemon using `tiny-skia` 2D CPU renderer by default (optional `wgpu` GPU toggle in Settings) + `cosmic-text` + `tray-icon` + `window-vibrancy` | Strictly ~20–40 MB RSS open (~10–20 MB in tray) with zero GPU driver bloat or Vulkan/DX12/Wayland Nvidia driver bugs, zero WebView/XSS/npm surface, identical rendering across Win/Linux/macOS, proper Vietnamese text shaping; requires building rich widgets & 12 OS skins in Rust and pinning pre-1.0 `iced` via `Cargo.lock` | **Selected** |
| **2. Pure Rust with `egui` (`eframe`)** | Immediate-mode 100% Rust GUI | Lowest RAM (~20–40 MB) and fast chart prototyping, but utilitarian aesthetic (poor fit for 12 OS skins like Win7 Aero / macOS Aqua) and weaker Vietnamese IME / multi-window frameless behavior on Wayland & macOS | Rejected |
| **3. Rust Core + `Tauri v2` (WebView)** | 100% Rust backend + OS WebView frontend (WebView2 / WebKitGTK / WKWebView) | Fastest 1:1 CSS skinning, but adds ~100–180 MB RAM while open, introduces WebView/XSS/npm attack surface, and suffers Linux WebKitGTK rendering & Nvidia/Wayland inconsistencies | Rejected |

**Decision:** Selected **Approach 1 (`iced` pure Rust, single-process, `tiny-skia` default + opt-in `wgpu`)** *(recommended call for process/renderer)* to guarantee strict RSS memory targets (< 100 MB open, ~10–20 MB tray), eliminate GPU driver instability across Linux/Windows, maximize security, and keep architecture simple without a separate daemon↔UI IPC boundary.

---

## 5. Cargo Workspace & Crate Architecture

```text
JustDownIt_V2/
├── Cargo.toml                       # Cargo workspace root (resolver = "2", pinned deps)
├── Cargo.lock                       # Committed lockfile for reproducible builds
├── crates/
│   ├── jdi-core/                    # #![forbid(unsafe_code)] Engine, protocols, automation, models
│   ├── jdi-data/                    # #![forbid(unsafe_code)] SQLite WAL, migrations, repositories
│   ├── jdi-platform/                # OS abstraction layer (Win32 / Linux / macOS FFI isolated here)
│   ├── jdi-web/                     # #![forbid(unsafe_code)] Axum LAN Web UI, WS, Aria2 RPC, MCP, Loopback Bridge
│   ├── jdi-native-host/             # #![forbid(unsafe_code)] Lightweight stdin/stdout <-> local IPC binary (< 2 MB)
│   └── jdi-desktop/                 # #![forbid(unsafe_code)] iced multi-window GUI, 22 themes, 12 OS skins, i18n
├── extension/                       # Synchronized MV3 Browser Extension (Chrome/Edge/Brave/CocCoc/Vivaldi/Opera/Firefox)
├── assets/                          # App icons (.ico/.icns/.png), bundled fonts (optional fallback), Donate QR assets
├── packaging/
│   ├── windows/                     # Inno Setup 6 (.iss) + portable zip script
│   ├── linux/                       # .desktop, AppImage recipe, Debian (.deb) control metadata
│   └── macos/                       # Info.plist, .app bundle & .dmg packaging script
└── .github/workflows/
    ├── ci.yml                       # Build + clippy + cargo test + security audit on Win/Linux/macOS
    └── release.yml                  # Cross-OS artifact build + SHA256SUMS.txt + GitHub Release
```

### Dependency Boundaries
- `jdi-core` depends **only** on domain/async/protocol/crypto crates and traits defined for storage (`DownloadRepository`, `QueueRepository`, `CategoryRuleRepository`, `SettingsRepository`) and platform (`PlatformServices`). Zero UI dependencies.
- `jdi-data` implements `jdi-core` repository traits using `rusqlite` (bundled SQLite).
- `jdi-platform` implements `PlatformServices` with `#[cfg(target_os = "windows" | "linux" | "macos")]` modules. **All `unsafe` FFI code lives exclusively in `jdi-platform`** and is documented with `// SAFETY:` invariants.
- `jdi-web` depends on `jdi-core` (trait objects / `Arc<DownloadEngine>`). Serves LAN Web UI/API/WS/Aria2/MCP (opt-in, off by default) and the browser loopback HTTP bridge (`127.0.0.1:17891`, always active when desktop runs).
- `jdi-native-host` is a standalone minimal binary depending only on framing/IPC types in `jdi-platform` (no Tokio full runtime needed if sync I/O suffices, keeping binary < 2 MB and cold start < 10 ms).
- `jdi-desktop` composes `jdi-core`, `jdi-data`, `jdi-platform`, and `jdi-web` and drives the `iced::daemon` UI via throttled engine snapshots (`tokio::sync::watch` / `broadcast`).

---

## 6. 1:1 Feature Parity Specification

### 6.1 Adaptive Multi-Segment Download Engine (`jdi-core::engine`)
1. **Probing (`probe`):** Sends HTTP `HEAD` with `Connection: close` (avoiding slot hogging on `limit_conn=1` hosts), falling back to `GET Range: bytes=0-0` to determine `Content-Length`, `ETag`, `Last-Modified`, RFC 5987/6266 `Content-Disposition` filename decoding (matching `FilenameEncodingHelper`), and `Accept-Ranges: bytes`.
2. **Multi-IP Round-Robin DNS & HTTP/1.1–2–3:**
   - Custom DNS resolver caches all `A`/`AAAA` records for a host and distributes up to **48 parallel workers** round-robin across distinct IPs.
   - HTTP/1.1 parallel sockets for high-throughput multi-segment transfers, with automatic HTTP/2 and optional HTTP/3 (QUIC via `reqwest`/`h3` + `quinn`) fallback/negotiation.
3. **ACK-Paced Slow-Start & Per-Host Concurrency Learning:**
   - Starts at 1 worker and scales `1 → 2 → 4 → 8 → 16 → 32 → 48` only upon confirmed HTTP 206 byte ACKs.
   - Learns per-host concurrency caps for 10 minutes upon `503`/`429`/`403` rate-limit responses (Fshare, 1fichier, Rapidgator, etc.), returning excess segments cleanly to `Pending` without retry storms or false `Failed` states.
4. **Lead-File Priority Boost & Elastic Worker Pool:**
   - Prioritizes maximum worker allocation toward the active file closest to completion; when it finishes, reallocates freed worker slots to the next active download within **< 400 ms**.
5. **Thread-Safe Work-Stealing (`SegmentCoordinator`):**
   - `MIN_STEAL_THRESHOLD = 524_288` bytes (512 KiB).
   - When a worker completes its segment, it acquires the coordinator lock, splits the active segment with the largest remaining byte range at `mid = current_offset + remaining / 2`, shrinks the victim's atomic `end_offset` to `mid`, and takes `[mid + 1, old_end]`.
   - Workers check atomic `end_offset` on every read/flush iteration — guaranteeing zero overlapping writes and zero lost bytes.
6. **Zero-Merge Positional Disk I/O (`ZeroMergeFileWriter`):**
   - Pre-allocates `.jdi.part` via `jdi-platform::fs::preallocate_sparse` (Windows `FSCTL_SET_SPARSE` + `SetFileInformationByHandle`, Linux `fallocate`/`ftruncate` sparse fallback, macOS `F_PREALLOCATE` + `ftruncate`).
   - Ping-pong double-buffered pooled writes (`1 MB` Turbo / `2 MB` Balance AC / `4 MB` Eco/DC/Heavy24x7) written directly at byte offsets (`seek_write` on Windows, `write_all_at` on Unix) — zero post-download merge step.
   - **Slow-Disk Backpressure (`DiskBackpressureController`):** Tracks total in-flight write-buffer RAM across all tasks against `maxWriteBufferRamMb` (`16–1024 MB`, default `128 MB`) using async permits (`tokio::sync::Semaphore`) so slow HDD/USB/NAS writes cleanly throttle network reads instead of growing RAM.
   - Atomic rename `.jdi.part` → final destination on completion.
   - Free disk space guard (`minimumFreeDiskSpaceMb`, default `512 MB`) before starting/allocating.
7. **Integrity & Recovery:**
   - **64-Byte Resume Overlap Verification:** On resume, pulls back 64 bytes and compares network bytes against bytes already on disk (detects silent server file changes even without `ETag`/`If-Range`).
   - **Targeted Corrupt-Range Repair (`BlockIntegrityVerifier`):** Stateless per-block **SHA-256** verification over `1 MiB` (`1_048_576` B, clamp `4 KiB..16 MiB`) blocks returning merged corrupt `ByteRange` intervals so the engine re-downloads only damaged ranges without extra DB tables.
   - **Hash Verification (`HashVerifier`):** Streaming MD5, SHA-1, SHA-256, and SHA-512 with progress reporting.
   - **Crash-Safe Checkpointing:** Debounced SQLite WAL batch persistence (`chunkCheckpointIntervalMs`, default `1500 ms`) so sudden termination resumes at the last flushed chunk offset.
8. **Advanced HTTP Capabilities:**
   - **Multi-Mirror (`same_bytes`, `MirrorPool`):** Verifies start/middle/end byte slices match across mirrors, strips `Cookie`/`Authorization`/`Referer` on cross-origin mirrors, and auto-evicts failing mirrors.
   - **Remote ZIP / ZIP64 (`RemoteZipService`):** Reads EOCD + Central Directory via HTTP `Range` requests, displays selectable file tree, downloads individual entries on demand, and verifies CRC-32.
   - **Sequential HTTP Preview (`HttpPartPreviewServer`):** Downloads sequentially from offset 0 (4–16 MB lead buffer) and streams `.jdi.part` on `127.0.0.1:<ephemeral>` protected by a random per-session token for VLC/MPV playback during download.
   - **Host Resolvers & Per-Site Rules:** Built-in resolvers for Google Drive (virus-scan confirmation), MediaFire, Gofile, and Archive.org; persistent `siteRules` stored in `config.json` (matching v0.2.7 `PortableSettings.SiteRules`: domain pattern, max connections, speed limit, save dir, proxy, custom headers, sequential mode, TLS impersonation flag).
   - **Token-Bucket Bandwidth Limiter:** Global (`globalSpeedLimitBps`) and per-download (`speedLimitBps`) async token buckets.
   - **Refresh Address:** Updates URL/headers/cookies of a paused/expired (`403`/`410`) task and resumes seamlessly from checkpoint.

### 6.2 Multi-Protocol Support (`jdi-core::protocols`, `media`, `torrent`)
| Protocol | Rust Implementation | Capabilities |
| :--- | :--- | :--- |
| **HTTP / HTTPS** | `reqwest` / `hyper` + `rustls` (TLS 1.2/1.3) + `h3`/`quinn` (HTTP/3) + custom multi-IP DNS | Auth (Basic, Bearer), HTTP/HTTPS/SOCKS5 proxy, cookies, custom headers, redirects, resumable multi-segment |
| **FTP / FTPS** | `suppaftp` (async tokio + rustls) | Passive/Active mode, explicit/implicit FTPS, credentials, `REST` offset resume |
| **SFTP** | `russh` + `russh-sftp` (pure Rust SSH2, no OpenSSL/libssh2 C build pain) | Password & SSH private key auth, offset resume |
| **Media / Video** | External `yt-dlp` + `ffmpeg` subprocess manager (`YtDlpMediaEngine` + `MediaToolUpdaterService`) | Format probing (JSON parser matching `YtDlpParser`), cookie passing via temp file (`0600` perms, zeroized/deleted on exit), HLS/DASH, 1-click OS-specific binary updater into `bin/`: `yt-dlp/yt-dlp` GitHub Releases (Win/Linux/macOS) + `yt-dlp/FFmpeg-Builds` (Win/Linux) + static macOS builds (`evermeet.cx`/`martin-riedl.de` or `PATH`/`brew` detection) *(Builder Call)* |
| **BitTorrent / Magnet** | Upstream `librqbit` *(Builder Call: no maintained fork)* | `.torrent` file & Magnet URI inspection, file-by-file selection (search/filter by type, editable mid-download), sequential mode, FastResume + DHT cache in `torrent-cache/`. Share-ratio auto-stop enforced via app-level stats observer; upload speed cap wired to upstream session/torrent limiter APIs |
| **Debrid Providers** | `DebridService` over `reqwest` | Real-Debrid, AllDebrid, Premiumize, TorBox; API key encrypted via `jdi-platform::secrets` |
| **TLS Impersonation** | `TlsImpersonationFallbackService` | Opt-in user-installed external `curl-impersonate` binary (`curlImpersonatePath` in `config.json`, matching v0.2.7 — not auto-downloaded); fallback on HTTP `403`/`412`; passes headers/cookies via stdin (never CLI args); never bypasses CAPTCHA |

### 6.3 Five Operating Modes & Cross-Platform Power Management (`jdi-core::eco`, `jdi-platform::power`)
| Mode | Max Conns / File | Write Buffer | Behavior |
| :--- | :---: | :---: | :--- |
| **Eco** | `6` | `4 MB` | Low process/IO priority (`EcoQoS` on Win, `nice +10`/`ionice` idle/best-effort on Linux, `PRIO_DARWIN_BG` on macOS) |
| **Balance** | `24` | `2 MB` | Normal priority, balanced responsiveness |
| **Turbo** | `48` | `1 MB` | Maximum multi-IP sockets and fast flush |
| **Heavy 24/7** | `16` (capped 2 concurrent files) | `4 MB` | System anti-sleep active, 60-minute network outage wait/auto-reconnect, deferred retry, periodic SQLite WAL checkpoint & log pruning |
| **Auto** | Adaptive | Adaptive | Switches dynamically based on AC/Battery power status, fullscreen/heavy app detection, and window minimized state |

### 6.4 Automation & Post-Processing (`jdi-core::automation`)
- **Categorization (`CategorizationService`):** Priority-ordered rules (`Extension`, `RegexFilename`, `RegexDomain`) + optional per-type default folders (`Video`, `Audio`, `Documents`, `Archives`, `Programs`, `Other`).
- **Batch URL Expander (`BatchUrlExpander`):** Numeric/alphabetic wildcard pattern expansion (`[01-50]`, `[a-z]`) with live preview.
- **Queues & Scheduler (`QueueManager`, `SchedulerService`):** Multiple queues (default `main` and `night`), per-queue concurrency, `HH:mm` start/stop windows, weekday bitmask (`days_mask`), and post-completion power actions (`None`, `Shutdown`, `Hibernate`) preceded by a cancelable countdown dialog (`PowerCountdownDialog`).
- **Post-Processor (`PostProcessor`):**
  1. Hash verification (if expected hash configured).
  2. Malware scan (opt-in): Windows Defender `MpCmdRun.exe` on Windows; optional `clamdscan`/`clamscan` on Linux & macOS if installed (graceful no-op + diagnostic log if unavailable).
  3. Media auto-convert via `ffmpeg` (video/audio target formats, keep copy or overwrite original).
  4. Safe archive extraction: pure Rust extraction for `.zip` (`zip`), `.7z` (`sevenz-rust`), and `.tar.gz`/`.tar` (`flate2` + `tar`); for `.rar`, invoke user-installed external CLI (`unrar` / `7z` / `bsdtar`, avoiding non-OSI C++ `unrar` crate licensing) *(Builder Call)*. All extractors enforce **strict Zip-Slip path canonicalization** and **Zip-Bomb decompression ratio & byte-limit guards**.
  5. Cross-volume async auto-move (copy-then-atomic-delete fallback when `rename` returns `EXDEV`).
  6. Custom `CustomPostProcessRule` pipeline stored in `config.json` (`customPostProcessRules`, matching v0.2.7: `ConvertMedia`, `MoveToDirectory`, `ExtractArchive`, `RunCommand`). *Security guardrail:* `RunCommand` executes argv directly without shell interpolation where possible or strictly documents explicit user opt-in and passes file paths via sanitized environment/arguments.

### 6.5 Persistence & Path Resolution (`jdi-data`, `jdi-platform::paths`)
- **Portable-First Detection:** Probes write permission in the executable's directory (except inside macOS `.app/Contents/MacOS` bundles where system app data is standard unless a sibling `portable.flag` exists beside the `.app`).
- **System-Install Fallback Directories:**
  - **Windows:** `%LOCALAPPDATA%\JustDownIt\`
  - **Linux:** `$XDG_DATA_HOME/justdownit` (`~/.local/share/justdownit`) for DB/logs/bin/cache and `$XDG_CONFIG_HOME/justdownit` (`~/.config/justdownit`) for `config.json` (or unified data dir if portable).
  - **macOS:** `~/Library/Application Support/JustDownIt/`
- **SQLite WAL Configuration:** Identical PRAGMAs (`journal_mode=WAL`, `synchronous=NORMAL`, `busy_timeout=5000`, `foreign_keys=ON`, `temp_store=MEMORY`, `cache_size=-8000`) + jittered exponential retry (5 attempts: 25→400 ms) on `SQLITE_BUSY` / `SQLITE_LOCKED`.
- **Schema Compatibility:** Exact migrations `001_InitialSchema` (`schema_migrations`, `queues`, `downloads`, `download_chunks`, `category_rules`, `download_logs`, `app_settings`) and `002_MirrorsAndSequential` (`mirror_urls_json`, `sequential_mode`). All enum integer discriminants match v0.2.7 verbatim.
- **Settings Compatibility:** `config.json` preserves all camelCase keys of `PortableSettings` with atomic write-to-`.tmp` + rename (`fsync` + `rename`).

### 6.6 Cross-Platform OS Abstraction Matrix (`jdi-platform`)
| Capability | Windows (`win32`) | Linux (`linux`) | macOS (`macos`) |
| :--- | :--- | :--- | :--- |
| **Secret Encryption** | Windows DPAPI (`CryptProtectData`, prefix `dpapi:v1:`, **UTF-8 plaintext bytes**, **UTF-8 entropy `"JustDownIt.DPAPI.v1"`**, standard Base64 — **decrypts v0.2.7 secrets byte-for-byte**) | Secret Service D-Bus (`keyring` crate) + AES-256-GCM local master key (`0600`) fallback for headless/minimal WMs (`secret:v2:`) | macOS Keychain (`Security.framework` via `keyring` crate, `secret:v2:`) |
| **Local IPC (NativeHost ↔ App)** | Named Pipe `\\.\pipe\JustDownItPipe` restricted to current-user SID DACL | Unix Domain Socket `$XDG_RUNTIME_DIR/justdownit.sock` (`0600` perms, fallback `/tmp/justdownit-$UID.sock`) | Unix Domain Socket `$TMPDIR/justdownit-$UID.sock` (`0600` perms) |
| **Single-Instance Guard** | Named Win32 Mutex `Local\JustDownIt_SingleInstance` | `flock` lockfile in runtime/data dir + IPC focus signal | `flock` lockfile in `~/Library/Application Support/JustDownIt/.lock` + IPC focus signal |
| **Eco / Process Priority** | `SetProcessInformation(ProcessPowerThrottling)` EcoQoS + `BELOW_NORMAL_PRIORITY_CLASS` | `setpriority(PRIO_PROCESS)` + `ioprio_set(IOPRIO_CLASS_BE/IDLE)` | `setpriority(PRIO_DARWIN_PROCESS, PRIO_DARWIN_BG)` |
| **Anti-Sleep** | `SetThreadExecutionState(ES_CONTINUOUS \| ES_SYSTEM_REQUIRED)` | D-Bus `org.freedesktop.ScreenSaver.Inhibit` / `systemd-inhibit` | `IOPMAssertionCreateWithName(kIOPMAssertionTypePreventUserIdleSystemSleep)` |
| **Power / AC-DC & Workload** | `GetSystemPowerStatus` + `SHQueryUserNotificationState` (fullscreen game) | `/sys/class/power_supply/*` or UPower D-Bus + X11 `_NET_WM_STATE_FULLSCREEN` / Wayland idle fallback | `IOPSCopyPowerSourcesInfo` + `CGWindowList` / `NSWorkspace` fullscreen check |
| **Power Actions (Shutdown/Hibernate)** | `ExitWindowsEx` / `SetSuspendState` | `org.freedesktop.login1` (`PowerOff` / `Hibernate` via D-Bus) | `osascript` / `pmset sleepnow` (Apple Events `kAEShutDown` with user permission) |
| **System Tray** | `tray-icon` (Shell_NotifyIcon) | `tray-icon` / `ksni` (StatusNotifierItem / AppIndicator) | `tray-icon` (`NSStatusItem` with live speed text in Menu Bar) |
| **Native Notifications** | WinRT Toast (`notify-rust` / `tauri-winrt-notification`) | FreeDesktop D-Bus Notifications (`notify-rust`) | `UNUserNotificationCenter` / `mac-notification-sys` |
| **Autostart at Login** | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` | `~/.config/autostart/justdownit.desktop` | `~/Library/LaunchAgents/com.justdownit.app.plist` |
| **Window Backdrop** | Win11 Mica/Acrylic (`window-vibrancy`); Win10 solid + 1 px border | Solid crisp surface (compositor-safe across X11 & Wayland) | macOS Vibrancy (`NSVisualEffectView` via `window-vibrancy`) |
| **Taskbar Mini-Widget** | Win32 `SHAppBarMessage` (`ABM_GETTASKBARPOS` + `ABM_GETSTATE` + `MonitorFromRect`) floating taskbar-anchored overlay (`WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE`, does NOT reserve desktop work area via `ABM_NEW`), all 4 edges + Per-Monitor DPI | X11 floating always-on-top compact window; Wayland floating compact window + Tray live speed readout | Menu Bar live speed + floating always-on-top compact panel anchored near Menu Bar |
| **DropZone Drag-and-Drop *(Builder Call)*** | OS file drops via `winit` + Win32 OLE `IDropTarget` for browser-dragged URLs (`CFSTR_INETURLW`) + paste button | OS file drops via `winit` + clipboard/paste quick-drop (avoids unstable Wayland `wl_data_device` conflicts with `winit`) | OS file drops via `winit` + macOS `NSDraggingDestination` for `NSPasteboardTypeURL` + paste button |
| **Native Messaging Manifests** | `HKCU\Software\<Browser>\NativeMessagingHosts\com.justdownit.nativehost` (Chrome, Edge, Brave, Cốc Cốc, Vivaldi, Opera, Firefox) | `~/.config/<browser>/NativeMessagingHosts/com.justdownit.nativehost.json` & `~/.mozilla/native-messaging-hosts/` for native-package browsers; Snap/Flatpak sandboxed browsers connect seamlessly via the `127.0.0.1:17891` loopback HTTP bridge *(Builder Call)* | `~/Library/Application Support/<browser>/NativeMessagingHosts/com.justdownit.nativehost.json` & `~/Library/Application Support/Mozilla/NativeMessagingHosts/` |

### 6.7 Browser Integration & Remote APIs (`jdi-web`, `jdi-native-host`)
- **Loopback HTTP Bridge (`127.0.0.1:17891/ipc`):** Strict `Origin` allowlist (`chrome-extension://`, `moz-extension://`, `extension://` matching registered IDs), CORS preflight, handles `ping`, `add_download`, `sniffed_media`, `get_config`, returning identical JSON envelopes (`pong`, `ack`, `config_sync`, `error`).
- **Native Messaging Host (`jdi-native-host`):** Reads 4-byte LE uint32 length (`1..=1_048_576`) + UTF-8 JSON on `stdin`, forwards over OS-native IPC (Named Pipe on Win / Unix Domain Socket on Linux & macOS), auto-launches `justdownit --minimized` and retries up to 5 seconds if desktop is not running, writes framed JSON back to `stdout`.
- **Optional LAN Remote Server (`jdi-web`, disabled by default):**
  - Bound to `remoteWebApiBindAddress:remoteWebApiPort` (default `0.0.0.0:17890`).
  - 32-byte hex API key validated with constant-time comparison (`subtle::ConstantTimeEq`), per-IP sliding-window rate limiter (**20 failed auth attempts/minute → HTTP `429`** for 1 minute).
  - Endpoints:
    - `GET /` — Embedded single-file mobile-responsive Dark Mode HTML/CSS/JS control panel (with strict HTML escaping & CSP headers).
    - `GET /api/downloads`, `POST /api/downloads` (enforces allowed schemes `http/https/ftp/ftps/sftp` & save directory jail inside `defaultDownloadDirectory`), `POST /api/downloads/{id}/pause`, `POST /api/downloads/{id}/resume`, `DELETE /api/downloads/{id}?deleteFiles=...`, `GET /api/stats`.
    - `GET /ws/downloads` (WebSocket pushing throttled realtime snapshots; embedded Web UI updated to use native WebSocket instead of ASP.NET SignalR JS client, eliminating SignalR dependency while keeping identical live behavior).
    - `POST /jsonrpc` (opt-in `enableAria2Rpc`): All 11 Aria2 methods (`aria2.getVersion`, `addUri`, `pause`, `forcePause`, `pauseAll`, `forcePauseAll`, `unpause`, `remove`, `forceRemove`, `removeDownloadResult`, `tellStatus`, `tellActive`, `tellWaiting`, `tellStopped`, `getGlobalStat`), accepting `token:<apiKey>` or `X-Api-Key`, supporting JSON-RPC batch arrays.
    - `POST /mcp` (opt-in `enableMcpServer`): Protocol `2024-11-05` (`initialize`, `ping`, `notifications/*`, `tools/list`, `tools/call`) exposing all 7 tools (`list_downloads`, `get_download_stats`, `add_download`, `pause_download`, `resume_download`, `remove_download`, `inspect_remote_zip`).

### 6.8 Desktop UI (`jdi-desktop` on `iced`)
- **Multi-Window Architecture:** Built with `iced::daemon` managing the MainWindow plus secondary on-demand windows/modals matching all 15+ v0.2.7 views:
  1. `MainWindow` (custom themed titlebar per OS Skin, color-coded Start/Pause/Stop All toolbar, expanding center Search Bar, right Queues–Rules–Settings cluster, category/status sidebar, download list with expandable **Dynamic Segments** toggling Detailed Cards ↔ Compact Unified Green Bar, live **Throughput Graph** Canvas, **Download File Details** inspector with Copy Link & Open Folder, 5-mode animated pill switcher on status bar).
  2. `SettingsWindow` (General, Downloads & Media Tools updater, Performance & Modes, Theme & OS Skin Studio with Live Preview Card + hex customization + JSON / Base16 `.yaml` / pywal `colors.json` importer, Post-Processing & Custom Rules, Site Rules, Browser Auto-Installer & LAN Web UI / Aria2 / MCP, Debrid & TLS Impersonation, Diagnostics & Logs, About & GitHub Auto-Updater).
  3. `AddDownloadDialog` (URL, mirror list, save path, category, queue, auth, proxy, max connections, hash verification, sequential preview toggle).
  4. `BatchDownloadDialog` (wildcard URL pattern expander + live preview table).
  5. `BrowserDownloadPopupWindow` (intercepted download confirmation with quick category/path/start-now/queue-later).
  6. `MediaDownloadDialog` (`yt-dlp` format selector with thumbnail/title/duration/presets).
  7. `TorrentSelectionDialog` (file tree with search, file-type filter, select all/none, sequential mode, editable on active torrents).
  8. `RemoteZipPickerDialog` (remote ZIP/ZIP64 directory tree & selective file extraction).
  9. `QueueManagerWindow` (queue list, concurrency, schedule window, weekday mask, post-completion action).
  10. `CategoryRulesWindow` (rule CRUD, priority ordering, live rule tester, built-in templates).
  11. `TaskDetailsWindow` (detailed metadata, chunk map, logs, targeted corrupt-range repair trigger, hash check).
  12. `RefreshAddressDialog` (paste fresh URL/headers for expired `403`/`410` downloads).
  13. `PowerCountdownDialog` (cancelable shutdown/hibernate countdown).
  14. `TaskbarMiniWidgetWindow` (compact speed + progress + 5-mode quick switcher, OS-adapted placement).
  15. `DropZoneWindow` (floating drag-and-drop URL/torrent target).
  16. `DonateWindow` (author info & bundled QR assets).
- **22 Built-In Themes & 12 OS Skins:** Exact color palettes, dark/light variants, corner radii, gloss/bevel styling, and titlebar chrome layouts (including macOS left-aligned traffic lights on `MacOsAqua` / `MacOsGraphite`, WinXP Luna/Olive/Royale glossy bars, Win7 Aero glass, Win8 Metro `0px`, Win98 3D bevel, GNOME Adwaita, KDE Breeze, Ubuntu Yaru, Windows 11 Fluent, plus `Emerald`, `Nord`, `Dracula`, `Catppuccin`, `TokyoNight`, `Gruvbox`, `Solarized`, `Sunset`, `Cyberpunk`, `HighContrast`).
- **Localization:** Full bilingual English (`en`) and Vietnamese (`vi`) string packs with `system` locale auto-detection and runtime switching without restart.
- **Zero-CPU Idle Discipline:** Engine snapshot push subscription ticks only while active downloads > 0 (or UI interaction occurs); when idle, redraws stop completely so CPU remains ~0%.

### 6.9 Auto-Updater, Packaging & CI/CD
- **GitHub Releases Auto-Updater (`GitHubAppUpdater`):** Queries `https://api.github.com/repos/longtygu/JustDownIt_V2_Rust/releases/latest`, compares semver (`v1.x.y`), downloads the matching OS/arch artifact + `SHA256SUMS.txt`, verifies SHA-256, and preserves 100% of user data (`config.json`, `justdownit.db`, `bin/`, `torrent-cache/`).
  - **Install-mode update semantics *(Builder Call)*:**
    - *Windows Portable / Linux `.AppImage` / `.tar.gz`:* Verify SHA-256 and apply in-place atomic swap (or spawn helper script after exit).
    - *Windows Inno Setup:* Verify SHA-256 and launch the downloaded setup `.exe`.
    - *macOS `.app`/`.dmg` & Linux `.deb`:* Verify SHA-256 and open the downloaded `.dmg` / reveal `.deb` package with OS install prompt (never silently invoking `sudo`).
- **Simultaneous 3-OS Packaging (Initial 4 Targets):**
  - **Windows (`x86_64`):** Inno Setup 6 installer (`JustDownIt-V2-<ver>-win-x64-setup.exe`) + Portable `.zip`.
  - **Linux (`x86_64`):** `.AppImage` (universal portable) + `.deb` (Debian/Ubuntu) + `.tar.gz` portable archive.
  - **macOS (`aarch64` & `x86_64` — separate `.dmg` per arch for minimal download size):** Ad-hoc signed `JustDownIt V2.app` inside `.dmg` (`JustDownIt-V2-<ver>-macos-arm64.dmg`, `JustDownIt-V2-<ver>-macos-x64.dmg`) + `.tar.gz`.
- **CI/CD Matrix (`.github/workflows/ci.yml` & `release.yml`):** Automated `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`, `cargo audit` & `cargo deny check`, and artifact builds across `windows-latest`, `ubuntu-22.04`, `macos-14` (`aarch64-apple-darwin`), and `x86_64-apple-darwin` (Intel macOS runner or cross-target on macOS), publishing `SHA256SUMS.txt` on GitHub Releases.

---

## 7. Security & Verification Standards

1. **Memory & Code Safety:** `#![forbid(unsafe_code)]` on `jdi-core`, `jdi-data`, `jdi-web`, `jdi-native-host`, and `jdi-desktop`. All OS FFI confined to `jdi-platform`.
2. **Dependency Hygiene:** `cargo audit` & `cargo deny` (license + advisory checks) enforced in CI; prefer pure-Rust crypto/TLS (`rustls`, `ring`/`aws-lc-rs`, `sha2`, `md-5`, `aes-gcm`, `subtle`) to avoid system OpenSSL version mismatches across Linux distros.
3. **Network & Filesystem Hardening:**
   - Strict filename sanitization (strip path separators, `..`, Windows reserved names `CON`/`NUL`/`PRN`/`COM1`–`LPT9`, control characters) on all platforms so downloads stay portable across filesystems.
   - Zip-Slip canonical prefix verification & Zip-Bomb ratio/max-total-bytes cap in archive extractor.
   - Cross-origin stripping of `Authorization`/`Cookie`/`Referer` on HTTP redirects and multi-mirror requests.
   - Never pass secrets/cookies/tokens via process CLI arguments (use stdin or `0600` ephemeral files deleted immediately).
4. **Automated Test Parity:** Port and expand v0.2.7's test suite across all milestones: unit tests (segment coordinator, work-stealing, 64B overlap, backpressure, hash verifier, filename sanitization, categorization, batch expander, remote ZIP, Aria2 JSON-RPC, MCP, theme/external importer, i18n), local HTTP/FTP/SFTP integration tests, crash-recovery & chaos tests, and platform-specific tests executed in the 3-OS CI matrix.

---

## 8. Left to the Builder

The following implementation details are intentionally left to the planning/implementation phase:
- Exact crate patch versions resolved at workspace initialization (pinned immediately in `Cargo.lock`).
- Internal file/module decomposition inside each crate and exact `iced` widget helper structure.
- Milestone ordering and parallel execution breakdown in the implementation plan (e.g., Core+Data → Platform+IPC → Protocols+Torrent+Media → WebAPI → Desktop UI & Themes → Packaging+CI).
- Specific choice of Linux `tray-icon` vs `ksni` backend wiring and `iced` `0.13` vs `0.14` stable crate version based on `crates.io` availability at scaffold time.
