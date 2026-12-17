# Phase 5 Implementation Plan — Cross-OS Packaging, Release CI & Final Verification

## Goal
Package **JustDownIt V2 (`v1.0.0`)** consistently across all 4 initial release targets (`win-x64`, `linux-x64`, `macos-arm64`, `macos-x64`), wire automated GitHub Actions release builds with `SHA256SUMS.txt` verification, add crash-recovery chaos tests, and verify release binaries locally.

## Release Asset Contract (1:1 with `GitHubAppUpdater::select_release_asset`)
- `JustDownIt-V2-v{VERSION}-win-x64-setup.exe` (Inno Setup 6, unsigned)
- `JustDownIt-V2-v{VERSION}-win-x64-portable.zip` (Portable ZIP)
- `JustDownIt-V2-v{VERSION}-linux-x64.deb` (Debian/Ubuntu `.deb`)
- `JustDownIt-V2-v{VERSION}-linux-x64.AppImage` (Portable AppImage)
- `JustDownIt-V2-v{VERSION}-linux-x64.tar.gz` (Portable tarball)
- `JustDownIt-V2-v{VERSION}-macos-arm64.dmg` (Apple Silicon `.app`, ad-hoc `codesign --sign -`)
- `JustDownIt-V2-v{VERSION}-macos-x64.dmg` (Intel `.app`, ad-hoc `codesign --sign -`)
- `SHA256SUMS.txt` (SHA-256 manifest for every artifact)

## Deliverables
1. `[profile.release]` optimization in `Cargo.toml` (`lto = "thin"`, `strip = "symbols"`, `codegen-units = 1`).
2. `packaging/windows/{JustDownIt.iss,package-windows.ps1}`
3. `packaging/linux/{justdownit-v2.desktop,package-linux.sh}`
4. `packaging/macos/{Info.plist,package-macos.sh}`
5. `.github/workflows/release.yml` (tag-triggered `v*` 4-target matrix + checksum aggregation + GitHub Release draft/publish).
6. Comprehensive `README.md` with architecture, build instructions, unsigned/ad-hoc installation notes, and SHA-256 verification steps.
7. `crates/jdi-core/tests/chaos_recovery.rs` simulating abrupt crash recovery + resume SHA-256 integrity.
8. Local release build (`jdi-desktop.exe`, `jdi-native-host.exe`), portable ZIP smoke test, binary size measurement, and full workspace `fmt` / `clippy` / `test` verification.
