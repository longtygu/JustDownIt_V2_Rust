use std::io::SeekFrom;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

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
        match russh::keys::check_known_hosts(&self.host, self.port, server_public_key) {
            Ok(true) => Ok(true),
            Ok(false) => {
                // Reject unknown host keys by default to prevent MITM; users register host keys in ~/.ssh/known_hosts.
                Ok(false)
            }
            Err(_) => Ok(false),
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
    ) -> Result<SftpSession> {
        let config = Arc::new(client::Config::default());
        let handler = KnownHostsClientHandler {
            host: target.host.clone(),
            port: target.port,
        };
        let mut handle = client::connect(config, (target.host.as_str(), target.port), handler)
            .await
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SSH connect failed: {e}"),
            })?;

        let authenticated = if let Some(key_path) = ssh_key_path {
            let key_pair = russh::keys::load_secret_key(key_path, ssh_key_passphrase)
                .map_err(|e| CoreError::Security(format!("failed to load SSH key: {e}")))?;
            handle
                .authenticate_publickey(
                    &target.username,
                    PrivateKeyWithHashAlg::new(Arc::new(key_pair), None)
                        .map_err(|e| CoreError::Security(format!("invalid SSH key: {e}")))?,
                )
                .await
                .map_err(|e| CoreError::Security(format!("SSH pubkey auth failed: {e}")))?
        } else if let Some(pw) = target.password.as_deref() {
            handle
                .authenticate_password(&target.username, pw)
                .await
                .map_err(|e| CoreError::Security(format!("SSH password auth failed: {e}")))?
        } else {
            false
        };

        if !authenticated {
            return Err(CoreError::Security(
                "SFTP authentication rejected by server".into(),
            ));
        }

        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SSH channel open failed: {e}"),
            })?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SFTP subsystem request failed: {e}"),
            })?;

        SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SFTP handshake failed: {e}"),
            })
    }

    pub async fn probe(
        raw_url: &str,
        ssh_key_path: Option<&Path>,
        ssh_key_passphrase: Option<&str>,
    ) -> Result<ProbeResult> {
        let target = parse_sftp_target(raw_url)?;
        let sftp = Self::connect_session(&target, ssh_key_path, ssh_key_passphrase).await?;
        let meta = sftp
            .metadata(&target.remote_path)
            .await
            .map_err(|e| CoreError::Http {
                status: None,
                message: format!("SFTP stat failed: {e}"),
            })?;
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
        let target = parse_sftp_target(raw_url)?;
        let sftp = Self::connect_session(&target, ssh_key_path, ssh_key_passphrase).await?;
        let mut remote_file =
            sftp.open(&target.remote_path)
                .await
                .map_err(|e| CoreError::Http {
                    status: None,
                    message: format!("SFTP open failed: {e}"),
                })?;

        if resume_offset > 0 {
            remote_file.seek(SeekFrom::Start(resume_offset)).await?;
        }

        let mut offset = resume_offset;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            if cancel_flag.load(Ordering::Acquire) {
                return Err(CoreError::Canceled);
            }
            let n = remote_file.read(&mut buf).await?;
            if n == 0 {
                break;
            }
            limiter.throttle(download_id, n).await;
            writer.write_at(offset, &buf[..n]).await?;
            offset += n as u64;
        }
        writer.flush_all().await?;
        Ok(offset as i64)
    }
}
