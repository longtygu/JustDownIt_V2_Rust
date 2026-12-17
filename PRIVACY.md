# Privacy Policy

**Last updated:** 2026  
**Applies to:** JustDownIt V2 Desktop (`jdi-desktop`), Native Host (`jdi-native-host`), and the **JustDownIt Browser Integration** MV3 Extension.

## 1. Summary: Zero Telemetry, Zero Accounts, Local-First
- JustDownIt V2 collects **zero telemetry**, **zero analytics**, **zero crash reports**, and requires **no user account**.
- The developer (`Longtygu`) operates **no central servers** and never receives your browsing history, download URLs, filenames, cookies, or credentials.

## 2. Browser Extension Data Handling
To intercept downloads and detect media streams, the JustDownIt Browser Integration extension requests permissions such as `downloads`, `nativeMessaging`, `storage`, `webRequest`, `activeTab`, `cookies`, and `<all_urls>`:
- **Strict Local-Only Communication:** Download URLs, filenames, referrers, headers, and session cookies captured by the extension are sent **exclusively** to the JustDownIt V2 desktop application running on **your own computer** via OS Native Messaging (`com.justdownit.nativehost`) or the loopback bridge (`127.0.0.1:17891`).
- **No External Transmission:** The extension never sends your data to any third-party server.
- **Local Storage:** Extension preferences (domain ignore lists, file-size threshold, monitored extensions) are stored locally in `chrome.storage.local` / `browser.storage.local`.

## 3. Local Credential Encryption
Sensitive values stored by the desktop app (remote API keys, proxy passwords, download cookies/headers, Debrid API keys) are encrypted at rest using OS-native secret storage (Windows DPAPI, macOS Keychain, Linux Secret Service / local `0600` key) and ephemeral `0600` zeroized cookie files for `yt-dlp`.

## 4. Optional External Network Requests
JustDownIt V2 only connects to external endpoints when you explicitly use or enable a feature:
1. **Download Sources:** Directly connects to the URLs, mirrors, or BitTorrent peers you request.
2. **Update Checker (opt-out in Settings):** Queries `https://api.github.com/repos/longtygu/JustDownIt_V2_Rust/releases/latest` (no personal identifiers sent).
3. **Optional Tool Updates (on-demand):** Downloads `yt-dlp` / `FFmpeg` directly from their official GitHub releases when you click Update.
4. **SponsorBlock (opt-in in Media Download dialog):** Queries `https://sponsor.ajay.app/api/skipSegments/<4-hex-prefix>` using only the first 4 hex characters of `SHA-256(video_id)` so the exact video ID is never disclosed.
5. **Debrid Providers (opt-in in Settings):** Sends links only to the Debrid provider you explicitly configure with your own API key.
6. **LAN Remote Web UI / Aria2 / MCP (disabled by default):** Only listens on your network when explicitly enabled and requires a 256-bit API key.

## 5. Contact
Questions or privacy reports can be submitted through the official repository:
`https://github.com/longtygu/JustDownIt_V2_Rust/issues`
