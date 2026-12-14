# JustDownIt V2 — Phase 2: Multi-Protocol, Media, BitTorrent, Automation & Post-Processing Implementation Plan

> **For agentic workers:** Executing inline (Native) with strict TDD (RED -> GREEN) per task and a fresh whole-branch review at the end of Phase 2.

**Goal:** Deliver full 1:1 parity for all non-HTTP protocols (FTP/FTPS, SFTP, `yt-dlp`/`FFmpeg` Media, BitTorrent/Magnet), Debrid, opt-in TLS impersonation, automation (Categorization, Batch URL Expander, Site Rules, Queues & Scheduler), Eco/Power management, safe Post-Processing, and cross-OS GitHub Releases Auto-Updater.

**Spec:** [docs/superpowers/specs/2026-12-13-justdownit-v2-rust-design.md](file:///e:/WORK/GoogleAntiGravity/JustDownIt_V2/docs/superpowers/specs/2026-12-13-justdownit-v2-rust-design.md)

## Review Focus (Phase 2)
1. **Zip-Slip & Zip-Bomb archive attacks:** Malicious `.zip`/`.tar.gz`/`.7z` containing `../../escape.txt`, absolute paths, symlinks, or high-ratio deflate bombs must be rejected cleanly without writing outside destination or exhausting RAM (tested in Task 3).
2. **Secret leakage via subprocess CLI args:** `yt-dlp` cookies and `curl-impersonate` headers/cookies/proxy credentials must NEVER appear in OS command-line arguments — only `0600` ephemeral files (deleted on exit) or stdin `--config -` (tested in Tasks 4 & 5).
3. **Command injection in `CustomPostProcessRule::RunCommand`:** Filenames containing shell metacharacters (`;`, `&`, `|`, `$()`, backticks) must be passed as literal argv elements, never interpolated into `sh -c` or `cmd /c` (tested in Task 3).
4. **Overnight schedule windows (`22:00` -> `06:00`) & weekday bitmask:** Queue scheduler must evaluate wrap-around midnight windows and weekday masks accurately without starving or double-dispatching queued items (tested in Task 1).
5. **Updater SHA-256 verification & asset selection across Win/Linux/macOS:** `GitHubAppUpdater` must refuse installation on missing/mismatched SHA-256 and select the exact OS+arch artifact (`win-x64`, `linux-x64`, `macos-arm64`, `macos-x64`) (tested in Task 6).

## Tasks
- [ ] Task 1: Automation (`CategorizationService`, `BatchUrlExpander`, `SiteRulesService`, `QueueManager`, `SchedulerService`)
- [ ] Task 2: Eco & Adaptive Power (`EcoPowerService`, `ClipboardUrlParser`)
- [ ] Task 3: Safe `PostProcessor` (Archive extraction `.zip`/`.7z`/`.tar.gz`/external `.rar` with Zip-Slip & Zip-Bomb guards, Malware scan, Auto-Move, FFmpeg Auto-Convert, Custom Rules)
- [ ] Task 4: Media Engine (`YtDlpParser`, `YtDlpMediaEngine`, 3-OS `MediaToolUpdaterService`)
- [ ] Task 5: Multi-Protocol (`FtpProtocolHandler`, `SftpProtocolHandler`, `DebridService`, `TlsImpersonationService`)
- [ ] Task 6: BitTorrent (`TorrentEngine` via `librqbit` + share-ratio observer), `GitHubAppUpdater`, & `DownloadEngine` integration
