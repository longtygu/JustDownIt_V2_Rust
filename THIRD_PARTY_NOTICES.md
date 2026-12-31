# Third-Party Software & Dependency Notices

**JustDownIt V2** itself is licensed under the **Apache License, Version 2.0** (see [LICENSE](LICENSE) and [NOTICE](NOTICE)).

## 1. External Tools NOT Bundled in Releases

To respect upstream licenses and multimedia codec patent rules, **JustDownIt V2 release packages do NOT bundle `yt-dlp` or `FFmpeg` binaries**. When a user explicitly requests them from **Settings → Updates** (or installs them on their system `PATH`), they are downloaded directly from official upstream releases and remain governed by their own licenses:

- **yt-dlp** (`https://github.com/yt-dlp/yt-dlp`) — The Unlicense (Public Domain)
- **FFmpeg** (`https://ffmpeg.org`) — LGPL v2.1+ / GPL v2+ depending on the upstream build configuration selected by the user

## 2. Bundled Fonts & Design Attribution

- **Google Noto Sans** (`https://github.com/notofonts/noto-fonts`) — SIL Open Font License, Version 1.1 (OFL-1.1). `NotoSans-Regular.ttf` and `NotoSans-Bold.ttf` are embedded in `jdi-desktop` as the default cross-platform multilingual UI font with full Vietnamese, Latin, Greek, and Cyrillic glyph support.
- **Prism Download Manager** (`https://github.com/FortoGraphy/prism-download-manager`) — MIT License, Copyright (c) 2026 Jan Sechovec and Prism contributors. Inspired selected patterns in `jdi-core::engine::zone`, `jdi-core::media::converter` (Shrink-to-Size), `jdi-core::media::sponsorblock`, `jdi-native-host` (Stdio MCP/CLI), and Sigstore build provenance in Release CI.

## 3. Rust Crate Dependencies

All Rust crate dependencies are automatically audited in CI via `cargo-deny` (see [deny.toml](deny.toml)) to allow only permissive / weak-copyleft open-source licenses (`MIT`, `Apache-2.0`, `Apache-2.0 WITH LLVM-exception`, `BSD-2-Clause`, `BSD-3-Clause`, `BSL-1.0`, `CC0-1.0`, `ISC`, `MPL-2.0`, `Zlib`, `Unicode-3.0`, `CDLA-Permissive-2.0`, `OpenSSL`).

Major crates include:
- `iced` (MIT) — Cross-platform Pure-Rust GUI (`tiny-skia` / `wgpu`)
- `tokio`, `axum`, `reqwest`, `hyper`, `rustls` (MIT / Apache-2.0) — Async networking & TLS
- `rusqlite` with bundled SQLite (MIT / Public Domain) — Local WAL persistence
- `librqbit` (Apache-2.0) — Embedded BitTorrent engine
- `russh` / `russh-sftp` / `suppaftp` (Apache-2.0 / MIT) — SFTP & FTPS protocols
- `tray-icon` / `muda` / `rfd` / `arboard` / `notify-rust` (MIT / Apache-2.0) — Native OS desktop integration

## 4. Trademarks

All product names, browser names, operating system names, and logos mentioned for compatibility or visual themes (e.g., Windows, macOS, Linux, Chrome, Edge, Firefox, Brave, Vivaldi, YouTube, Hugging Face, etc.) are trademarks of their respective owners. JustDownIt V2 is an independent open-source project and is not affiliated with, endorsed by, or sponsored by any of those entities.
