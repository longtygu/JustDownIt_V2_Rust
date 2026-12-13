# JustDownIt V2 — Phase 1: Workspace, Data, Platform & Adaptive HTTP Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` (recommended) or `superpowers:executing-plans` to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Bootstrap the `JustDownIt_V2` Rust workspace (`v1.0.0`), port the v0.2.7-compatible SQLite WAL storage and `config.json` settings layer, build the Windows/Linux/macOS `jdi-platform` abstraction layer, and deliver a fully verified adaptive multi-segment HTTP download engine (`jdi-core`).

**Architecture:** Clean Cargo workspace separating domain/engine (`jdi-core`), SQLite WAL persistence (`jdi-data`), OS FFI wrappers (`jdi-platform`), and placeholder crates for subsequent phases (`jdi-web`, `jdi-native-host`, `jdi-desktop`). All `unsafe` OS calls are strictly confined to `jdi-platform`; every other crate enforces `#![forbid(unsafe_code)]`.

**Tech Stack:** Rust (stable, edition 2021, resolver 2), `tokio`, `reqwest`/`hyper`/`rustls`, `rusqlite` (bundled), `serde`/`serde_json`, `sha2`, `md-5`, `sha1`, `crc32fast`, `base64`, `aes-gcm`, `keyring`, `windows-sys` (Win), `libc` (Unix), `thiserror`, `tracing`, `chrono`, `uuid`, `url`, `wiremock`/`axum` (dev-only local test servers).

**Spec:** [docs/superpowers/specs/2026-12-13-justdownit-v2-rust-design.md](file:///e:/WORK/GoogleAntiGravity/JustDownIt_V2/docs/superpowers/specs/2026-12-13-justdownit-v2-rust-design.md)

*(Roadmap note: This is **Phase 1 of 5**. Subsequent plans will cover Phase 2: Multi-Protocol/Media/Torrent/Automation/PostProcessor, Phase 3: IPC/NativeHost/BrowserInstaller/WebAPI+Aria2+MCP, Phase 4: `jdi-desktop` `iced` UI + 22 Themes/12 OS Skins + EN/VI, and Phase 5: 3-OS Packaging/CI Release/Chaos Audit.)*

## Global Constraints

- **Product & Version:** `JustDownIt V2`, initial workspace version `1.0.0`, repository `https://github.com/longtygu/JustDownIt_V2_Rust.git`, MIT license.
- **Safety:** `#![forbid(unsafe_code)]` at crate root of `jdi-core`, `jdi-data`, `jdi-web`, `jdi-native-host`, `jdi-desktop`; all `unsafe` confined to `jdi-platform` with `// SAFETY:` comments.
- **Cross-platform compilation:** Every commit must compile and pass unit tests on Windows (`x86_64-pc-windows-msvc`), Linux (`x86_64-unknown-linux-gnu`), and macOS (`aarch64-apple-darwin` & `x86_64-apple-darwin`), with `cargo clippy --all-targets -- -D warnings`.
- **v0.2.7 Data Compatibility:** Exact SQLite WAL PRAGMAs (`WAL`, `NORMAL`, `busy_timeout=5000`, `foreign_keys=ON`, `temp_store=MEMORY`, `cache_size=-8000`), migrations `001_InitialSchema` + `002_MirrorsAndSequential`, identical enum integer discriminants, camelCase `config.json` keys, and Windows DPAPI `dpapi:v1:` UTF-8 + `"JustDownIt.DPAPI.v1"` entropy compatibility.
- **Fixed Constants:** `MIN_STEAL_THRESHOLD = 524_288`, `DEFAULT_BLOCK_SIZE_BYTES = 1_048_576`, `OVERLAP_VERIFY_BYTES = 64`, `DEFAULT_LOOPBACK_PORT = 17891`, `DEFAULT_WEB_API_PORT = 17890`, `EXTENSION_ID = "lomdfpfjmjbepcoifmjbanlmkdojcgjh"`, `NATIVE_HOST_NAME = "com.justdownit.nativehost"`.
- **No secrets in CLI args or logs:** Never log or pass cookies/API keys/tokens in process arguments.

## Review Focus

1. **Silent remote file mutation on resume without `ETag`/`If-Range`:** Server serves different bytes for the same URL after a pause; the 64-byte overlap verifier must detect mismatch, emit `RemoteResourceChanged`, and refuse to silently corrupt the `.jdi.part` file (tested in Task 6).
2. **Cross-origin redirect / mirror credential leak:** Primary URL has `Authorization` and `Cookie` headers and redirects or mirrors to a different host; `HttpProtocolHandler` and `MirrorPool` must strip `Authorization`, `Cookie`, and `Referer` on cross-origin hops (tested in Task 6).
3. **Hostile filenames from `Content-Disposition` or URL path:** Payloads like `../../etc/passwd`, `CON.txt`, `foo\0bar`, or RFC 5987 UTF-8/percent-encoded names must sanitize safely across Windows, Linux, and macOS without escaping `save_directory` (tested in Task 5).
4. **Concurrent SQLite writers hitting `SQLITE_BUSY`:** Rapid chunk checkpoint flushes contending with queue/log writes must retry with jittered exponential backoff (5 attempts: 25→400 ms) instead of failing the download (tested in Task 3).
5. **Slow disk / unbounded write-buffer RAM growth:** When disk writes stall, `DiskBackpressureController` must block network readers once total in-flight buffers reach `max_write_buffer_ram_mb` rather than growing heap memory unboundedly (tested in Task 5).

---

## File Structure (Phase 1)

```text
JustDownIt_V2/
├── Cargo.toml
├── deny.toml
├── .gitignore
├── .github/workflows/ci.yml
├── extension/                                # Synced MV3 extension from ../JustDownIt
├── assets/                                   # AppIconSource.png, AppIcon.ico, Donate/*.jpg
└── crates/
    ├── jdi-core/
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs                        # #![forbid(unsafe_code)]
    │       ├── error.rs                      # CoreError enum
    │       ├── models/
    │       │   ├── mod.rs
    │       │   ├── enums.rs                  # Exact v0.2.7 integer discriminants
    │       │   ├── download.rs               # DownloadItem, DownloadChunk, DownloadRequest, Snapshots
    │       │   ├── settings.rs               # PortableSettings (camelCase config.json), SiteRule, CustomPostProcessRule
    │       │   └── automation.rs             # DownloadQueue, CategoryRule, DownloadLogEntry, ByteRange
    │       ├── traits.rs                     # Repository traits, PlatformServices trait, ProtocolHandler trait
    │       ├── settings_store.rs             # Atomic config.json load/save + SecretProtector hooks
    │       ├── text.rs                       # FilenameEncodingHelper (RFC 5987/6266) + cross-OS filename sanitizer
    │       ├── engine/
    │       │   ├── mod.rs
    │       │   ├── segment_coordinator.rs    # Thread-safe dynamic segmentation + 512 KiB work-stealing
    │       │   ├── backpressure.rs           # Semaphore-based RAM cap (16–1024 MB)
    │       │   ├── zero_merge_writer.rs      # Sparse prealloc + ping-pong double-buffered positional writes
    │       │   ├── bandwidth.rs              # Global + per-download async token-bucket limiter
    │       │   ├── hash_verifier.rs          # Streaming MD5, SHA-1, SHA-256, SHA-512
    │       │   ├── block_integrity.rs        # Stateless 1 MiB SHA-256 block diff & range merger
    │       │   ├── remote_zip.rs             # HTTP Range EOCD/ZIP64 central directory reader + CRC-32 extract
    │       │   ├── preview_server.rs         # Localhost 127.0.0.1 token-gated .jdi.part streaming preview
    │       │   └── download_engine.rs        # Orchestrator: enqueue, probe, start, pause, resume, cancel, refresh, lead-boost
    │       └── protocols/
    │           ├── mod.rs
    │           ├── multi_ip_dns.rs           # Round-robin multi-IP DNS resolver
    │           ├── host_cap_tracker.rs       # 10-min per-host limit_conn learning
    │           ├── host_resolvers.rs         # Google Drive, MediaFire, Gofile, Archive.org
    │           ├── mirror_pool.rs            # same_bytes verification + cross-origin credential stripping
    │           └── http.rs                   # Adaptive HTTP/1.1–2–3 handler + ACK-paced slow-start + 64B overlap
    ├── jdi-data/
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs                        # #![forbid(unsafe_code)]
    │       ├── connection.rs                 # SqlitePool + PRAGMAs + SQLITE_BUSY jittered retry
    │       ├── migrator.rs                   # 001_InitialSchema + 002_MirrorsAndSequential
    │       └── repositories.rs               # Download, Queue, CategoryRule, Settings repository impls
    ├── jdi-platform/
    │   ├── Cargo.toml
    │   └── src/
    │       ├── lib.rs                        # Cross-OS PlatformServicesImpl factory
    │       ├── paths.rs                      # Portable-first + OS data/config/bin/logs dirs
    │       ├── secrets.rs                    # Win DPAPI dpapi:v1:, macOS Keychain, Linux Secret Service + AES-256-GCM fallback
    │       ├── fs.rs                         # Sparse/preallocate + positional write_all_at + free disk space
    │       ├── power.rs                      # EcoQoS/nice/PRIO_DARWIN_BG, anti-sleep, AC/DC, fullscreen, shutdown/hibernate
    │       ├── ipc.rs                        # 4B-LE framing + Win Named Pipe (SID DACL) / Unix Domain Socket (0600)
    │       └── os_integration.rs             # Single-instance guard, autostart, notifications, file/folder reveal
    ├── jdi-web/                              # Phase 3 placeholder crate
    ├── jdi-native-host/                      # Phase 3 placeholder binary
    └── jdi-desktop/                          # Phase 4 placeholder binary
```

---

### Task 1: Toolchain Bootstrap, Git Repo, Cargo Workspace, Assets & CI Skeleton

**Files:**
- Create: `Cargo.toml`, `deny.toml`, `.gitignore`, `.github/workflows/ci.yml`, `LICENSE`
- Create: `crates/jdi-core/Cargo.toml`, `crates/jdi-core/src/lib.rs`
- Create: `crates/jdi-data/Cargo.toml`, `crates/jdi-data/src/lib.rs`
- Create: `crates/jdi-platform/Cargo.toml`, `crates/jdi-platform/src/lib.rs`
- Create: `crates/jdi-web/Cargo.toml`, `crates/jdi-web/src/lib.rs`
- Create: `crates/jdi-native-host/Cargo.toml`, `crates/jdi-native-host/src/main.rs`
- Create: `crates/jdi-desktop/Cargo.toml`, `crates/jdi-desktop/src/main.rs`
- Copy: `extension/` and `assets/` from `../JustDownIt`

**Interfaces:**
- Consumes: Local Windows Rust toolchain (`rustup` + `cargo`), sibling `../JustDownIt` assets.
- Produces: Compiling Cargo workspace (`version = "1.0.0"`), initialized Git repository pointing to `origin = https://github.com/longtygu/JustDownIt_V2_Rust.git`, CI workflow covering `windows-latest`, `ubuntu-22.04`, `macos-14`.

- [ ] **Step 1: Verify/install Rust toolchain (`rustup`, `rustc`, `cargo`) on Windows**

Check `%USERPROFILE%\.cargo\bin`; if missing, install via `winget install --id Rustlang.Rustup -e --accept-source-agreements --accept-package-agreements` and verify `rustc --version` & `cargo --version`.

- [ ] **Step 2: Initialize Git repo & remote in `JustDownIt_V2`**

Run:
```powershell
git init -b main
git remote add origin https://github.com/longtygu/JustDownIt_V2_Rust.git
```
Verify `git remote -v` lists `https://github.com/longtygu/JustDownIt_V2_Rust.git`.

- [ ] **Step 3: Create workspace root files (`Cargo.toml`, `.gitignore`, `LICENSE`, `deny.toml`, `.github/workflows/ci.yml`) and 6 crate manifests**

- `Cargo.toml`: `[workspace]` with `resolver = "2"`, `members = ["crates/*"]`, `[workspace.package]` setting `version = "1.0.0"`, `edition = "2021"`, `license = "MIT"`, `repository = "https://github.com/longtygu/JustDownIt_V2_Rust"`, and `[workspace.dependencies]` pinning shared crates.
- All crates except `jdi-platform` start with `#![forbid(unsafe_code)]`.
- `deny.toml`: allows `MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `MPL-2.0`, `Zlib`, `Unicode-3.0`.
- `.github/workflows/ci.yml`: matrix over `windows-latest`, `ubuntu-22.04`, `macos-14` running `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --workspace`.

- [ ] **Step 4: Copy `extension/` and `assets/` from `../JustDownIt`**

Copy `E:\WORK\GoogleAntiGravity\JustDownIt\src\JustDownIt.BrowserExtension\*` → `extension/` and `AppIconSource.png`, `AppIcon.ico`, `Donate\*` → `assets/`.

- [ ] **Step 5: Verify workspace compiles cleanly**

Run: `cargo check --workspace` and `cargo test --workspace`
Expected: `Finished` with 0 errors and 0 warnings.

- [ ] **Step 6: Commit**

```powershell
git add .
git commit -m "chore: initialize JustDownIt V2 v1.0.0 Rust workspace, assets, and 3-OS CI"
```

---

### Task 2: Domain Models, v0.2.7 Settings Compatibility & Trait Contracts (`jdi-core`)

**Files:**
- Create: `crates/jdi-core/src/error.rs`
- Create: `crates/jdi-core/src/models/mod.rs`
- Create: `crates/jdi-core/src/models/enums.rs`
- Create: `crates/jdi-core/src/models/download.rs`
- Create: `crates/jdi-core/src/models/settings.rs`
- Create: `crates/jdi-core/src/models/automation.rs`
- Create: `crates/jdi-core/src/traits.rs`
- Create: `crates/jdi-core/src/settings_store.rs`
- Modify: `crates/jdi-core/src/lib.rs`
- Test: `crates/jdi-core/tests/models_and_settings.rs`

**Interfaces:**
- Consumes: Workspace crates from Task 1.
- Produces:
  - Enums with `TryFrom<i32>` & `as_i32()`: `DownloadProtocol` (`Http=0..Torrent=4`), `DownloadStatus` (`Queued=0..Canceled=9`), `ChunkState` (`Pending=0..Failed=3`), `AuthType` (`0..4`), `ProxyType` (`0..3`), `HashAlgorithmType` (`Md5=0, Sha1=1, Sha256=2, Sha512=3`), `PostCompletionAction` (`0..2`), `CategoryRuleType` (`0..2`), `DownloadPerformanceMode` (`Eco=0..Auto=4`).
  - Structs: `DownloadItem`, `DownloadChunk`, `DownloadRequest`, `ProxyConfig`, `ProbeResult`, `ChunkSnapshot`, `DownloadProgressSnapshot`, `EngineSnapshot`, `DownloadQueue`, `CategoryRule`, `DownloadLogEntry`, `ByteRange`, `SiteRule`, `CustomPostProcessRule`, `PortableSettings` (with `#[serde(rename_all = "camelCase", default)]` matching every key in v0.2.7 `PortableSettings`).
  - `PortableSettingsStore::new(path, secret_protector)` with `async fn load(&self) -> Result<PortableSettings>` and `async fn save(&self, settings: &PortableSettings) -> Result<()>`.
  - Traits: `SecretProtector`, `DownloadRepository`, `QueueRepository`, `CategoryRuleRepository`, `SettingsRepository`, `PlatformFs`, `PlatformPower`, `PlatformServices`.

- [ ] **Step 1: Write failing unit tests in `crates/jdi-core/tests/models_and_settings.rs`**

Tests must assert:
- `test_enum_discriminants_match_v027`: round-trip integer discriminants for `DownloadProtocol`, `DownloadStatus`, `ChunkState`, `DownloadPerformanceMode`.
- `test_portable_settings_deserializes_v027_camel_case_json`: parses a realistic v0.2.7 `config.json` fixture (including `defaultMaxConnections`, `maxWriteBufferRamMb`, `siteRules`, `customPostProcessRules`, `remoteWebApiKey`, `debridApiKey`, `enableAria2Rpc`, `enableMcpServer`).
- `test_settings_store_protects_secrets_and_writes_atomically`: saves with mock `SecretProtector`, confirms on-disk JSON stores protected ciphertext for `remoteWebApiKey` and `debridApiKey`, and reloads plaintext transparently.
- `test_apply_performance_mode_matches_v027_rules`: asserts `Eco`, `Balance`, `Turbo`, `Heavy24x7`, `Auto` flags.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p jdi-core --test models_and_settings`
Expected: FAIL (missing modules/types).

- [ ] **Step 3: Implement models, `CoreError`, traits, and `PortableSettingsStore`**

Implement all files listed under Task 2. `PortableSettingsStore::save` writes to `<path>.tmp`, syncs file data, and atomically renames over `<path>`.

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p jdi-core --test models_and_settings` and `cargo clippy -p jdi-core --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/jdi-core
git commit -m "feat(core): add v0.2.7-compatible domain models, traits, and atomic settings store"
```

---

### Task 3: SQLite WAL Persistence & v0.2.7 Schema Compatibility (`jdi-data`)

**Files:**
- Create: `crates/jdi-data/src/connection.rs`
- Create: `crates/jdi-data/src/migrator.rs`
- Create: `crates/jdi-data/src/repositories.rs`
- Modify: `crates/jdi-data/src/lib.rs`
- Test: `crates/jdi-data/tests/sqlite_repositories.rs`

**Interfaces:**
- Consumes: `jdi-core` models and repository traits (`DownloadRepository`, `QueueRepository`, `CategoryRuleRepository`, `SettingsRepository`).
- Produces:
  - `SqliteDatabase::open(path: &Path) -> Result<Self>` (applies exact PRAGMAs: `journal_mode=WAL`, `synchronous=NORMAL`, `busy_timeout=5000`, `foreign_keys=ON`, `temp_store=MEMORY`, `cache_size=-8000`; wraps writes in jittered exponential backoff retry up to 5 attempts: 25→50→100→200→400 ms on `SQLITE_BUSY`/`SQLITE_LOCKED`).
  - `SqliteDatabase::migrate(&self) -> Result<()>` applying `001_InitialSchema` and `002_MirrorsAndSequential` idempotently.
  - `SqliteDownloadRepository`, `SqliteQueueRepository`, `SqliteCategoryRuleRepository`, `SqliteSettingsRepository`.

- [ ] **Step 1: Write failing tests in `crates/jdi-data/tests/sqlite_repositories.rs`**

Tests must assert:
- `test_migrations_apply_idempotently_and_seed_default_queues`: verifies `schema_migrations` has versions `1` & `2`, default queues `'main'` (`max_concurrent=4`, `is_default=1`) and `'night'` (`max_concurrent=2`, `schedule_enabled=1`, `00:00`–`06:00`) exist, and `downloads` has `mirror_urls_json` and `sequential_mode`.
- `test_v027_schema_roundtrip_downloads_chunks_logs`: upserts a `DownloadItem` with mirrors + sequential flag, saves/reads `DownloadChunk` rows, appends/reads `DownloadLogEntry` rows, verifies cascade delete.
- `test_concurrent_writers_survive_sqlite_busy`: spawns 8 concurrent tokio tasks writing progress/chunks/logs simultaneously to the same temp SQLite file (Review Focus #4) and verifies zero `SQLITE_BUSY` failures.
- `test_wal_checkpoint_and_log_pruning`: verifies `checkpoint_wal()` and `prune_old_logs(keep_per_download)` succeed cleanly.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p jdi-data --test sqlite_repositories`
Expected: FAIL.

- [ ] **Step 3: Implement `connection.rs`, `migrator.rs`, and `repositories.rs`**

Use `tokio::task::spawn_blocking` around `rusqlite` connections so async Tokio workers are never blocked.

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p jdi-data` and `cargo clippy -p jdi-data --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/jdi-data
git commit -m "feat(data): implement SQLite WAL storage with v0.2.7 migrations and busy retry"
```

---

### Task 4: Cross-Platform OS Abstraction Layer (`jdi-platform`)

**Files:**
- Create: `crates/jdi-platform/src/paths.rs`
- Create: `crates/jdi-platform/src/secrets.rs`
- Create: `crates/jdi-platform/src/fs.rs`
- Create: `crates/jdi-platform/src/power.rs`
- Create: `crates/jdi-platform/src/ipc.rs`
- Create: `crates/jdi-platform/src/os_integration.rs`
- Modify: `crates/jdi-platform/src/lib.rs`
- Test: `crates/jdi-platform/tests/platform_services.rs`

**Interfaces:**
- Consumes: `jdi-core` traits (`SecretProtector`, `PlatformFs`, `PlatformPower`, `PlatformServices`).
- Produces:
  - `AppPaths`: `resolve(override_dir: Option<&Path>) -> AppPaths` (portable-first probe, OS fallback: Win `%LOCALAPPDATA%\JustDownIt`, Linux XDG, macOS `~/Library/Application Support/JustDownIt`), helpers `config_file()`, `database_file()`, `bin_dir()`, `logs_dir()`, `torrent_cache_dir()`, `extension_dir()`, `yt_dlp_path()`, `ffmpeg_path()`.
  - `OsSecretProtector`: implements `SecretProtector`. On Windows, uses `CryptProtectData`/`CryptUnprotectData` with prefix `dpapi:v1:` and UTF-8 entropy `"JustDownIt.DPAPI.v1"`. On macOS/Linux, uses `keyring` + local AES-256-GCM fallback (`secret:v2:`) with `0600` keyfile permissions.
  - `OsPlatformFs`: `preallocate_sparse(file, total_bytes)`, `write_all_at(file, offset, buf)`, `read_exact_at(file, offset, buf)`, `free_disk_space_bytes(path)`.
  - `OsPlatformPower`: `set_eco_mode(bool)`, `set_prevent_sleep(bool)`, `power_source() -> PowerSource`, `is_fullscreen_app_active() -> bool`, `execute_power_action(PostCompletionAction)`.
  - `ipc`: `write_frame(writer, json)`, `read_frame(reader)` (4-byte LE uint32, `1..=1_048_576`), `LocalIpcListener` / `LocalIpcClient` (Win Named Pipe with current-user SID DACL; Unix Domain Socket with `0600` perms).
  - `os_integration`: `SingleInstanceGuard`, `set_autostart(bool, exe_path)`, `show_notification(title, body)`, `reveal_in_file_manager(path)`.

- [ ] **Step 1: Write failing tests in `crates/jdi-platform/tests/platform_services.rs`**

Tests must assert:
- `test_app_paths_portable_override_and_subdirectories`: verifies override dir layout (`config.json`, `justdownit.db`, `bin`, `logs`, `torrent-cache`, `extension`).
- `test_secret_protector_roundtrip_and_passthrough_legacy_plaintext`: protects & unprotects secret string, verifies protected prefix (`dpapi:v1:` on Windows, `secret:v2:` on Unix), and verifies unencrypted legacy strings return unchanged on `unprotect`.
- `test_positional_write_and_read_at_and_free_space`: preallocates 4 MiB temp file, writes non-contiguous blocks at offsets `2_097_152` and `0` concurrently, reads back exact bytes, and asserts `free_disk_space_bytes` > 0.
- `test_ipc_framing_rejects_zero_and_oversized_frames`: tests roundtrip JSON framing and rejects length `0` and `1_048_577`.
- `test_local_ipc_server_client_roundtrip`: spawns `LocalIpcListener` on unique test name/socket, connects `LocalIpcClient`, exchanges `ping` → `pong`.
- `test_power_eco_and_awake_calls_never_panic`: exercises `set_eco_mode(true/false)`, `set_prevent_sleep(true/false)`, `power_source()`.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p jdi-platform --test platform_services`
Expected: FAIL.

- [ ] **Step 3: Implement `paths.rs`, `secrets.rs`, `fs.rs`, `power.rs`, `ipc.rs`, `os_integration.rs`**

Guard all OS-specific implementations cleanly with `#[cfg(target_os = "windows")]`, `#[cfg(target_os = "linux")]`, `#[cfg(target_os = "macos")]` and add `// SAFETY:` comments on every `unsafe` block.

- [ ] **Step 4: Run tests on Windows (and check Linux compilation via WSL if Rust available in WSL)**

Run: `cargo test -p jdi-platform` and `cargo clippy -p jdi-platform --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/jdi-platform
git commit -m "feat(platform): add cross-OS paths, DPAPI/keyring secrets, positional fs, power, and secure IPC"
```

---

### Task 5: Engine Building Blocks — Segmentation, Zero-Merge I/O, Backpressure, Integrity & Text (`jdi-core`)

**Files:**
- Create: `crates/jdi-core/src/text.rs`
- Create: `crates/jdi-core/src/engine/mod.rs`
- Create: `crates/jdi-core/src/engine/segment_coordinator.rs`
- Create: `crates/jdi-core/src/engine/backpressure.rs`
- Create: `crates/jdi-core/src/engine/zero_merge_writer.rs`
- Create: `crates/jdi-core/src/engine/bandwidth.rs`
- Create: `crates/jdi-core/src/engine/hash_verifier.rs`
- Create: `crates/jdi-core/src/engine/block_integrity.rs`
- Modify: `crates/jdi-core/src/lib.rs`
- Test: `crates/jdi-core/tests/engine_primitives.rs`

**Interfaces:**
- Consumes: `jdi-core` models & `PlatformFs` trait.
- Produces:
  - `text::parse_content_disposition_filename(header: &str) -> Option<String>` and `text::sanitize_filename(raw: &str) -> String`.
  - `SegmentCoordinator`: `new(chunks)`, `try_acquire_next(worker_id) -> Option<SegmentLease>`, `try_steal_work(worker_id) -> Option<SegmentLease>` (`MIN_STEAL_THRESHOLD = 524_288`), `report_progress(chunk_idx, new_offset)`, `release_to_pending(chunk_idx)`, `mark_completed(chunk_idx)`, `snapshot() -> Vec<DownloadChunk>`.
  - `DiskBackpressureController`: `new(max_ram_mb: usize)` (`16..=1024`), `acquire(bytes: usize) -> OwnedBackpressurePermit`.
  - `ZeroMergeFileWriter`: `open(temp_path, total_bytes, fs, backpressure, buffer_size) -> Result<Self>`, `write_segment_chunk(offset, data) -> Result<()>`, `flush_all() -> Result<()>`, `finalize(final_path) -> Result<()>`.
  - `TokenBucketBandwidthLimiter`: `set_global_limit(bps)`, `set_download_limit(id, bps)`, `throttle(id, bytes)`.
  - `HashVerifier`: `compute(path, algo)` & `verify(path, algo, expected)` supporting MD5, SHA-1, SHA-256, SHA-512.
  - `BlockIntegrityVerifier`: `compute_block_hashes(path, block_size)` (`DEFAULT_BLOCK_SIZE_BYTES = 1_048_576`) & `find_corrupt_ranges(path, expected_hashes, block_size) -> Result<Vec<ByteRange>>`.

- [ ] **Step 1: Write failing tests in `crates/jdi-core/tests/engine_primitives.rs`**

Tests must assert:
- `test_filename_sanitizer_blocks_traversal_and_reserved_names` (Review Focus #3): `../../etc/passwd`, `CON.txt`, `nul`, `a<b>c:d|e?f*g\0`, RFC 5987 `filename*=UTF-8''T%E1%BB%87p%20t%E1%BA%A3i.zip`.
- `test_segment_coordinator_work_stealing_zero_overlap_zero_gaps`: splits 10 MiB across 4 concurrent workers with work-stealing and verifies every byte `[0..10_485_760)` is covered exactly once with no overlap and stops splitting below `524_288` B.
- `test_disk_backpressure_blocks_when_ram_cap_reached` (Review Focus #5): configures `16 MiB` cap, acquires `16 MiB`, verifies next `1 MiB` acquire pends until a permit is dropped.
- `test_zero_merge_writer_out_of_order_writes_and_atomic_finalize`: writes out-of-order chunks via `ZeroMergeFileWriter`, finalizes `.jdi.part` → final file, verifies SHA-256 matches reference bytes.
- `test_block_integrity_verifier_pinpoints_and_merges_corrupt_ranges`: flips 2 bytes in blocks 1 and 2 of a 4 MiB file, verifies `find_corrupt_ranges` returns one merged range `[1_048_576, 3_145_727]`.
- `test_hash_verifier_md5_sha1_sha256_sha512`: verifies exact digests against known test vectors.
- `test_bandwidth_limiter_throttles_burst`: verifies 256 KiB at 512 KiB/s completes within expected timing window.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p jdi-core --test engine_primitives`
Expected: FAIL.

- [ ] **Step 3: Implement `text.rs` and the 6 `engine/` primitive modules**

Use `Arc<AtomicI64>` for each active segment's `end_offset` so workers detect stolen bounds lock-free on every read/write loop iteration.

- [ ] **Step 4: Run tests and clippy**

Run: `cargo test -p jdi-core --test engine_primitives` and `cargo clippy -p jdi-core --all-targets -- -D warnings`
Expected: PASS, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/jdi-core
git commit -m "feat(core): add work-stealing coordinator, zero-merge writer, backpressure, hash & block integrity"
```

---

### Task 6: Adaptive HTTP Engine, Multi-Mirror, Host Resolvers, Remote ZIP & Preview (`jdi-core`)

**Files:**
- Create: `crates/jdi-core/src/protocols/mod.rs`
- Create: `crates/jdi-core/src/protocols/multi_ip_dns.rs`
- Create: `crates/jdi-core/src/protocols/host_cap_tracker.rs`
- Create: `crates/jdi-core/src/protocols/host_resolvers.rs`
- Create: `crates/jdi-core/src/protocols/mirror_pool.rs`
- Create: `crates/jdi-core/src/protocols/http.rs`
- Create: `crates/jdi-core/src/engine/remote_zip.rs`
- Create: `crates/jdi-core/src/engine/preview_server.rs`
- Create: `crates/jdi-core/src/engine/download_engine.rs`
- Modify: `crates/jdi-core/src/lib.rs`, `crates/jdi-core/src/engine/mod.rs`
- Test: `crates/jdi-core/tests/http_engine_integration.rs`

**Interfaces:**
- Consumes: Task 2 models/traits, Task 3 `jdi-data` repos (in integration test), Task 4 `jdi-platform`, Task 5 engine primitives.
- Produces:
  - `MultiIpDnsResolver`: caches `A`/`AAAA` per host, round-robins across all IPs.
  - `HostCapTracker`: learns `limit_conn` per host for 10 minutes on HTTP `503`/`429`/`403` rate-limit responses.
  - `HostResolverService`: resolves interstitial links for Google Drive, MediaFire, Gofile, Archive.org.
  - `MirrorPool`: validates `same_bytes` (head/mid/tail probes), strips `Cookie`/`Authorization`/`Referer` on cross-origin mirrors, evicts failing mirrors.
  - `HttpProtocolHandler`: `probe(req)` (`HEAD` + `Connection: close`, fallback `GET Range: bytes=0-0`), `download(ctx)` with ACK-paced slow-start (`1→2→4→8→16→32→48`), 64-byte resume overlap verification (`CoreError::RemoteResourceChanged`), cross-origin redirect header stripping, and targeted corrupt-range repair.
  - `RemoteZipService`: `list_entries(url, headers)` (HTTP Range EOCD + ZIP64 central directory) & `extract_entry(url, entry, dest, headers)` with CRC-32 check.
  - `HttpPartPreviewServer`: `start(part_path, total_bytes) -> PreviewHandle { url, token }` on `127.0.0.1:0` with Range support & token check.
  - `DownloadEngine`: `new(repo, platform, settings)`, `initialize()`, `enqueue(req)`, `start(id)`, `pause(id)`, `resume(id)`, `cancel(id, delete_files)`, `refresh_url(id, new_url, headers, cookies)`, `subscribe_snapshots()`, `active_snapshots()` — includes lead-file priority boost & `< 400 ms` elastic worker reallocation.

- [ ] **Step 1: Write failing integration tests in `crates/jdi-core/tests/http_engine_integration.rs`**

Spin up an in-process `axum`/`tokio` test HTTP server supporting `HEAD`, `GET`, `Range`, fault injection, `503` concurrency limiting, redirects, and ZIP files. Tests must assert:
- `test_adaptive_multi_segment_download_and_sha256_match`: downloads 8 MiB file with slow-start & work-stealing, verifies exact SHA-256 and DB `Completed` status.
- `test_strict_host_limit_conn_learns_cap_without_failing`: test server returns `503` if > 2 concurrent connections; verifies engine learns cap, yields extra segments to `Pending`, and completes cleanly.
- `test_pause_resume_with_64b_overlap_and_detects_silent_mutation` (Review Focus #1): pauses mid-download, verifies clean resume on unchanged file, then mutates server payload without changing `ETag` and verifies engine fails with `RemoteResourceChanged` instead of corrupting the file.
- `test_cross_origin_redirect_and_mirror_strip_credentials` (Review Focus #2): verifies `Authorization`, `Cookie`, and `Referer` are NOT forwarded to a different host on redirect or mirror fetch.
- `test_refresh_address_resumes_expired_403_download`: pauses/fails on `403`, calls `refresh_url` with fresh URL, resumes from checkpoint to 100%.
- `test_remote_zip_lists_and_extracts_single_entry_with_crc32`: serves a multi-file `.zip` over HTTP Range, lists entries without downloading whole archive, extracts 1 entry, verifies CRC-32.
- `test_preview_server_requires_token_and_serves_ranges`: rejects missing/wrong token with `403`, serves valid `Range` request with `206`.

- [ ] **Step 2: Run test to verify failure**

Run: `cargo test -p jdi-core --test http_engine_integration`
Expected: FAIL.

- [ ] **Step 3: Implement `protocols/*`, `remote_zip.rs`, `preview_server.rs`, and `download_engine.rs`**

Wire `reqwest` with `rustls-tls`, custom redirect policy that strips sensitive headers on cross-origin hops, and `MultiIpDnsResolver`.

- [ ] **Step 4: Run full workspace test suite, fmt, clippy**

Run:
```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
Expected: All tests PASS across `jdi-core`, `jdi-data`, `jdi-platform`, 0 warnings.

- [ ] **Step 5: Commit**

```powershell
git add crates/jdi-core
git commit -m "feat(core): implement adaptive HTTP engine, multi-mirror, remote ZIP, preview server, and integration tests"
```

---

## Self-Review Check (Completed)

1. **Spec coverage (Phase 1 slice):** Workspace layout (§5), MIT/`cargo deny` (§1/§7), 3-OS CI (§6.9), v0.2.7 `config.json` & SQLite WAL `001`/`002` (§6.5), DPAPI/keyring/sparse/positional I/O/power/IPC (§6.6), adaptive HTTP multi-segment engine + work-stealing + backpressure + 64B overlap + block integrity + multi-mirror + host resolvers + remote ZIP + preview server (§6.1) are all mapped to Tasks 1–6. Phases 2–5 are explicitly scoped as follow-up plans so each phase ships verified working code.
2. **Type consistency:** Trait names (`SecretProtector`, `PlatformFs`, `PlatformPower`, `PlatformServices`, `DownloadRepository`, `QueueRepository`, `CategoryRuleRepository`, `SettingsRepository`) and core types (`DownloadItem`, `DownloadChunk`, `PortableSettings`, `SegmentCoordinator`, `DiskBackpressureController`, `ZeroMergeFileWriter`, `DownloadEngine`) match across all 6 tasks.
3. **Review Focus coverage:** All 5 failure modes map directly to named tests in Tasks 3, 5, and 6.
