use std::collections::HashSet;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, Session, SessionOptions,
    SessionPersistenceConfig,
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{CoreError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorrentFileFilter {
    All,
    Video,
    Audio,
    Archives,
    Documents,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentFileInfo {
    pub index: usize,
    pub path: String,
    pub size_bytes: u64,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentMetadata {
    pub info_hash: String,
    pub name: String,
    pub total_bytes: u64,
    pub files: Vec<TorrentFileInfo>,
}

pub fn parse_magnet_info_hash(magnet: &str) -> Result<String> {
    let url = Url::parse(magnet.trim())
        .map_err(|e| CoreError::InvalidArgument(format!("invalid magnet URI: {e}")))?;
    if !url.scheme().eq_ignore_ascii_case("magnet") {
        return Err(CoreError::InvalidArgument(
            "URI is not a magnet link".into(),
        ));
    }
    for (k, v) in url.query_pairs() {
        if k.eq_ignore_ascii_case("xt") {
            let val = v.trim();
            if let Some(hash) = val
                .strip_prefix("urn:btih:")
                .or_else(|| val.strip_prefix("URN:BTIH:"))
            {
                let clean = hash.trim().to_ascii_lowercase();
                if clean.len() == 40 || clean.len() == 32 {
                    return Ok(clean);
                }
            }
        }
    }
    Err(CoreError::InvalidArgument(
        "magnet URI missing valid urn:btih info hash".into(),
    ))
}

pub fn filter_torrent_files(
    files: &[TorrentFileInfo],
    search_query: &str,
    filter: TorrentFileFilter,
) -> Vec<TorrentFileInfo> {
    let q = search_query.trim().to_ascii_lowercase();
    files
        .iter()
        .filter(|f| {
            if !q.is_empty() && !f.path.to_ascii_lowercase().contains(&q) {
                return false;
            }
            matches_filter(&f.path, filter)
        })
        .cloned()
        .collect()
}

fn matches_filter(path: &str, filter: TorrentFileFilter) -> bool {
    if filter == TorrentFileFilter::All {
        return true;
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default();

    let is_video = matches!(
        ext.as_str(),
        ".mp4" | ".mkv" | ".avi" | ".mov" | ".webm" | ".flv" | ".ts" | ".m4v"
    );
    let is_audio = matches!(
        ext.as_str(),
        ".mp3" | ".flac" | ".wav" | ".aac" | ".m4a" | ".ogg" | ".opus"
    );
    let is_archive = matches!(
        ext.as_str(),
        ".zip" | ".rar" | ".7z" | ".tar" | ".gz" | ".xz" | ".bz2" | ".iso"
    );
    let is_doc = matches!(
        ext.as_str(),
        ".pdf" | ".doc" | ".docx" | ".xls" | ".xlsx" | ".txt" | ".md" | ".epub" | ".csv"
    );

    match filter {
        TorrentFileFilter::All => true,
        TorrentFileFilter::Video => is_video,
        TorrentFileFilter::Audio => is_audio,
        TorrentFileFilter::Archives => is_archive,
        TorrentFileFilter::Documents => is_doc,
        TorrentFileFilter::Other => !is_video && !is_audio && !is_archive && !is_doc,
    }
}

pub fn should_stop_for_share_ratio(
    downloaded_bytes: u64,
    uploaded_bytes: u64,
    share_ratio_limit: Option<f64>,
) -> bool {
    let Some(limit) = share_ratio_limit.filter(|&r| r > 0.0 && r.is_finite()) else {
        return false;
    };
    if downloaded_bytes == 0 {
        return false;
    }
    let ratio = (uploaded_bytes as f64) / (downloaded_bytes as f64);
    ratio >= limit
}

pub struct TorrentEngine {
    session: Arc<Session>,
}

impl TorrentEngine {
    pub async fn new(
        default_output_dir: PathBuf,
        cache_dir: PathBuf,
        upload_limit_bps: u64,
        download_limit_bps: u64,
    ) -> Result<Self> {
        tokio::fs::create_dir_all(&default_output_dir).await?;
        tokio::fs::create_dir_all(&cache_dir).await?;

        let opts = SessionOptions {
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json {
                folder: Some(cache_dir),
            }),
            ratelimits: LimitsConfig {
                upload_bps: NonZeroU32::new(upload_limit_bps.min(u32::MAX as u64) as u32),
                download_bps: NonZeroU32::new(download_limit_bps.min(u32::MAX as u64) as u32),
            },
            ..Default::default()
        };

        let session = Session::new_with_opts(default_output_dir, opts)
            .await
            .map_err(|e| CoreError::Internal(format!("failed to start librqbit session: {e}")))?;

        Ok(Self { session })
    }

    pub async fn inspect(&self, source: &str) -> Result<TorrentMetadata> {
        let add = resolve_add_torrent(source).await?;
        let resp = self
            .session
            .add_torrent(
                add,
                Some(AddTorrentOptions {
                    list_only: true,
                    ..Default::default()
                }),
            )
            .await
            .map_err(|e| CoreError::Internal(format!("torrent inspect failed: {e}")))?;

        let list = match resp {
            AddTorrentResponse::ListOnly(l) => l,
            _ => {
                return Err(CoreError::Internal(
                    "unexpected librqbit response for list_only inspect".into(),
                ));
            }
        };

        let mut files = Vec::new();
        let mut total = 0u64;
        for (idx, details) in list.info.iter_file_details().enumerate() {
            let path = details.filename.to_string();
            total = total.saturating_add(details.len);
            files.push(TorrentFileInfo {
                index: idx,
                path,
                size_bytes: details.len,
                selected: true,
            });
        }

        let name = list
            .info
            .name()
            .map(std::borrow::Cow::into_owned)
            .unwrap_or_else(|| "Torrent".to_string());

        Ok(TorrentMetadata {
            info_hash: list.info_hash.as_string(),
            name,
            total_bytes: total,
            files,
        })
    }

    pub async fn start_download(
        &self,
        source: &str,
        output_folder: Option<PathBuf>,
        selected_files: Option<Vec<usize>>,
        share_ratio_limit: Option<f64>,
    ) -> Result<Arc<ManagedTorrent>> {
        let add = resolve_add_torrent(source).await?;
        let resp = self
            .session
            .add_torrent(
                add,
                Some(AddTorrentOptions {
                    overwrite: true,
                    only_files: selected_files,
                    output_folder: output_folder.map(|p| p.to_string_lossy().into_owned()),
                    ..Default::default()
                }),
            )
            .await
            .map_err(|e| CoreError::Internal(format!("torrent start failed: {e}")))?;

        let handle = match resp {
            AddTorrentResponse::Added(_, h) | AddTorrentResponse::AlreadyManaged(_, h) => h,
            AddTorrentResponse::ListOnly(_) => {
                return Err(CoreError::Internal(
                    "unexpected list_only response when starting torrent".into(),
                ));
            }
        };

        // App-level share-ratio observer: stops seeding cleanly once uploaded/downloaded >= limit.
        if let Some(limit) = share_ratio_limit.filter(|&r| r > 0.0 && r.is_finite()) {
            let session = Arc::clone(&self.session);
            let h_bg = Arc::clone(&handle);
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    let st = h_bg.stats();
                    if st.finished
                        && should_stop_for_share_ratio(
                            st.progress_bytes,
                            st.uploaded_bytes,
                            Some(limit),
                        )
                    {
                        let _ = session.pause(&h_bg).await;
                        break;
                    }
                    if matches!(st.state, librqbit::TorrentStatsState::Paused) {
                        break;
                    }
                }
            });
        }

        Ok(handle)
    }

    pub async fn update_selected_files(
        &self,
        handle: &Arc<ManagedTorrent>,
        selected: &HashSet<usize>,
    ) -> Result<()> {
        self.session
            .update_only_files(handle, selected)
            .await
            .map_err(|e| CoreError::Internal(format!("failed to update torrent files: {e}")))
    }

    pub async fn pause(&self, handle: &Arc<ManagedTorrent>) -> Result<()> {
        self.session
            .pause(handle)
            .await
            .map_err(|e| CoreError::Internal(format!("failed to pause torrent: {e}")))
    }

    pub async fn resume(&self, handle: &Arc<ManagedTorrent>) -> Result<()> {
        self.session
            .unpause(handle)
            .await
            .map_err(|e| CoreError::Internal(format!("failed to resume torrent: {e}")))
    }
}

async fn resolve_add_torrent(source: &str) -> Result<AddTorrent<'static>> {
    let trimmed = source.trim();
    if trimmed.to_ascii_lowercase().starts_with("magnet:")
        || trimmed.to_ascii_lowercase().starts_with("http://")
        || trimmed.to_ascii_lowercase().starts_with("https://")
    {
        return Ok(AddTorrent::from_url(trimmed.to_string()));
    }
    let bytes = tokio::fs::read(trimmed).await?;
    Ok(AddTorrent::from_bytes(bytes))
}
