use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use russh::client;
use russh::keys::key::PrivateKeyWithHashAlg;
use russh::keys::PublicKey;
use russh_sftp::client::SftpSession;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use url::Url;

use crate::engine::bandwidth::TokenBucketBandwidthLimiter;
use crate::engine::zero_merge_writer::ZeroMergeFileWriter;
use crate::models::ProbeResult;
use crate::text::sanitize_filename;
use crate::{CoreError, Result};

const SFTP_OP_TIMEOUT: Duration = Duration::from_secs(30);
const SFTP_READ_TIMEOUT: Duration = Duration::from_secs(15);
const SFTP_MAX_CONSECUTIVE_READ_TIMEOUTS: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SftpTarget {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: Option<String>,
    pub remote_path: String,
}

pub fn parse_sftp_target(raw_url: &str) -> Result<SftpTarget> {
    let url = Url::parse(raw_url.trim())
        .map_err(|e| CoreError::InvalidArgument(format!("invalid SFTP URL: {e}")))?;
    if !url.scheme().eq_ignore_ascii_case("sftp") {
        return Err(CoreError::InvalidArgument(format!(
            "unsupported SFTP scheme: {}",
            url.scheme()
        )));
    }
    let host = url
        .host_str()
        .ok_or_else(|| CoreError::InvalidArgument("SFTP URL missing host".into()))?
        .to_string();
    let port = url.port().unwrap_or(22);
    let username = if url.username().is_empty() {
        std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "root".to_string())
    } else {
        percent_encoding::percent_decode_str(url.username())
            .decode_utf8_lossy()
            .into_owned()
    };
    let password = url.password().map(|p| {
        percent_encoding::percent_decode_str(p)
            .decode_utf8_lossy()
            .into_owned()
    });
    let remote_path = percent_encoding::percent_decode_str(url.path())
        .decode_utf8_lossy()
        .into_owned();
    if remote_path.is_empty() || remote_path == "/" {
        return Err(CoreError::InvalidArgument(
            "SFTP URL missing remote file path".into(),
        ));
    }

    Ok(SftpTarget {
        host,
        port,
        username,
        password,
        remote_path,
    })
}

/// Resolves OpenSSH's standard `~/.ssh/known_hosts` across Windows, Linux, and macOS.
/// (`russh-keys` defaults to `~/ssh/known_hosts` without a dot on Windows, so we check `~/.ssh/known_hosts` first.)
pub fn default_openssh_known_hosts_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".ssh").join("known_hosts"))
}

struct KnownHostsClientHandler {
    host: String,
    port: u16,
}

#[async_trait]
impl client::Handler for KnownHostsClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKey,
    ) -> std::result::Result<bool, Self::Error> {
        if let Some(openssh_path) = default_openssh_known_hosts_path() {
            if openssh_path.is_file() {
                if let Ok(true) = russh::keys::check_known_hosts_path(
                    &self.host,
                    self.port,
                    server_public_key,
                    &openssh_path,
                ) {
                    return Ok(true);
                }
            }
        }
        match russh::keys::check_known_hosts(&self.host, self.port, server_public_key) {
            Ok(true) => Ok(true),
            Ok(false) | Err(_) => Ok(false),
        }
    }
}

pub struct SftpProtocolHandler;

impl SftpProtocolHandler {
    pub fn can_handle(raw_url: &str) -> bool {
        raw_url.trim().to_ascii_lowercase().starts_with("sftp://")
    }

    async fn connect_session(
        target: &SftpTarget,
        ssh_key_path: Option<&Path>,
        ssh_key_passphrase: Option<&str>,
    ) -> Result<(client::Handle<KnownHostsClientHandler>, SftpSession)> {
        let config = Arc::new(client::Config::default());
        let handler = KnownHostsClientHandler {
            host: target.host.clone(),
            port: target.port,
        };
        let mut handle = tokio::time::timeout(
            SFTP_OP_TIMEOUT,
            client::connect(config, (target.host.as_str(), target.port), handler),
        )
        .await
        .map_err(|_| CoreError::Http {
            status: None,
            message: format!("SSH connect timed out after {}s", SFTP_OP_TIMEOUT.as_secs()),
        })?
        .map_err(|e| CoreError::Http {
            status: None,
            message: format!("SSH connect failed: {e}"),
        })?;

        let authenticated = if let Some(key_path) = ssh_key_path {
            let key_path_owned = key_path.to_path_buf();
            let passphrase_owned = ssh_key_passphrase.map(ToOwned::to_owned);
            let key_pair = tokio::task::spawn_blocking(move || {
                russh::keys::load_secret_key(&key_path_owned, passphrase_owned.as_deref())
            })
            .await
            .map_err(|e| CoreError::Security(format!("SSH key loader failed: {e}")))?
            .map_err(|e| CoreError::Security(format!("failed to load SSH key: {e}")))?;
            tokio::time::timeout(
                SFTP_OP_TIMEOUT,
                handle.authenticate_publickey(
                    &target.username,
                    PrivateKeyWithHashAlg::new(Arc::new(key_pair), None)
                        .map_err(|e| CoreError::Security(format!("invalid SSH key: {e}")))?,
                ),
            )
            .await
            .map_err(|_| CoreError::Security("SSH pubkey auth timed out".into()))?
            .map_err(|e| CoreError::Security(format!("SSH pubkey auth failed: {e}")))?
        } else if let Some(pw) = target.password.as_deref() {
            tokio::time::timeout(
                SFTP_OP_TIMEOUT,
                handle.authenticate_password(&target.username, pw),
            )
            .await
            .map_err(|_| CoreError::Security("SSH password auth timed out".into()))?
            .map_err(|e| CoreError::Security(format!("SSH password auth failed: {e}")))?
        } else {
            false
        };

        if !authenticated {
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await;
            return Err(CoreError::Security(
                "SFTP authentication rejected by server".into(),
            ));
        }

        let channel = tokio::time::timeout(SFTP_OP_TIMEOUT, handle.channel_open_session())
            .await
            .map_err(|_| CoreError::Http {
                status: None,
                message: "SSH channel open timed out".into(),
            })?
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SSH channel open failed: {e}"),
            })?;
        tokio::time::timeout(SFTP_OP_TIMEOUT, channel.request_subsystem(true, "sftp"))
            .await
            .map_err(|_| CoreError::Http {
                status: None,
                message: "SFTP subsystem request timed out".into(),
            })?
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SFTP subsystem request failed: {e}"),
            })?;

        let sftp = tokio::time::timeout(SFTP_OP_TIMEOUT, SftpSession::new(channel.into_stream()))
            .await
            .map_err(|_| CoreError::Http {
                status: None,
                message: "SFTP handshake timed out".into(),
            })?
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SFTP handshake failed: {e}"),
            })?;

        Ok((handle, sftp))
    }

    pub async fn probe(
        raw_url: &str,
        ssh_key_path: Option<&Path>,
        ssh_key_passphrase: Option<&str>,
    ) -> Result<ProbeResult> {
        let target = parse_sftp_target(raw_url)?;
        let (handle, sftp) =
            Self::connect_session(&target, ssh_key_path, ssh_key_passphrase).await?;
        let meta = tokio::time::timeout(SFTP_OP_TIMEOUT, sftp.metadata(&target.remote_path))
            .await
            .map_err(|_| CoreError::Http {
                status: None,
                message: "SFTP stat timed out".into(),
            })?
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SFTP stat failed: {e}"),
            })?;
        let _ = sftp.close().await;
        let _ = handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;

        if !meta.is_regular() {
            return Err(CoreError::InvalidArgument(format!(
                "SFTP target '{}' is not a regular file",
                target.remote_path
            )));
        }

        let suggested_filename = target
            .remote_path
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(sanitize_filename);

        Ok(ProbeResult {
            final_url: raw_url.to_string(),
            total_bytes: meta.size.map(|s| s as i64),
            supports_ranges: true,
            etag: None,
            last_modified: None,
            mime_type: None,
            suggested_filename,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download(
        download_id: &str,
        raw_url: &str,
        resume_offset: u64,
        ssh_key_path: Option<&Path>,
        ssh_key_passphrase: Option<&str>,
        writer: Arc<ZeroMergeFileWriter>,
        limiter: Arc<TokenBucketBandwidthLimiter>,
        cancel_flag: Arc<AtomicBool>,
    ) -> Result<i64> {
        Self::download_with_progress(
            download_id,
            raw_url,
            resume_offset,
            ssh_key_path,
            ssh_key_passphrase,
            writer,
            limiter,
            cancel_flag,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn download_with_progress(
        download_id: &str,
        raw_url: &str,
        resume_offset: u64,
        ssh_key_path: Option<&Path>,
        ssh_key_passphrase: Option<&str>,
        writer: Arc<ZeroMergeFileWriter>,
        limiter: Arc<TokenBucketBandwidthLimiter>,
        cancel_flag: Arc<AtomicBool>,
        progress_counter: Option<Arc<AtomicI64>>,
    ) -> Result<i64> {
        let target = parse_sftp_target(raw_url)?;
        let (handle, sftp) =
            Self::connect_session(&target, ssh_key_path, ssh_key_passphrase).await?;
        let mut remote_file = tokio::time::timeout(SFTP_OP_TIMEOUT, sftp.open(&target.remote_path))
            .await
            .map_err(|_| CoreError::Http {
                status: None,
                message: "SFTP open timed out".into(),
            })?
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SFTP open failed: {e}"),
            })?;

        if resume_offset > 0 {
            remote_file.seek(SeekFrom::Start(resume_offset)).await?;
        }

        let mut offset = resume_offset;
        let mut consecutive_timeouts = 0u32;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            if cancel_flag.load(Ordering::Acquire) {
                let _ = sftp.close().await;
                let _ = handle
                    .disconnect(russh::Disconnect::ByApplication, "", "en")
                    .await;
                return Err(CoreError::Canceled);
            }
            let n = match tokio::time::timeout(SFTP_READ_TIMEOUT, remote_file.read(&mut buf)).await
            {
                Ok(Ok(n)) => {
                    consecutive_timeouts = 0;
                    n
                }
                Ok(Err(e)) => return Err(CoreError::Io(e)),
                Err(_) => {
                    if cancel_flag.load(Ordering::Acquire) {
                        let _ = sftp.close().await;
                        let _ = handle
                            .disconnect(russh::Disconnect::ByApplication, "", "en")
                            .await;
                        return Err(CoreError::Canceled);
                    }
                    consecutive_timeouts += 1;
                    if consecutive_timeouts >= SFTP_MAX_CONSECUTIVE_READ_TIMEOUTS {
                        let _ = sftp.close().await;
                        let _ = handle
                            .disconnect(russh::Disconnect::ByApplication, "", "en")
                            .await;
                        return Err(CoreError::Http {
                            status: None,
                            message: "SFTP read timed out waiting for server".into(),
                        });
                    }
                    continue;
                }
            };
            if n == 0 {
                break;
            }
            limiter.throttle(download_id, n).await;
            writer.write_at(offset, &buf[..n]).await?;
            offset += n as u64;
            if let Some(counter) = &progress_counter {
                counter.store(offset as i64, Ordering::Release);
            }
        }
        writer.flush_all().await?;
        let _ = sftp.close().await;
        let _ = handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        Ok(offset as i64)
    }
}
