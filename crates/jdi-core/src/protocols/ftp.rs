use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use suppaftp::FtpStream;
use url::Url;

use crate::engine::bandwidth::TokenBucketBandwidthLimiter;
use crate::engine::zero_merge_writer::ZeroMergeFileWriter;
use crate::models::ProbeResult;
use crate::text::sanitize_filename;
use crate::{CoreError, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtpTarget {
    pub use_tls: bool,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub remote_path: String,
}

pub fn parse_ftp_target(raw_url: &str) -> Result<FtpTarget> {
    let url = Url::parse(raw_url.trim())
        .map_err(|e| CoreError::InvalidArgument(format!("invalid FTP URL: {e}")))?;
    let scheme = url.scheme().to_ascii_lowercase();
    let use_tls = match scheme.as_str() {
        "ftp" => false,
        "ftps" => true,
        _ => {
            return Err(CoreError::InvalidArgument(format!(
                "unsupported FTP scheme: {scheme}"
            )));
        }
    };
    let host = url
        .host_str()
        .ok_or_else(|| CoreError::InvalidArgument("FTP URL missing host".into()))?
        .to_string();
    let port = url.port().unwrap_or(21);
    let username = if url.username().is_empty() {
        "anonymous".to_string()
    } else {
        percent_encoding::percent_decode_str(url.username())
            .decode_utf8_lossy()
            .into_owned()
    };
    let password = url
        .password()
        .map(|p| {
            percent_encoding::percent_decode_str(p)
                .decode_utf8_lossy()
                .into_owned()
        })
        .unwrap_or_else(|| "justdownit@local".to_string());
    let remote_path = percent_encoding::percent_decode_str(url.path())
        .decode_utf8_lossy()
        .into_owned();
    if remote_path.is_empty() || remote_path == "/" {
        return Err(CoreError::InvalidArgument(
            "FTP URL missing file path".into(),
        ));
    }

    Ok(FtpTarget {
        use_tls,
        host,
        port,
        username,
        password,
        remote_path,
    })
}

pub struct FtpProtocolHandler;

impl FtpProtocolHandler {
    pub fn can_handle(raw_url: &str) -> bool {
        let lower = raw_url.trim().to_ascii_lowercase();
        lower.starts_with("ftp://") || lower.starts_with("ftps://")
    }

    pub async fn probe(raw_url: &str) -> Result<ProbeResult> {
        let target = parse_ftp_target(raw_url)?;
        let url_owned = raw_url.to_string();

        tokio::task::spawn_blocking(move || {
            let mut stream =
                FtpStream::connect((target.host.as_str(), target.port)).map_err(|e| {
                    CoreError::Http {
                        status: None,
                        message: format!("FTP connect failed: {e}"),
                    }
                })?;
            stream
                .login(&target.username, &target.password)
                .map_err(|e| CoreError::Http {
                    status: Some(401),
                    message: format!("FTP login failed: {e}"),
                })?;
            let _ = stream.transfer_type(suppaftp::types::FileType::Binary);
            let total_bytes = stream.size(&target.remote_path).ok().map(|s| s as i64);
            let _ = stream.quit();

            let suggested_filename = target
                .remote_path
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .map(sanitize_filename);

            Ok(ProbeResult {
                final_url: url_owned,
                total_bytes,
                supports_ranges: true,
                etag: None,
                last_modified: None,
                mime_type: None,
                suggested_filename,
            })
        })
        .await
        .map_err(|e| CoreError::Internal(format!("FTP probe join error: {e}")))?
    }

    pub async fn download(
        download_id: &str,
        raw_url: &str,
        resume_offset: u64,
        writer: Arc<ZeroMergeFileWriter>,
        limiter: Arc<TokenBucketBandwidthLimiter>,
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<i64> {
        let target = parse_ftp_target(raw_url)?;
        let dl_id = download_id.to_string();
        let rt = tokio::runtime::Handle::current();

        tokio::task::spawn_blocking(move || {
            let mut stream =
                FtpStream::connect((target.host.as_str(), target.port)).map_err(|e| {
                    CoreError::Http {
                        status: None,
                        message: format!("FTP connect failed: {e}"),
                    }
                })?;
            stream
                .login(&target.username, &target.password)
                .map_err(|e| CoreError::Http {
                    status: Some(401),
                    message: format!("FTP login failed: {e}"),
                })?;
            stream
                .transfer_type(suppaftp::types::FileType::Binary)
                .map_err(|e| CoreError::Http {
                    status: None,
                    message: format!("FTP TYPE I failed: {e}"),
                })?;

            if resume_offset > 0 {
                stream
                    .resume_transfer(resume_offset as usize)
                    .map_err(|e| CoreError::Http {
                        status: None,
                        message: format!("FTP REST failed: {e}"),
                    })?;
            }

            let mut reader =
                stream
                    .retr_as_stream(&target.remote_path)
                    .map_err(|e| CoreError::Http {
                        status: None,
                        message: format!("FTP RETR failed: {e}"),
                    })?;

            let mut offset = resume_offset;
            let mut buf = vec![0u8; 256 * 1024];
            loop {
                if cancel_flag.load(Ordering::Acquire) {
                    return Err(CoreError::Canceled);
                }
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                rt.block_on(limiter.throttle(&dl_id, n));
                rt.block_on(writer.write_at(offset, &buf[..n]))?;
                offset += n as u64;
            }

            let _ = stream.finalize_retr_stream(reader);
            let _ = stream.quit();
            rt.block_on(writer.flush_all())?;
            Ok(offset as i64)
        })
        .await
        .map_err(|e| CoreError::Internal(format!("FTP download join error: {e}")))?
    }
}
