# Phase 4 Implementation Plan — `jdi-desktop` (Pure Rust `iced` Multi-Window UI)

## Goal
Build the complete cross-platform desktop UI (`crates/jdi-desktop`) for **JustDownIt V2 (v1.0.0)** in Pure Rust using `iced 0.13` (`iced::daemon`, `#![forbid(unsafe_code)]`), defaulting to the `tiny-skia` CPU 2D renderer with an opt-in `wgpu` GPU toggle in Settings, matching v0.2.7 feature parity across Windows, Linux, and macOS.

## Architecture & Module Layout
- `crates/jdi-desktop/src/lib.rs`: Library exports (`theme`, `i18n`, `format`, `backend`, `state`, `tray`, `widgets`, `views`) enabling headless unit & integration tests.
- `crates/jdi-desktop/src/main.rs`: CLI argument parsing (`--minimized`, URLs/magnets/torrents), early `ICED_BACKEND` selection (`tiny-skia` default vs `wgpu`), `SingleInstanceGuard` + IPC forwarding, and `iced::daemon` entrypoint.
- `crates/jdi-desktop/src/theme/`:
  - `mod.rs`: 25 built-in presets (15 OS Skins + 10 Styles), `OsChromeStyle`, `AppearancePaletteBuilder::build`, and `iced` style builders.
  - `importer.rs`: `ExternalThemeImporter` (JustDownIt `.json` import/export, Base16/Base24 `.yaml`/`.yml`, `pywal` `colors.json`).
- `crates/jdi-desktop/src/i18n/mod.rs`: Instant runtime switching across `system`, `vi`, `en`, `ru`, `ja`, `ko`, `th`, `de`.
- `crates/jdi-desktop/src/format.rs`: Human-readable sizes, speeds, ETAs, file-type badges, and status colors.
- `crates/jdi-desktop/src/backend.rs`: Unified service container wiring `jdi-core`, `jdi-data`, `jdi-platform`, and `jdi-web` (Engine, SQLite repos, Queue/Scheduler, EcoPower, PostProcessor, LocalIpcBridgeServer, RemoteWebHostService, Media/Torrent/Updater/BrowserInstaller).
- `crates/jdi-desktop/src/tray.rs`: Safe cross-platform `tray-icon` controller.
- `crates/jdi-desktop/src/widgets/`:
  - `titlebar.rs`: Authentic OS Chrome Titlebar (15 OS styles + Update Banner).
  - `speed_graph.rs`: Live Canvas Throughput Speed Graph.
  - `segments_bar.rs`: Dynamic Segments (`Compact Unified Bar` Canvas + `Detailed Cards`).
- `crates/jdi-desktop/src/state.rs`: Multi-window `iced::daemon` state, `WindowKind`, `Message`, filtering, clipboard monitor, and async command orchestration.
- `crates/jdi-desktop/src/views/`:
  - `main_window.rs`: Full primary window (Toolbar, Sidebar, Bulk/Single Selection Bar, Download Table, Live Inspector, 5-Mode Performance Selector).
  - `settings_window.rs`: Complete 8-tab Settings Studio (General, Appearance, Downloads, Post-Processing, Integrations, Updates, Diagnostics, About).
  - `dialogs.rs`: All 15 secondary & floating windows (`AddDownload`, `BatchDownload`, `MediaDownload`, `MediaConverter`, `TorrentSelection`, `BrowserDownloadPopup`, `RemoteZipPicker`, `RefreshAddress`, `TaskDetails`, `QueueManager`, `CategoryRules`, `Donate`, `PowerCountdown`, `TaskbarMiniWidget`, `DropZone`).

## Verification Gates
- `#![forbid(unsafe_code)]` enforced on `jdi-desktop`.
- Headless integration tests (`crates/jdi-desktop/tests/desktop_ui_logic.rs`) verifying all 25 theme presets, palette math, `.json`/Base16/`pywal` theme import/export, all 7 locales + `system` resolution, formatters, and filtering/state transitions.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -j 2 -- -D warnings`, and `cargo test --workspace -j 2` 100% green.
