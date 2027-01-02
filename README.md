<p align="center">
  <img src="assets/AppIconSource.png" width="120" height="120" alt="JustDownIt V2 Logo">
</p>

<h1 align="center">JustDownIt V2</h1>

<p align="center">
  <b>Trình Quản Lý Tải Xuống Đa Nền Tảng Viết 100% Bằng Pure Rust — Windows · Linux · macOS</b><br>
  <b>High-Speed Cross-Platform Download Manager Rebuilt 100% in Pure Rust</b>
</p>

<p align="center">
  <a href="https://github.com/longtygu/JustDownIt_V2_Rust/actions/workflows/ci.yml"><img alt="CI Status" src="https://github.com/longtygu/JustDownIt_V2_Rust/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/longtygu/JustDownIt_V2_Rust/releases/latest"><img alt="Latest Release" src="https://img.shields.io/github/v/release/longtygu/JustDownIt_V2_Rust?label=Release&color=F05819"></a>
  <a href="https://github.com/longtygu/JustDownIt_V2_Rust/releases"><img alt="Total Downloads" src="https://img.shields.io/github/downloads/longtygu/JustDownIt_V2_Rust/total?color=22C55E&label=Downloads"></a>
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/License-Apache_2.0-2563EB.svg"></a>
  <img alt="Platforms" src="https://img.shields.io/badge/Platforms-Windows%20%C2%B7%20Linux%20%C2%B7%20macOS-475569">
  <img alt="Memory Safety" src="https://img.shields.io/badge/Rust-forbid(unsafe__code)-DEA584">
</p>

<p align="center">
  <a href="#-hình-ảnh-thực-tế--screenshots">Hình ảnh thực tế</a> ·
  <a href="#-tổng-quan-tiếng-việt">Tiếng Việt</a> ·
  <a href="#-tính-năng-nổi-bật--key-features">Tính năng</a> ·
  <a href="#-kiến-trúc-hệ-thống--architecture">Kiến trúc</a> ·
  <a href="#-cài-đặt--xác-thực--installation">Cài đặt</a> ·
  <a href="#-ai-agents-stdio-mcp--cli">MCP & CLI</a> ·
  <a href="#-biên-dịch-từ-mã-nguồn--build-from-source">Build</a> ·
  <a href="#-pháp-lý-quyền-riêng-tư--bảo-mật">Pháp lý</a>
</p>

<p align="center">
  <img src="docs/screenshots/main-dark-braun.png" alt="JustDownIt V2 — Giao diện chính Braun / TE Dark Mode với 16 phân đoạn động và biểu đồ tốc độ Task Manager" width="100%">
  <br>
  <sub><b>JustDownIt V2 (v1.0.7)</b> — Giao diện mặc định <b>Braun / TE Tactile (Dark)</b> với 16 phân đoạn động trực quan, biểu đồ thông lượng kiểu Windows 10 Task Manager và 5 chế độ vận hành thông minh.</sub>
</p>

---

## 🇻🇳 Tổng quan (Tiếng Việt)

**JustDownIt V2** là thế hệ nâng cấp toàn diện được viết lại từ đầu bằng **Pure Rust** (kế thừa và mở rộng từ dự án gốc [JustDownIt](https://github.com/longtygu/JustDownIt)), hướng tới 4 tiêu chí cốt lõi: **tốc độ tải tối đa, siêu nhẹ RAM (~45 MB), đồng nhất hoàn toàn trên Windows / Linux / macOS và an toàn bộ nhớ tuyệt đối**.

| Tiêu chí | JustDownIt V2 (Pure Rust) |
| :--- | :--- |
| **Tiêu thụ tài nguyên thực tế** | ~**45 MB RAM**, ~**0.2% CPU** ở trạng thái chờ (không Electron, không WebView, không Chromium nền) |
| **Lõi tải & Ghi đĩa** | Đa luồng bất đồng bộ `Tokio` (tối đa **48 kết nối**), **Work-Stealing 512 KB**, ghi trực tiếp **Zero-Merge Sparse I/O** + **SQLite WAL Pool** |
| **Đồ họa & Giao diện** | **Pure Rust `iced 0.13`** (mặc định `tiny-skia` ổn định mọi GPU, tùy chọn bật `wgpu`), **31 chủ đề & OS Skin**, **5 kiểu biểu đồ**, phông **Noto Sans** nhúng sẵn |
| **Đa ngôn ngữ** | **7 ngôn ngữ** đồng bộ 100% toàn ứng dụng: Tiếng Việt, English, Deutsch, 日本語, 한국어, ภาษาไทย, Русский |
| **Hệ sinh thái Media & Giao thức** | HTTP/HTTPS, FTP/FTPS, SFTP, BitTorrent/Magnet, `yt-dlp` (Video + Audio Bitrate + SponsorBlock), **FFmpeg 2-Pass Shrink**, **Remote ZIP**, **Live Preview** |
| **Tiện ích mở rộng & Tự động hóa** | **Extension MV3 tách biệt hoàn toàn cho V2** (Chrome/Edge/Brave/Vivaldi/Cốc Cốc/Firefox), **Stdio/HTTP MCP Server** cho AI Agent, **Aria2 JSON-RPC**, **Web UI** & **CLI** |
| **Giấy phép & Bảo mật** | **Apache-2.0**, không telemetry, không tài khoản, `#![forbid(unsafe_code)]` trên 5/6 crates, xác thực **Sigstore Provenance + `SHA256SUMS.txt`** |

---

## 📸 Hình ảnh thực tế / Screenshots

> Toàn bộ hình ảnh dưới đây được chụp trực tiếp từ bản phát hành chính thức **JustDownIt V2 `v1.0.7`** (không qua chỉnh sửa mockup).

<table>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/main-light-indigobento.png" alt="JustDownIt V2 Light Mode Indigo Bento" width="100%">
      <br>
      <sub><b>Giao diện Sáng (Indigo Bento — Light Mode)</b><br>Hiển thị trực quan 16 phân đoạn động song song, thông tin tệp và bảng giám sát tốc độ.</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/media-downloader.png" alt="Trình tải Video và Âm thanh yt-dlp với tùy chọn Audio Bitrate" width="100%">
      <br>
      <sub><b>Tải Video / Âm thanh (yt-dlp + Audio Bitrate)</b><br>Hỗ trợ tách nhạc MP3/M4A/FLAC/OPUS/OGG/WAV, chọn bitrate, SponsorBlock & biểu đồ tốc độ trực tiếp.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/settings-appearance.png" alt="Studio Giao diện với 31 Theme và OS Skin" width="100%">
      <br>
      <sub><b>Studio Giao diện & 31 Chủ đề / OS Skin</b><br>Xem trước trực tiếp 15 giao diện HĐH (Win 11/10/7/XP/98, macOS, Liquid Glass, Adwaita...) & 16 phong cách hiện đại.</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/settings-charts.png" alt="Tùy chỉnh 5 dạng biểu đồ và hiệu ứng kính mờ Glass Material" width="100%">
      <br>
      <sub><b>5 Dạng Biểu đồ & Hiệu ứng Kính mờ (Glass Material)</b><br>Chọn nhanh Task Manager, Sóng mượt, Biểu đồ cột, Đường tối giản hoặc Dao động ký cùng kính mờ Aero/Acrylic/Liquid Glass.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="docs/screenshots/settings-performance-monitor.png" alt="Tab Theo dõi hiệu năng kiểu Windows 10 Task Manager" width="100%">
      <br>
      <sub><b>Theo dõi Hiệu năng (Windows 10 Task Manager)</b><br>Hiển thị cấu hình phần cứng máy hiện tại và biểu đồ CPU, RAM (~45 MB), Tốc độ mạng, Disk I/O riêng của ứng dụng.</sub>
    </td>
    <td width="50%" align="center">
      <img src="docs/screenshots/settings-updates-tools.png" alt="Cập nhật ứng dụng nội tuyến và Quản lý công cụ mở rộng" width="100%">
      <br>
      <sub><b>Cập nhật Tự động & Quản lý Công cụ Mở rộng</b><br>Xác thực bản cập nhật SHA-256 nội tuyến và quản lý tải/sửa/xóa độc lập <code>yt-dlp</code>, <code>FFmpeg</code>, <code>FFprobe</code>, <code>Deno</code>, <code>aria2c</code>.</sub>
    </td>
  </tr>
</table>

---

## ✨ Tính năng nổi bật / Key Features

### ⚡ 1. Lõi tải đa luồng thích ứng & Ghi đĩa Zero-Merge (`jdi-core`, `jdi-data`)
- **Đa luồng HTTP/1.1 & HTTP/2 tốc độ cao (1 → 48 kết nối)**: Khởi động chậm theo phản hồi ACK, xoay vòng đa IP DNS, tự học giới hạn kết nối của từng máy chủ và chia đôi tự động đoạn còn lớn nhất (**512 KB Work-Stealing**) để giữ băng thông bão hòa tới byte cuối cùng.
- **Ghi đĩa trực tiếp Zero-Merge Sparse I/O**: Ghi song song từng phân đoạn thẳng vào vị trí đích (`FSCTL_SET_SPARSE` + `OVERLAPPED` trên Windows, `pread`/`pwrite` trên Linux/macOS) — **không mất thời gian ghép tệp** sau khi tải xong, kèm cơ chế điều tiết bộ đệm RAM (**Slow-Disk Backpressure**) chống treo ổ HDD/USB.
- **An toàn khi tiếp tục & Xác thực toàn vẹn**: Pool kết nối **SQLite WAL 4 khe** với truy vấn liệt kê siêu nhanh không giải mã thừa, kiểm tra `ETag` / `Last-Modified` / `If-Range`, **xác thực chồng lấn 64-byte khi Resume**, **đa Mirror dự phòng**, làm mới liên kết hết hạn (**Refresh Address**) và kiểm tra mã băm **MD5 / SHA-1 / SHA-256 / SHA-512**.
- **Trích xuất ZIP từ xa & Xem trước trực tiếp (Live Preview)**: Duyệt và tải lẻ từng tệp bên trong kho `.zip` khổng lồ trên mạng qua HTTP Range (có chống Zip-Bomb & kiểm tra CRC-32), xem trước video `.jdi.part` đang tải qua máy chủ cục bộ RFC 9110, và xem trước trực tiếp tệp ảnh/văn bản/âm thanh/video ngay trong cửa sổ **Chi tiết tệp tải về**.
- **Chịu lỗi Relay một lần (One-Shot Relay Resilience)**: Tự động nhận diện và truyền trực tiếp các host cấp token dùng 1 lần (như Send Anywhere), tránh đốt mất link khi dò `HEAD`/`Range`.

### 🎬 2. Hệ sinh thái Video / Âm thanh, FFmpeg & Đa giao thức
- **Đầy đủ giao thức cốt lõi**: HTTP/HTTPS, FTP/FTPS (`rustls` thuần, không hạ cấp plaintext), SFTP (`russh`), BitTorrent / Magnet / chọn lẻ tệp `.torrent` (`librqbit`), tùy chọn TLS Impersonation và giải quyết liên kết Debrid (RealDebrid, AllDebrid, Premiumize, TorBox).
- **Trình tải Video & Âm thanh thông minh (`yt-dlp` + Embedded Resolver + Direct Audio Scanner)**:
  - Hỗ trợ hơn 1.800 trang web (YouTube, SoundCloud, TikTok, Bilibili, Bandcamp, ZingMP3, Podcast...) cùng **bộ phân tích nhúng HTML / 2-hop iframe / JSON-LD / OpenGraph / HLS / DASH** và **bộ quét tệp âm thanh trực tiếp** (`.mp3`, `.flac`, `.wav`, `.m4a`, `.opus`, `.ogg` từ 12 KB).
  - **Chế độ Chỉ âm thanh (Audio Only) & Kiểm soát Bitrate**: Tự động điền bitrate cao nhất phát hiện được từ nguồn, chọn nhanh `128 / 192 / 256 / 320 kbps` hoặc nhập tùy ý (kèm cảnh báo *"Bitrate không đảm bảo"* nếu vượt chất lượng gốc).
  - **Tệp cookie tạm `0600` tự xóa trắng (Zeroized)**: Cookie không bao giờ lọt vào `argv` hay tồn đọng trên ổ đĩa.
  - **SponsorBlock bảo vệ quyền riêng tư**: Tra cứu `sponsor.ajay.app` bằng tiền tố băm `SHA-256[:4]` (không gửi raw video ID) với 3 chế độ: *Tắt / Đánh dấu chương / Cắt bỏ quảng cáo*.
- **Bộ chuyển đổi Media FFmpeg & Nén đúng dung lượng (2-Pass Shrink-to-Size)**:
  - Phân tích chi tiết codec, độ phân giải, FPS, bitrate; hỗ trợ cắt đoạn, chỉnh CRF/codec/độ phân giải và thay thế tệp nguyên tử.
  - Nén 1 chạm theo giới hạn dung lượng đích cho **Discord (10 MB)**, **WhatsApp (16 MB)**, **Email (25 MB)** hoặc dung lượng MB tùy chọn kèm đánh giá chất lượng trước khi nén.

### 🎨 3. Studio Giao diện Pure Rust, 5 Dạng Biểu đồ & Hiệu năng Mượt mà (`jdi-desktop`)
- **Mượt mà, không lag khi cuộn & chuyển cửa sổ**: Loại bỏ hoàn toàn sự kiện di chuột/cuộn chuột thừa tần số cao trên CPU, sử dụng cuộn gốc của Iced và bộ vẽ biểu đồ RGBA khử răng cưa có cache (1 widget `Image` duy nhất thay vì hàng trăm khối lồng nhau).
- **31 Chủ đề & Giao diện Hệ điều hành (Dark + Light)**:
  - **15 OS Skins**: Windows 11 Fluent, Windows 10, Windows 8 Metro, Windows 7 Aero Glass, Windows XP (Luna Blue / Olive Green / Royale), Windows 98 Classic, macOS Aqua, macOS Graphite, Apple iOS 26 Liquid Glass, GNOME Adwaita, KDE Breeze, Ubuntu Yaru, Kali Linux XFCE.
  - **6 Phong cách Công nghiệp & Bento/Glass**: **Braun / TE Tactile** *(mặc định)*, Indigo Bento, Cyan Outline, Plum Sunset, Obsidian Cobalt, Orchid Slate.
  - **10 Giao diện Lập trình & Tương phản cao**: Emerald, Nord, Dracula, Catppuccin, Tokyo Night, Gruvbox, Solarized, Sunset, Cyberpunk, High Contrast.
  - Hỗ trợ nhập/xuất theme **JSON**, **Base16 YAML** và **`pywal`**.
- **5 Dạng Biểu đồ Tốc độ & Hiệu năng**: `Task Manager (Win 10)` *(mặc định)*, `Smooth Wave`, `Bar Histogram`, `Minimal Line` và `Oscilloscope (Braun)` — kèm xem trước trực tiếp trong Cài đặt.
- **Giám sát Hiệu năng kiểu Task Manager (`jdi-platform`)**: Đọc trực tiếp thông số CPU, RAM, GPU, OS trên Windows/Linux/macOS và vẽ biểu đồ 2×2 thời gian thực cho CPU %, RAM MB, Tốc độ mạng và Disk I/O riêng của ứng dụng.
- **Phông chữ & 7 Ngôn ngữ chuẩn mực**: Nhúng sẵn **Noto Sans** (đầy đủ dấu Tiếng Việt, Latin, Cyrillic, Hy Lạp), 21 bộ phông cài đặt sẵn, tự động định hình **HarfBuzz** cho tiếng Nhật (`ja`), Hàn (`ko`) và Thái (`th`), đồng bộ 100% trên toàn bộ **19 cửa sổ & hộp thoại**.

### ⚙️ 4. Tự động hóa, 5 Chế độ Vận hành & Tiện ích Trình duyệt V2
- **5 Chế độ Năng lượng tùy biến sâu**: `Eco`, `Balance`, `Turbo`, `Heavy 24/7` và `Auto` (cho phép tùy chỉnh riêng số kết nối, tác vụ đồng thời, giới hạn tốc độ, EcoQoS và chống ngủ máy cho từng chế độ).
- **Quy tắc Hậu xử lý theo tên miền**: Tự động chuyển đổi định dạng bằng FFmpeg, di chuyển thư mục, giải nén an toàn (`.zip`, `.7z`, `.tar.gz`, `.rar` chống Zip-Slip/Symlink/Zip-Bomb), quét Windows Defender / ClamAV, chạy lệnh/script và tự động gắn **Mark-of-the-Web (`:Zone.Identifier`)** trên Windows NTFS.
- **Tiện ích Trình duyệt V2 MV3 độc lập**: Hoạt động tách biệt hoàn toàn khỏi JustDownIt V1 (ID, khóa mở rộng, NativeHost và cổng IPC riêng), bắt link tải tự động, nút nổi bắt video/âm thanh trên trang, chuyển tiếp Cookie/Referer/User-Agent và hộp thoại thông báo tải về trực tiếp có thể thu nhỏ về cửa sổ chính.
- **Cập nhật Ứng dụng & Quản lý Công cụ nội tuyến**: Tích hợp ngay trong Cài đặt với biểu đồ sóng neon + kiểm chứng `SHA-256`, chống tải trùng phiên bản, quản lý độc lập `yt-dlp`, `FFmpeg`, `FFprobe`, `Deno`, `aria2c`, `curl-impersonate` kèm biểu đồ tải mini riêng cho từng công cụ.

---

## 🏗 Kiến trúc hệ thống / Architecture

```mermaid
flowchart LR
  subgraph Browser["Browser (Chrome · Edge · Brave · Vivaldi · Cốc Cốc · Firefox)"]
    EXT["JustDownIt V2 MV3 Extension<br/>Download Capture + Video/Audio Sniffer"]
  end

  subgraph Agents["AI Agents & Automation"]
    MCP["Claude Desktop · Cursor · VS Code<br/>(Stdio MCP JSON-RPC 2.0)"]
    CLI["Shell Scripts<br/>(jdi-native-host CLI)"]
  end

  EXT <-- "Native Messaging (stdio)" --> NH["jdi-native-host (~0.57 MB)<br/>#![forbid(unsafe_code)]"]
  EXT -. "Loopback Fallback<br/>127.0.0.1:17892 + X-JDI-Client" .-> IPC
  MCP <-- "Stdio MCP" --> NH
  CLI --> NH
  NH <-- "Owner-SID Named Pipe (Win)<br/>0600 Unix Domain Socket (Linux/macOS)" --> IPC

  subgraph App["jdi-desktop (Pure Rust iced::daemon)"]
    UI["iced 0.13 GUI (tiny-skia / opt-in wgpu)<br/>31 Themes · 5 Chart Styles · 7 Locales · 19 Windows"]
    IPC["jdi-web Local IPC + Opt-in LAN Web / Aria2 / HTTP MCP"]
    ENG["jdi-core DownloadEngine<br/>HTTP · FTPS · SFTP · Torrent · yt-dlp · FFmpeg"]
    DB[("jdi-data<br/>Bounded 4-Slot SQLite WAL + Encrypted Secrets")]
    PLAT["jdi-platform<br/>Sparse I/O · Telemetry · DPAPI/Keychain/SecretService · Tray"]
    UI <--> ENG
    IPC <--> ENG
    ENG <--> DB
    ENG <--> PLAT
  end
```

### Cấu trúc Workspace Crates

| Crate | Vai trò | Chính sách `unsafe` |
| :--- | :--- | :--- |
| [`crates/jdi-core`](crates/jdi-core) | Mô hình dữ liệu, engine đa luồng Work-Stealing 48 kết nối, HTTP/FTPS/SFTP/Torrent/Media (`yt-dlp` + Embedded Resolver + Audio Bitrate + SponsorBlock), FFmpeg 2-Pass Shrink, Remote ZIP, Post-Processor, Updater SHA-256, `Zone.Identifier` | `#![forbid(unsafe_code)]` |
| [`crates/jdi-data`](crates/jdi-data) | Lưu trữ SQLite WAL với bounded connection pool, migration schema, truy vấn summary tối ưu và mã hóa credential/cookie/header | `#![forbid(unsafe_code)]` |
| [`crates/jdi-platform`](crates/jdi-platform) | Ghi đĩa sparse theo offset, thu thập cấu hình phần cứng & Task Manager telemetry đa HĐH, DPAPI / Keychain / SecretService, Named Pipe & Unix Socket `0600`, quản lý nguồn, autostart & cài đặt manifest trình duyệt | Cô lập riêng OS FFI |
| [`crates/jdi-web`](crates/jdi-web) | Cầu nối IPC cục bộ, Web UI điều khiển từ xa qua LAN (tùy chọn bật), REST/WebSocket, Aria2 JSON-RPC và HTTP MCP với xác thực token chống dò thời gian | `#![forbid(unsafe_code)]` |
| [`crates/jdi-native-host`](crates/jdi-native-host) | Binary phụ siêu nhẹ (~0.57 MB): cầu nối Browser Native Messaging + Stdio MCP Server + 11 lệnh CLI | `#![forbid(unsafe_code)]` |
| [`crates/jdi-desktop`](crates/jdi-desktop) | Giao diện đa cửa sổ `iced 0.13`, 31 chủ đề/OS Skin, 5 kiểu biểu đồ RGBA có cache, 7 ngôn ngữ, System Tray tối màu, tiện ích nổi & hộp thoại pháp lý | `#![forbid(unsafe_code)]` |

---

## 📦 Cài đặt & Xác thực / Installation

Tải gói cài đặt tương ứng với hệ điều hành của bạn tại trang **[Releases](https://github.com/longtygu/JustDownIt_V2_Rust/releases/latest)**:

| Nền tảng | Tệp phát hành (`v1.0.7`) | Ghi chú |
| :--- | :--- | :--- |
| **Windows x64 (Installer)** | `JustDownIt_v2_v1.0.7_Win_x64-Setup.exe` | Khuyên dùng — bộ cài Inno Setup theo người dùng (không cần quyền Admin) |
| **Windows x64 (Portable)** | `JustDownIt_v2_v1.0.7_Win_x64-Portable.zip` | Giải nén bất kỳ đâu và chạy `jdi-desktop.exe` (lưu toàn bộ dữ liệu tại chỗ) |
| **Ubuntu / Debian x64** | `JustDownIt_v2_v1.0.7_Ubuntu_x64.deb` | Cài bằng `sudo apt install ./JustDownIt_v2_v1.0.7_Ubuntu_x64.deb` |
| **Linux x64 (Portable)** | `JustDownIt_v2_v1.0.7_Linux_x64-Portable.tar.gz` | Giải nén & chạy `./jdi-desktop` (tạo tệp trống `portable.flag` nếu muốn lưu dữ liệu tại chỗ) |
| **macOS Apple Silicon** | `JustDownIt_v2_v1.0.7_macOS_AppleSilicon_arm64.dmg` | Kéo `JustDownIt V2.app` vào `/Applications` |
| **macOS Intel x64** | `JustDownIt_v2_v1.0.7_macOS_Intel_x64.dmg` | Kéo `JustDownIt V2.app` vào `/Applications` |

### Xác thực tính toàn vẹn (Sigstore Provenance + SHA-256)
Vì JustDownIt V2 là phần mềm mã nguồn mở miễn phí không dùng chứng chỉ ký số thương mại, mọi bản phát hành chính thức đều được biên dịch hoàn toàn trên GitHub Actions và đi kèm chứng thực mật mã **Sigstore** cùng tệp **`SHA256SUMS.txt`**:

```bash
# 1. Kiểm chứng nguồn gốc bản dựng bằng Sigstore (GitHub CLI)
gh attestation verify <ten-tep-tai-ve> -R longtygu/JustDownIt_V2_Rust

# 2. Kiểm tra mã băm SHA-256 trên Linux / macOS
sha256sum -c SHA256SUMS.txt --ignore-missing
```

```powershell
# Kiểm tra mã băm SHA-256 trên Windows PowerShell
Get-FileHash .\JustDownIt_v2_v1.0.7_Win_x64-Setup.exe -Algorithm SHA256
```

- **Windows SmartScreen**: Sau khi đối chiếu khớp mã băm SHA-256 hoặc Sigstore ở trên, chọn **More info → Run anyway**.
- **macOS Gatekeeper (ký ad-hoc)**: Sau khi chép ứng dụng vào `/Applications`, gỡ cờ cách ly trình duyệt 1 lần duy nhất:
  ```bash
  xattr -dr com.apple.quarantine "/Applications/JustDownIt V2.app"
  ```

### Cài đặt Extension Trình duyệt V2 (1 phút)
1. Mở **JustDownIt V2 → Cài đặt → Trình duyệt & Web UI → Tự động phát hiện & Cài NativeHost**.
2. Nạp thư mục `extension/` đi kèm vào trình duyệt (`chrome://extensions` / `edge://extensions` → bật **Chế độ dành cho nhà phát triển** → **Tải tiện ích đã giải nén**, hoặc Firefox `about:debugging` → **Load Temporary Add-on**).
3. Nhấn biểu tượng **JustDownIt V2** trên thanh công cụ để xác nhận trạng thái **Đã kết nối (Connected)**.

---

## 🤖 AI Agents (Stdio MCP) & CLI

JustDownIt V2 tích hợp sẵn **Stdio MCP Server** (không cần mở cổng mạng) và bộ **CLI** trực tiếp bên trong `jdi-native-host` — mặc định tắt cho đến khi bạn chủ động bật tại **Cài đặt → Trình duyệt & Web UI → Bật máy chủ Model Context Protocol (MCP)**.

### Kết nối Claude Desktop, Cursor, VS Code hoặc Windsurf
Nhấn **Sao chép cấu hình JSON MCP** trong Cài đặt, hoặc thêm thủ công:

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

Các công cụ MCP được cung cấp: `add_download`, `list_downloads`, `get_download`, `wait_for_download`, `pause_downloads`, `resume_downloads`, `remove_downloads` *(không bao giờ xóa tệp trên ổ cứng)*, `list_queues`, `set_speed_limit`, `get_statistics` và `show_justdownit`.

### Giao diện Dòng lệnh (CLI)
```bash
jdi-native-host add https://example.com/archive.zip --wait --json
jdi-native-host list --status active --json
jdi-native-host pause --all
jdi-native-host limit 2M      # Hỗ trợ K / M / G / off
jdi-native-host stats --json
jdi-native-host open          # Đưa cửa sổ JustDownIt V2 lên trước
```

---

## 🛠 Biên dịch từ mã nguồn / Build from Source

### Yêu cầu môi trường
- Rust stable toolchain (`1.82+`)
- **Linux (Debian / Ubuntu)** cài thêm các gói thư viện hệ thống:
  ```bash
  sudo apt-get install -y pkg-config libdbus-1-dev libgtk-3-dev libayatana-appindicator3-dev \
    libxdo-dev libxkbcommon-dev libwayland-dev libx11-dev libxi-dev libxcursor-dev libxrandr-dev
  ```

### Kiểm tra, Kiểm thử & Build Release
```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p jdi-desktop -p jdi-native-host
```

### Đóng gói phát hành theo nền tảng

| Nền tảng | Lệnh đóng gói | Đầu ra |
| :--- | :--- | :--- |
| **Windows x64** | `powershell -ExecutionPolicy Bypass -File .\packaging\windows\package-windows.ps1 -Version 1.0.7` *(thêm `-SkipInstaller` nếu chưa cài Inno Setup 6)* | `.zip` portable & `.exe` setup |
| **Linux x64** | `./packaging/linux/package-linux.sh 1.0.7` | `.deb`, `.tar.gz` |
| **macOS arm64 / x64** | `./packaging/macos/package-macos.sh 1.0.7 arm64` | `.app` ký ad-hoc trong `.dmg` |

---

## 📜 Lịch sử nâng cấp & Lộ trình / Changelog & Roadmap

- **`v1.0.7` (Hiện tại)**: Giám sát hiệu năng kiểu Windows 10 Task Manager kèm cấu hình máy, 5 kiểu biểu đồ RGBA có cache, khắc phục triệt để lag khi cuộn & chuyển cửa sổ, nâng cấp toàn diện cửa sổ Tải Video/Âm thanh (chọn bitrate Audio Only, nút Vị trí lưu, 2 vùng định dạng, biểu đồ Live Media Speed) và đồng bộ 100% 7 ngôn ngữ trên mọi cửa sổ.
- **`v1.0.6`**: Sửa lỗi nháy menu chuột phải, nâng cấp trình cập nhật chống tải trùng + biểu đồ sóng neon, cửa sổ Chi tiết tệp Live Preview và bộ quét tệp âm thanh trực tiếp.
- **`v1.0.5`**: Thêm 5 chủ đề Bento/Glass (Dark & Light), nhúng phông Noto Sans, trình cập nhật nội tuyến trong Cài đặt, menu chuột phải danh sách tải, kéo thả Mini Widget / Drop Zone và cấu hình chi tiết 5 chế độ tải.
- **`v1.0.3` – `v1.0.4`**: Viết lại lõi tải đa luồng & Media theo chuẩn ổn định V1, tối ưu SQLite Connection Pool, tăng cường bảo mật & đóng ứng dụng song song sạch sẽ.
- **`v1.0.0` – `v1.0.2`**: Khởi tạo kiến trúc Pure Rust đa nền tảng, giao diện Braun/TE Tactile, Extension V2 độc lập, định hình HarfBuzz cho Nhật/Hàn/Thái, Stdio MCP + CLI, SponsorBlock, FFmpeg 2-Pass Shrink và Sigstore Attestation.
- **`v1.1.0+` (Dự kiến)**:
  - Lõi tải song song HLS (`.m3u8` + AES-128) & DASH (`.mpd`) thuần Rust
  - Hỗ trợ tải mô hình AI Hugging Face / GGUF kèm kiểm chứng SHA-256
  - Xác thực proxy doanh nghiệp HTTP Digest (RFC 7616) & NTLM
  - Site Grabber có giới hạn tốc độ & bộ kiểm thử mờ `cargo-fuzz`

---

## ⚖️ Pháp lý, Quyền riêng tư & Bảo mật

- **Giấy phép (License)**: Phát hành theo giấy phép **[Apache License, Version 2.0](LICENSE)** (xem thêm [NOTICE](NOTICE) và [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
- **Tuyên bố miễn trừ trách nhiệm & Sử dụng hợp pháp**: [DISCLAIMER.md](DISCLAIMER.md) — JustDownIt V2 là công cụ truyền tải trung lập phía người dùng, không lưu trữ nội dung và không vượt DRM; người dùng tự chịu trách nhiệm tuân thủ bản quyền và điều khoản trang web. Nội dung đầy đủ được hiển thị khi khởi chạy lần đầu và có thể mở lại bất cứ lúc nào trong **Cài đặt → Giới thiệu**.
- **Chính sách quyền riêng tư**: [PRIVACY.md](PRIVACY.md) — Không telemetry, không phân tích hành vi, không tài khoản đám mây, toàn bộ IPC trình duyệt chỉ chạy cục bộ trên máy.
- **Chính sách bảo mật**: [SECURITY.md](SECURITY.md) — Báo cáo lỗ hổng riêng tư qua GitHub Security Advisories và kiểm chứng phát hành mật mã bằng Sigstore.
