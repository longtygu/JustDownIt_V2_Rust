use iced::Color;
use jdi_core::models::{DownloadProtocol, DownloadStatus};

pub fn format_bytes(bytes: i64) -> String {
    if bytes < 0 {
        return "—".to_string();
    }
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;

    let v = bytes as f64;
    if v >= TIB {
        format!("{:.2} TiB", v / TIB)
    } else if v >= GIB {
        format!("{:.2} GiB", v / GIB)
    } else if v >= MIB {
        format!("{:.2} MiB", v / MIB)
    } else if v >= KIB {
        format!("{:.1} KiB", v / KIB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_size_pair(downloaded: i64, total: i64) -> String {
    if total > 0 {
        format!("{} / {}", format_bytes(downloaded), format_bytes(total))
    } else if downloaded > 0 {
        format!("{} / ?", format_bytes(downloaded))
    } else {
        "—".to_string()
    }
}

pub fn format_speed(bps: f64) -> String {
    if bps <= 1.0 {
        return "0 B/s".to_string();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    if bps >= GB {
        format!("{:.2} GB/s", bps / GB)
    } else if bps >= MB {
        format!("{:.2} MB/s", bps / MB)
    } else if bps >= KB {
        format!("{:.1} KB/s", bps / KB)
    } else {
        format!("{:.0} B/s", bps)
    }
}

pub fn format_eta(seconds: Option<f64>) -> String {
    let Some(sec) = seconds else {
        return "—".to_string();
    };
    if !sec.is_finite() || sec < 0.0 || sec > 86_400.0 * 30.0 {
        return "∞".to_string();
    }
    let total = sec.round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn status_label(status: DownloadStatus) -> &'static str {
    match status {
        DownloadStatus::Queued => "Queued",
        DownloadStatus::Probing => "Probing",
        DownloadStatus::Downloading => "Downloading",
        DownloadStatus::Paused => "Paused",
        DownloadStatus::Verifying => "Verifying",
        DownloadStatus::PostProcessing => "Post-Processing",
        DownloadStatus::Seeding => "Seeding",
        DownloadStatus::Completed => "Completed",
        DownloadStatus::Failed => "Failed",
        DownloadStatus::Canceled => "Canceled",
    }
}

pub fn status_color(status: DownloadStatus) -> Color {
    match status {
        DownloadStatus::Downloading => Color::from_rgb8(0x38, 0xBD, 0xF8),
        DownloadStatus::Probing | DownloadStatus::Verifying | DownloadStatus::PostProcessing => {
            Color::from_rgb8(0xA8, 0x55, 0xF7)
        }
        DownloadStatus::Seeding => Color::from_rgb8(0x10, 0xB9, 0x81),
        DownloadStatus::Completed => Color::from_rgb8(0x22, 0xC5, 0x5E),
        DownloadStatus::Paused | DownloadStatus::Queued => Color::from_rgb8(0xF5, 0x9E, 0x0B),
        DownloadStatus::Failed | DownloadStatus::Canceled => Color::from_rgb8(0xEF, 0x44, 0x44),
    }
}

pub fn protocol_label(protocol: DownloadProtocol) -> &'static str {
    match protocol {
        DownloadProtocol::Http => "HTTP",
        DownloadProtocol::Ftp => "FTP",
        DownloadProtocol::Sftp => "SFTP",
        DownloadProtocol::Media => "MEDIA",
        DownloadProtocol::Torrent => "TORRENT",
    }
}

pub fn file_type_badge(filename: &str, protocol: DownloadProtocol) -> (&'static str, Color) {
    if protocol == DownloadProtocol::Torrent {
        return ("TOR", Color::from_rgb8(0x10, 0xB9, 0x81));
    }
    if protocol == DownloadProtocol::Media {
        return ("MED", Color::from_rgb8(0xF4, 0x3F, 0x5E));
    }

    let ext = filename
        .rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "mkv" | "webm" | "avi" | "mov" | "flv" => {
            ("VID", Color::from_rgb8(0x38, 0xBD, 0xF8))
        }
        "mp3" | "flac" | "wav" | "aac" | "m4a" | "ogg" | "opus" => {
            ("AUD", Color::from_rgb8(0xC0, 0x84, 0xFC))
        }
        "zip" | "rar" | "7z" | "tar" | "gz" | "xz" | "bz2" | "zst" => {
            ("ZIP", Color::from_rgb8(0xF5, 0x9E, 0x0B))
        }
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" => {
            ("DOC", Color::from_rgb8(0x60, 0xA5, 0xFA))
        }
        "exe" | "msi" | "dmg" | "pkg" | "deb" | "rpm" | "appimage" | "iso" => {
            ("APP", Color::from_rgb8(0x34, 0xD3, 0x99))
        }
        _ => ("FILE", Color::from_rgb8(0x94, 0xA3, 0xB8)),
    }
}
