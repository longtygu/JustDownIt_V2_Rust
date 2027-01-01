use iced::Color;
use jdi_core::models::{DownloadProtocol, DownloadStatus};

use crate::i18n::Localization;

pub fn format_bytes(bytes: i64) -> String {
    if bytes < 0 {
        return "—".to_string();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;

    let v = bytes as f64;
    if v >= TB {
        format!("{:.2} TB", v / TB)
    } else if v >= GB {
        format!("{:.2} GB", v / GB)
    } else if v >= MB {
        format!("{:.2} MB", v / MB)
    } else if v >= KB {
        format!("{:.1} KB", v / KB)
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
        "0 B".to_string()
    }
}

pub fn format_speed_cell(bps: f64) -> String {
    if bps <= 1.0 {
        "—".to_string()
    } else {
        format_speed(bps)
    }
}

pub fn extract_url_host(raw_url: &str) -> String {
    url::Url::parse(raw_url)
        .ok()
        .and_then(|u| u.host_str().map(ToOwned::to_owned))
        .unwrap_or_else(|| "direct".to_string())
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
        return ">30d".to_string();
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

pub fn format_duration_opt(duration: Option<std::time::Duration>) -> String {
    let Some(d) = duration else {
        return "—".to_string();
    };
    let total = d.as_secs();
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn format_uptime(secs: u64) -> String {
    let d = secs / 86_400;
    let h = (secs % 86_400) / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if d > 0 {
        format!("{d}d {h:02}:{m:02}:{s:02}")
    } else if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn status_label(loc: &Localization, status: DownloadStatus) -> &'static str {
    let key = match status {
        DownloadStatus::Queued => "Status_Queued",
        DownloadStatus::Probing => "Status_Probing",
        DownloadStatus::Downloading => "Status_Downloading",
        DownloadStatus::Paused => "Status_Paused",
        DownloadStatus::Verifying => "Status_Verifying",
        DownloadStatus::PostProcessing => "Status_PostProcessing",
        DownloadStatus::Seeding => "Status_Seeding",
        DownloadStatus::Completed => "Status_Completed",
        DownloadStatus::Failed => "Status_Failed",
        DownloadStatus::Canceled => "Status_Canceled",
    };
    loc.tr(key)
}

/// Truncates a long filename in the middle while preserving the file extension so table rows
/// stay single-line and never clip their metadata subtitle.
pub fn truncate_filename(name: &str, max_chars: usize) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= max_chars || max_chars < 10 {
        return name.to_string();
    }
    let tail_len = (max_chars / 3).clamp(8, 16);
    let head_len = max_chars.saturating_sub(tail_len + 3);
    let head: String = chars[..head_len].iter().collect();
    let tail: String = chars[chars.len() - tail_len..].iter().collect();
    format!("{head}...{tail}")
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
        DownloadProtocol::Http => "Http",
        DownloadProtocol::Ftp => "Ftp",
        DownloadProtocol::Sftp => "Sftp",
        DownloadProtocol::Media => "Media",
        DownloadProtocol::Torrent => "Torrent",
    }
}

pub fn file_type_badge(filename: &str, protocol: DownloadProtocol) -> (&'static str, Color) {
    if protocol == DownloadProtocol::Torrent {
        return ("TOR", Color::from_rgb8(0x10, 0xB9, 0x81));
    }

    let ext = filename
        .rsplit('.')
        .next()
        .filter(|_| filename.contains('.'))
        .unwrap_or_default()
        .to_ascii_lowercase();

    match ext.as_str() {
        "mp4" => ("MP4", Color::from_rgb8(0xF4, 0x3F, 0x5E)),
        "mkv" => ("MKV", Color::from_rgb8(0xF4, 0x3F, 0x5E)),
        "webm" => ("WEBM", Color::from_rgb8(0xF4, 0x3F, 0x5E)),
        "avi" => ("AVI", Color::from_rgb8(0x38, 0xBD, 0xF8)),
        "mov" => ("MOV", Color::from_rgb8(0x38, 0xBD, 0xF8)),
        "flv" => ("FLV", Color::from_rgb8(0x38, 0xBD, 0xF8)),
        "mp3" => ("MP3", Color::from_rgb8(0xC0, 0x84, 0xFC)),
        "flac" => ("FLAC", Color::from_rgb8(0xC0, 0x84, 0xFC)),
        "wav" => ("WAV", Color::from_rgb8(0xC0, 0x84, 0xFC)),
        "m4a" => ("M4A", Color::from_rgb8(0xC0, 0x84, 0xFC)),
        "aac" | "ogg" | "opus" => ("AUD", Color::from_rgb8(0xC0, 0x84, 0xFC)),
        "zip" => ("ZIP", Color::from_rgb8(0xF5, 0x9E, 0x0B)),
        "rar" => ("RAR", Color::from_rgb8(0xF5, 0x9E, 0x0B)),
        "7z" => ("7Z", Color::from_rgb8(0xF5, 0x9E, 0x0B)),
        "tar" | "gz" | "xz" | "bz2" | "zst" => ("ARC", Color::from_rgb8(0xF5, 0x9E, 0x0B)),
        "pdf" => ("PDF", Color::from_rgb8(0x60, 0xA5, 0xFA)),
        "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" => {
            ("DOC", Color::from_rgb8(0x60, 0xA5, 0xFA))
        }
        "exe" => ("EXE", Color::from_rgb8(0x34, 0xD3, 0x99)),
        "msi" => ("MSI", Color::from_rgb8(0x34, 0xD3, 0x99)),
        "iso" => ("ISO", Color::from_rgb8(0x34, 0xD3, 0x99)),
        "dmg" | "pkg" | "deb" | "rpm" | "appimage" => ("APP", Color::from_rgb8(0x34, 0xD3, 0x99)),
        _ if protocol == DownloadProtocol::Media => ("MP4", Color::from_rgb8(0xF4, 0x3F, 0x5E)),
        _ => ("FILE", Color::from_rgb8(0x94, 0xA3, 0xB8)),
    }
}
