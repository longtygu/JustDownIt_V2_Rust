# Security Policy

## Supported Versions
Only the latest release of **JustDownIt V2** receives security fixes.

## Reporting a Vulnerability
Please report security vulnerabilities **privately** using GitHub Security Advisories instead of opening a public issue:
- `https://github.com/longtygu/JustDownIt_V2_Rust/security/advisories/new`

Please include:
- OS, architecture, and JustDownIt V2 version
- Affected crate/component (`jdi-core`, `jdi-data`, `jdi-platform`, `jdi-web`, `jdi-native-host`, `jdi-desktop`, or `extension`)
- Steps to reproduce or proof-of-concept and impact assessment

## Memory & Security Hardening Architecture
- `#![forbid(unsafe_code)]` enforced on all workspace crates except isolated OS FFI in `jdi-platform`.
- Owner-SID Windows Named Pipe / Unix `0600` Domain Socket for Local IPC; strict Origin + Host + `X-JDI-Client` checks on `127.0.0.1:17891`.
- Constant-time SHA-256 API key verification + per-IP failure rate limiting on opt-in LAN Web UI, Aria2 JSON-RPC, and HTTP MCP.
- Zip-Slip, Zip-Bomb, symlink-escape, cross-origin credential stripping, and Windows Mark-of-the-Web (`:Zone.Identifier`) protections.

## Verifying Official Releases
Every official GitHub Release is built directly by GitHub Actions from this repository and includes:
1. **Sigstore Build Provenance Attestation**:
   ```bash
   gh attestation verify <downloaded-file> -R longtygu/JustDownIt_V2_Rust
   ```
2. **SHA-256 Checksum Manifest (`SHA256SUMS.txt`)**:
   ```bash
   sha256sum -c SHA256SUMS.txt --ignore-missing
   ```
