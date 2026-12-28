use std::io::{ErrorKind, Read};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rustls::{ClientConfig, RootCertStore};
use suppaftp::{RustlsConnector, RustlsFtpStream};
use url::Url;

use crate::engine::bandwidth::TokenBucketBandwidthLimiter;
use crate::engine::zero_merge_writer::ZeroMergeFileWriter;
use crate::models::ProbeResult;
use crate::text::sanitize_filename;
use crate::{CoreError, Result};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_CONSECUTIVE_TIMEOUTS: u32 = 12;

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

fn build_rustls_connector() -> Result<RustlsConnector> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| CoreError::Security(format!("failed to configure FTPS TLS: {e}")))?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(RustlsConnector::from(Arc::new(config)))
}

fn connect_tcp_with_timeout(host: &str, port: u16) -> Result<TcpStream> {
    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| CoreError::Http {
            status: None,
            message: format!("FTP DNS resolution failed for {host}:{port}: {e}"),
        })?
        .collect();
    if addrs.is_empty() {
        return Err(CoreError::Http {
            status: None,
            message: format!("FTP DNS returned no addresses for {host}:{port}"),
        });
    }
    let mut last_err = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
            Ok(tcp) => {
                let _ = tcp.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
                let _ = tcp.set_write_timeout(Some(SOCKET_IO_TIMEOUT));
                return Ok(tcp);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(CoreError::Http {
        status: None,
        message: format!(
            "FTP TCP connect failed for {host}:{port}: {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "unreachable".into())
        ),
    })
}

fn connect_ftp_stream(target: &FtpTarget) -> Result<RustlsFtpStream> {
    if target.use_tls {
        let connector = build_rustls_connector()?;
        if target.port == 990 {
            RustlsFtpStream::connect_secure_implicit(
                (target.host.as_str(), target.port),
                connector,
                &target.host,
            )
            .map_err(|e| CoreError::Security(format!("FTPS implicit TLS connect failed: {e}")))
        } else {
            let tcp = connect_tcp_with_timeout(&target.host, target.port)?;
            let plain = RustlsFtpStream::connect_with_stream(tcp).map_err(|e| CoreError::Http {
                status: None,
                message: format!("FTPS greeting failed: {e}"),
            })?;
            plain
                .into_secure(connector, &target.host)
                .map_err(|e| CoreError::Security(format!("FTPS AUTH TLS negotiation failed: {e}")))
        }
    } else {
        let tcp = connect_tcp_with_timeout(&target.host, target.port)?;
        RustlsFtpStream::connect_with_stream(tcp).map_err(|e| CoreError::Http {
            status: None,
            message: format!("FTP greeting failed: {e}"),
        })
    }
}

fn probe_stream(
    stream: &mut RustlsFtpStream,
    target: &FtpTarget,
    url_owned: String,
) -> Result<ProbeResult> {
    let _ = stream.get_ref().set_read_timeout(Some(SOCKET_IO_TIMEOUT));
    let _ = stream.get_ref().set_write_timeout(Some(SOCKET_IO_TIMEOUT));

    stream
        .login(&target.username, &target.password)
        .map_err(|e| CoreError::Http {
            status: Some(401),
            message: format!("FTP login failed: {e}"),
        })?;
    let _ = stream.transfer_type(suppaftp::types::FileType::Binary);
    let supports_ranges = stream
        .feat()
        .map(|feats| {
            feats.iter().any(|(k, _)| {
                k.eq_ignore_ascii_case("REST") || k.to_ascii_uppercase().starts_with("REST")
            })
        })
        .unwrap_or(false);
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
        supports_ranges,
        etag: None,
        last_modified: None,
        mime_type: None,
        suggested_filename,
    })
}

#[allow(clippy::too_many_arguments)]
fn download_stream(
    stream: &mut RustlsFtpStream,
    target: &FtpTarget,
    dl_id: &str,
    resume_offset: u64,
    writer: &Arc<ZeroMergeFileWriter>,
    limiter: &Arc<TokenBucketBandwidthLimiter>,
    cancel_flag: &Arc<AtomicBool>,
    progress_counter: Option<&Arc<AtomicI64>>,
    rt: &tokio::runtime::Handle,
) -> Result<i64> {
    let _ = stream.get_ref().set_read_timeout(Some(SOCKET_IO_TIMEOUT));
    let _ = stream.get_ref().set_write_timeout(Some(SOCKET_IO_TIMEOUT));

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
        let rest_offset = usize::try_from(resume_offset).map_err(|_| {
            CoreError::InvalidArgument(format!(
                "FTP resume offset {resume_offset} exceeds platform usize::MAX"
            ))
        })?;
        stream
            .resume_transfer(rest_offset)
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("FTP REST failed: {e}"),
            })?;
    }

    let mut reader = stream
        .retr_as_stream(&target.remote_path)
        .map_err(|e| CoreError::Http {
            status: None,
            message: format!("FTP RETR failed: {e}"),
        })?;
    let _ = reader.get_ref().set_read_timeout(Some(SOCKET_IO_TIMEOUT));
    let _ = reader.get_ref().set_write_timeout(Some(SOCKET_IO_TIMEOUT));

    let mut offset = resume_offset;
    let mut consecutive_timeouts = 0u32;
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        if cancel_flag.load(Ordering::Acquire) {
            return Err(CoreError::Canceled);
        }
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                consecutive_timeouts = 0;
                n
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if cancel_flag.load(Ordering::Acquire) {
                    return Err(CoreError::Canceled);
                }
                consecutive_timeouts += 1;
                if consecutive_timeouts >= MAX_CONSECUTIVE_TIMEOUTS {
                    return Err(CoreError::Http {
                        status: None,
                        message: "FTP data transfer timed out waiting for server".into(),
                    });
                }
                continue;
            }
            Err(e) => return Err(CoreError::Io(e)),
        };
        rt.block_on(limiter.throttle(dl_id, n));
        rt.block_on(writer.write_at(offset, &buf[..n]))?;
        offset += n as u64;
        if let Some(counter) = progress_counter {
            counter.store(offset as i64, Ordering::Release);
        }
    }

    let _ = stream.finalize_retr_stream(reader);
    let _ = stream.quit();
    rt.block_on(writer.flush_all())?;
    Ok(offset as i64)
}

pub struct FtpProtocolHandler;

impl FtpProtocolHandler {
    pub fn can_handle(raw_url: &str) -> bool {
        let lower = raw_url.trim().to_ascii_lowercase();
        lower.starts_with("ftp://") || lower.starts_with("ftps://")
    }

    pub async fn probe(raw_url: &str) -> Result<ProbeResult> {
        Self::probe_with_credentials(raw_url, None).await
    }

    pub async fn probe_with_credentials(
        raw_url: &str,
        credentials: Option<(String, String)>,
    ) -> Result<ProbeResult> {
        let mut target = parse_ftp_target(raw_url)?;
        if let Some((user, pass)) = credentials {
            if !user.is_empty() {
                target.username = user;
                target.password = pass;
            }
        }
        let url_owned = raw_url.to_string();

        tokio::task::spawn_blocking(move || {
            let mut stream = connect_ftp_stream(&target)?;
            probe_stream(&mut stream, &target, url_owned)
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
        Self::download_with_options(
            download_id,
            raw_url,
            resume_offset,
            None,
            writer,
            limiter,
            cancel_flag,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_with_options(
        download_id: &str,
        raw_url: &str,
        resume_offset: u64,
        credentials: Option<(String, String)>,
        writer: Arc<ZeroMergeFileWriter>,
        limiter: Arc<TokenBucketBandwidthLimiter>,
        cancel_flag: Arc<AtomicBool>,
        progress_counter: Option<Arc<AtomicI64>>,
    ) -> Result<i64> {
        let mut target = parse_ftp_target(raw_url)?;
        if let Some((user, pass)) = credentials {
            if !user.is_empty() {
                target.username = user;
                target.password = pass;
            }
        }
        let dl_id = download_id.to_string();
        let rt = tokio::runtime::Handle::current();

        tokio::task::spawn_blocking(move || {
            let mut stream = connect_ftp_stream(&target)?;
            download_stream(
                &mut stream,
                &target,
                &dl_id,
                resume_offset,
                &writer,
                &limiter,
                &cancel_flag,
                progress_counter.as_ref(),
                &rt,
            )
        })
        .await
        .map_err(|e| CoreError::Internal(format!("FTP download join error: {e}")))?
    }
}
