//! Mark of the Web (`Zone.Identifier` ADS) tagging for completed downloads on Windows NTFS.
//!
//! Matches browser download behavior (Chrome/Firefox): writes `[ZoneTransfer]\r\nZoneId=3\r\n`
//! plus credential-stripped `ReferrerUrl` and `HostUrl` so Windows SmartScreen and Office
//! Protected View protect downloaded executables and documents. No-op on non-Windows OSes or
//! filesystems without ADS (FAT32/exFAT/network shares).
//! (Adapted from MIT-licensed Prism Download Manager design.)

use std::path::Path;

use url::Url;

/// Builds the NTFS `:Zone.Identifier` alternate data stream payload (`ZoneId=3` = Internet).
/// Strips any embedded username/password from `host` and `referrer`, and omits non-HTTP(S)/FTP(S)
/// schemes (such as `magnet:` or `data:`) while still writing `ZoneId=3`.
pub fn format_zone_identifier(host: Option<&Url>, referrer: Option<&str>) -> String {
    let mut out = String::from("[ZoneTransfer]\r\nZoneId=3\r\n");
    if let Some(r) = referrer
        .and_then(|raw| Url::parse(raw.trim()).ok())
        .and_then(|u| strip_credentials_for_zone(&u))
    {
        out.push_str("ReferrerUrl=");
        out.push_str(&r);
        out.push_str("\r\n");
    }
    if let Some(h) = host.and_then(strip_credentials_for_zone) {
        out.push_str("HostUrl=");
        out.push_str(&h);
        out.push_str("\r\n");
    }
    out
}

fn strip_credentials_for_zone(url: &Url) -> Option<String> {
    if !matches!(url.scheme(), "http" | "https" | "ftp" | "ftps") {
        return None;
    }
    let mut sanitized = url.clone();
    let _ = sanitized.set_username("");
    let _ = sanitized.set_password(None);
    Some(sanitized.to_string())
}

/// Tags a single completed file on Windows NTFS with `:Zone.Identifier`.
/// Silently logs and continues on filesystems that do not support alternate data streams.
pub fn mark_file(path: &Path, source_url: &str, referrer: Option<&str>) {
    #[cfg(windows)]
    {
        let parsed = Url::parse(source_url.trim()).ok();
        let mut ads_path = path.as_os_str().to_owned();
        ads_path.push(":Zone.Identifier");
        let payload = format_zone_identifier(parsed.as_ref(), referrer);
        if let Err(e) = std::fs::write(&ads_path, payload) {
            tracing::debug!(
                path = %path.display(),
                error = %e,
                "could not attach Zone.Identifier ADS (filesystem may not support ADS)"
            );
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (path, source_url, referrer);
    }
}

/// Recursively tags a finished file or directory (e.g., BitTorrent folder) without following symlinks.
pub fn mark_all(path: &Path, source_url: &str, referrer: Option<&str>) {
    #[cfg(windows)]
    {
        let mut stack = vec![path.to_path_buf()];
        let mut visited = 0usize;
        while let Some(current) = stack.pop() {
            if visited >= 10_000 {
                break;
            }
            visited += 1;
            match std::fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() => continue,
                Ok(meta) if meta.is_dir() => {
                    if let Ok(entries) = std::fs::read_dir(&current) {
                        for entry in entries.flatten() {
                            stack.push(entry.path());
                        }
                    }
                }
                Ok(meta) if meta.is_file() => {
                    mark_file(&current, source_url, referrer);
                }
                _ => {}
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (path, source_url, referrer);
    }
}
