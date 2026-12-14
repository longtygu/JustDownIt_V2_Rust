use std::collections::HashMap;
use std::io::Read;
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use flate2::read::DeflateDecoder;
use futures_util::StreamExt;
use reqwest::header::{self, HeaderValue};
use url::Url;

use crate::protocols::debrid::is_safe_public_http_url;
use crate::protocols::mirror_pool::build_headers_for_url;
use crate::{CoreError, Result};

const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;
const CD_ENTRY_SIG: u32 = 0x0201_4b50;
const LOCAL_HEADER_SIG: u32 = 0x0403_4b50;
const MAX_REDIRECTS: usize = 10;

/// Maximum uncompressed size permitted for a single remote ZIP entry extraction (256 MiB).
pub const MAX_REMOTE_ZIP_ENTRY_BYTES: u64 = 256 * 1024 * 1024;
/// Maximum central directory buffer size (32 MiB).
const MAX_CENTRAL_DIR_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteZipEntry {
    pub name: String,
    pub compression_method: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_header_offset: u64,
    pub is_directory: bool,
}

pub struct RemoteZipService {
    client: reqwest::Client,
    block_private_ips: bool,
}

impl Default for RemoteZipService {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteZipService {
    pub fn new() -> Self {
        Self::build(false)
    }

    /// Creates a `RemoteZipService` that strictly rejects loopback, RFC1918 private,
    /// link-local/cloud-metadata, and non-HTTP URLs (including DNS resolution and redirect hops).
    pub fn new_public_only() -> Self {
        Self::build(true)
    }

    fn build(block_private_ips: bool) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(20))
            .no_gzip()
            .no_deflate()
            .no_brotli()
            .user_agent("JustDownIt/1.0.0")
            .build()
            .expect("reqwest client");
        Self {
            client,
            block_private_ips,
        }
    }

    pub async fn list_entries(
        &self,
        url: &str,
        headers: &HashMap<String, String>,
    ) -> Result<Vec<RemoteZipEntry>> {
        let total_size = self.probe_size(url, headers).await?;
        if total_size < 22 {
            return Err(CoreError::InvalidArgument(
                "remote file is too small to be a ZIP archive".to_string(),
            ));
        }

        let tail_len = total_size.min(65_557);
        let tail_start = total_size.saturating_sub(tail_len);
        let tail = self
            .fetch_range(url, tail_start, total_size - 1, headers)
            .await?;

        let eocd_pos = find_eocd(&tail).ok_or_else(|| {
            CoreError::InvalidArgument("ZIP EOCD signature not found in remote archive".to_string())
        })?;

        let mut cd_size = read_u32_le(&tail, eocd_pos + 12) as u64;
        let mut cd_offset = read_u32_le(&tail, eocd_pos + 16) as u64;

        // Handle ZIP64 EOCD locator when 32-bit fields are saturated.
        if (cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF) && eocd_pos >= 20 {
            let loc_pos = eocd_pos - 20;
            if read_u32_le(&tail, loc_pos) == ZIP64_LOCATOR_SIG {
                let z64_offset = read_u64_le(&tail, loc_pos + 8);
                let z64_end = z64_offset
                    .checked_add(55)
                    .ok_or_else(|| CoreError::InvalidArgument("ZIP64 offset overflow".into()))?;
                let z64 = self.fetch_range(url, z64_offset, z64_end, headers).await?;
                if z64.len() >= 56 && read_u32_le(&z64, 0) == ZIP64_EOCD_SIG {
                    cd_size = read_u64_le(&z64, 40);
                    cd_offset = read_u64_le(&z64, 48);
                }
            }
        }

        let cd_end_excl = cd_offset
            .checked_add(cd_size)
            .ok_or_else(|| CoreError::InvalidArgument("ZIP central directory overflow".into()))?;
        if cd_size == 0 || cd_size > MAX_CENTRAL_DIR_BYTES || cd_end_excl > total_size {
            return Err(CoreError::InvalidArgument(
                "invalid or oversized ZIP central directory bounds".to_string(),
            ));
        }

        let cd = self
            .fetch_range(url, cd_offset, cd_end_excl - 1, headers)
            .await?;

        parse_central_directory(&cd)
    }

    pub async fn extract_entry(
        &self,
        url: &str,
        entry: &RemoteZipEntry,
        dest_path: &Path,
        headers: &HashMap<String, String>,
    ) -> Result<()> {
        if entry.is_directory {
            tokio::fs::create_dir_all(dest_path).await?;
            return Ok(());
        }

        if entry.uncompressed_size > MAX_REMOTE_ZIP_ENTRY_BYTES
            || entry.compressed_size > MAX_REMOTE_ZIP_ENTRY_BYTES
        {
            return Err(CoreError::Security(format!(
                "remote ZIP entry '{}' exceeds maximum allowed size ({} bytes)",
                entry.name, MAX_REMOTE_ZIP_ENTRY_BYTES
            )));
        }

        let lfh_end = entry
            .local_header_offset
            .checked_add(29)
            .ok_or_else(|| CoreError::InvalidArgument("ZIP local header offset overflow".into()))?;

        let lfh = self
            .fetch_range(url, entry.local_header_offset, lfh_end, headers)
            .await?;
        if lfh.len() < 30 || read_u32_le(&lfh, 0) != LOCAL_HEADER_SIG {
            return Err(CoreError::InvalidArgument(
                "invalid ZIP local file header".to_string(),
            ));
        }

        let name_len = read_u16_le(&lfh, 26) as u64;
        let extra_len = read_u16_le(&lfh, 28) as u64;
        let data_start = entry
            .local_header_offset
            .checked_add(30)
            .and_then(|v| v.checked_add(name_len))
            .and_then(|v| v.checked_add(extra_len))
            .ok_or_else(|| {
                CoreError::InvalidArgument("ZIP entry payload offset overflow".into())
            })?;

        let compressed = if entry.compressed_size == 0 {
            Vec::new()
        } else {
            let data_end = data_start
                .checked_add(entry.compressed_size - 1)
                .ok_or_else(|| {
                    CoreError::InvalidArgument("ZIP entry payload range overflow".into())
                })?;
            self.fetch_range(url, data_start, data_end, headers).await?
        };

        let output = match entry.compression_method {
            0 => {
                if (compressed.len() as u64) > MAX_REMOTE_ZIP_ENTRY_BYTES {
                    return Err(CoreError::Security(
                        "remote ZIP stored entry too large".into(),
                    ));
                }
                compressed
            }
            8 => {
                let decoder = DeflateDecoder::new(compressed.as_slice());
                let mut bounded = decoder.take(MAX_REMOTE_ZIP_ENTRY_BYTES + 1);
                let mut inflated =
                    Vec::with_capacity((entry.uncompressed_size as usize).min(64 * 1024));
                bounded.read_to_end(&mut inflated)?;
                if (inflated.len() as u64) > MAX_REMOTE_ZIP_ENTRY_BYTES {
                    return Err(CoreError::Security(format!(
                        "remote ZIP entry '{}' triggered Zip-Bomb size guard",
                        entry.name
                    )));
                }
                inflated
            }
            m => {
                return Err(CoreError::InvalidArgument(format!(
                    "unsupported ZIP compression method {m}"
                )));
            }
        };

        let actual_crc = crc32fast::hash(&output);
        if actual_crc != entry.crc32 {
            return Err(CoreError::RemoteResourceChanged(format!(
                "CRC-32 mismatch for '{}': expected {:08x}, got {:08x}",
                entry.name, entry.crc32, actual_crc
            )));
        }

        if let Some(parent) = dest_path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }
        tokio::fs::write(dest_path, &output).await?;
        Ok(())
    }

    async fn send_safe_get(
        &self,
        initial_url: &str,
        headers: &HashMap<String, String>,
        range: &str,
    ) -> Result<reqwest::Response> {
        let origin = Url::parse(initial_url)
            .map_err(|e| CoreError::InvalidArgument(format!("invalid URL: {e}")))?;
        let mut current = origin.clone();

        for _ in 0..=MAX_REDIRECTS {
            if !matches!(current.scheme(), "http" | "https") {
                return Err(CoreError::Security(format!(
                    "remote ZIP only permits http/https URLs, got '{}'",
                    current.scheme()
                )));
            }
            if self.block_private_ips {
                validate_public_target_url(&current).await?;
            }

            let mut h = build_headers_for_url(&origin, &current, headers, None);
            h.insert(
                header::RANGE,
                HeaderValue::from_str(range)
                    .map_err(|e| CoreError::InvalidArgument(e.to_string()))?,
            );

            let resp = self
                .client
                .get(current.clone())
                .headers(h)
                .send()
                .await
                .map_err(|e| CoreError::Http {
                    status: e.status().map(|s| s.as_u16()),
                    message: e.to_string(),
                })?;

            if resp.status().is_redirection() {
                if let Some(loc) = resp
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                {
                    current = current.join(loc).map_err(|e| CoreError::Http {
                        status: Some(resp.status().as_u16()),
                        message: format!("invalid redirect '{loc}': {e}"),
                    })?;
                    continue;
                }
            }
            return Ok(resp);
        }

        Err(CoreError::Http {
            status: None,
            message: "too many redirects while reading remote ZIP".to_string(),
        })
    }

    async fn probe_size(&self, url: &str, headers: &HashMap<String, String>) -> Result<u64> {
        let resp = self.send_safe_get(url, headers, "bytes=0-0").await?;

        if let Some(cr) = resp
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
        {
            if let Some((_, total)) = cr.rsplit_once('/') {
                if let Ok(n) = total.trim().parse::<u64>() {
                    return Ok(n);
                }
            }
        }

        resp.headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .ok_or_else(|| {
                CoreError::InvalidArgument("server did not report remote ZIP size".to_string())
            })
    }

    async fn fetch_range(
        &self,
        url: &str,
        start: u64,
        end: u64,
        headers: &HashMap<String, String>,
    ) -> Result<Vec<u8>> {
        let expected_len = end.saturating_sub(start).saturating_add(1);
        let max_allowed = expected_len.min(MAX_REMOTE_ZIP_ENTRY_BYTES) as usize;
        let resp = self
            .send_safe_get(url, headers, &format!("bytes={start}-{end}"))
            .await?;
        if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT
            && !(start == 0 && resp.status() == reqwest::StatusCode::OK)
        {
            return Err(CoreError::Http {
                status: Some(resp.status().as_u16()),
                message: format!("remote ZIP range HTTP {}", resp.status()),
            });
        }

        let mut buf = Vec::with_capacity(max_allowed.min(64 * 1024));
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let data = chunk.map_err(|e| CoreError::Http {
                status: None,
                message: e.to_string(),
            })?;
            if buf.len().saturating_add(data.len()) > max_allowed {
                return Err(CoreError::Security(format!(
                    "remote ZIP response exceeded requested range bound ({max_allowed} bytes)"
                )));
            }
            buf.extend_from_slice(&data);
        }
        Ok(buf)
    }
}

async fn validate_public_target_url(url: &Url) -> Result<()> {
    if !is_safe_public_http_url(url.as_str()) {
        return Err(CoreError::Security(
            "remote ZIP target blocked: non-public host or scheme".into(),
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| CoreError::InvalidArgument("URL missing host".into()))?;
    let port = url.port_or_known_default().unwrap_or(80);
    let resolved = tokio::net::lookup_host((host, port))
        .await
        .map_err(|e| CoreError::Http {
            status: None,
            message: format!("DNS lookup failed: {e}"),
        })?;
    let mut saw_any = false;
    for addr in resolved {
        saw_any = true;
        if !is_public_ip(addr.ip()) {
            return Err(CoreError::Security(format!(
                "remote ZIP target resolved to non-public IP {}",
                addr.ip()
            )));
        }
    }
    if !saw_any {
        return Err(CoreError::Http {
            status: None,
            message: "DNS lookup returned no addresses".into(),
        });
    }
    Ok(())
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64))
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_public_ip(IpAddr::V4(mapped));
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80)
        }
    }
}

fn find_eocd(buf: &[u8]) -> Option<usize> {
    if buf.len() < 22 {
        return None;
    }
    for i in (0..=buf.len() - 22).rev() {
        if read_u32_le(buf, i) == EOCD_SIG {
            let comment_len = read_u16_le(buf, i + 20) as usize;
            if i + 22 + comment_len == buf.len() {
                return Some(i);
            }
        }
    }
    None
}

fn parse_central_directory(cd: &[u8]) -> Result<Vec<RemoteZipEntry>> {
    let mut entries = Vec::new();
    let mut pos = 0usize;

    while pos + 46 <= cd.len() {
        if read_u32_le(cd, pos) != CD_ENTRY_SIG {
            break;
        }
        let method = read_u16_le(cd, pos + 10);
        let crc32 = read_u32_le(cd, pos + 16);
        let mut comp_size = read_u32_le(cd, pos + 20) as u64;
        let mut uncomp_size = read_u32_le(cd, pos + 24) as u64;
        let name_len = read_u16_le(cd, pos + 28) as usize;
        let extra_len = read_u16_le(cd, pos + 30) as usize;
        let comment_len = read_u16_le(cd, pos + 32) as usize;
        let mut local_offset = read_u32_le(cd, pos + 42) as u64;

        let name_start = pos + 46;
        let extra_start = name_start.saturating_add(name_len);
        let next_pos = extra_start
            .saturating_add(extra_len)
            .saturating_add(comment_len);
        if next_pos > cd.len() {
            break;
        }

        let name = String::from_utf8_lossy(&cd[name_start..extra_start]).into_owned();
        if comp_size == 0xFFFF_FFFF || uncomp_size == 0xFFFF_FFFF || local_offset == 0xFFFF_FFFF {
            parse_zip64_extra(
                &cd[extra_start..extra_start + extra_len],
                &mut uncomp_size,
                &mut comp_size,
                &mut local_offset,
            );
        }

        let is_directory = name.ends_with('/');
        entries.push(RemoteZipEntry {
            name,
            compression_method: method,
            crc32,
            compressed_size: comp_size,
            uncompressed_size: uncomp_size,
            local_header_offset: local_offset,
            is_directory,
        });

        pos = next_pos;
    }

    Ok(entries)
}

fn parse_zip64_extra(extra: &[u8], uncomp: &mut u64, comp: &mut u64, offset: &mut u64) {
    let mut i = 0;
    while i + 4 <= extra.len() {
        let id = read_u16_le(extra, i);
        let len = read_u16_le(extra, i + 2) as usize;
        i += 4;
        if i + len > extra.len() {
            break;
        }
        if id == 0x0001 {
            let mut p = i;
            if *uncomp == 0xFFFF_FFFF && p + 8 <= i + len {
                *uncomp = read_u64_le(extra, p);
                p += 8;
            }
            if *comp == 0xFFFF_FFFF && p + 8 <= i + len {
                *comp = read_u64_le(extra, p);
                p += 8;
            }
            if *offset == 0xFFFF_FFFF && p + 8 <= i + len {
                *offset = read_u64_le(extra, p);
            }
            return;
        }
        i += len;
    }
}

fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}
