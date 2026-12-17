//! Privacy-preserving SponsorBlock integration using the `SHA-256[:4]` hash-prefix endpoint
//! (`https://sponsor.ajay.app/api/skipSegments/<prefix>`) plus `yt-dlp` `--sponsorblock-mark`
//! / `--sponsorblock-remove` argument helpers.
//! (Adapted from MIT-licensed Prism Download Manager design.)

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{CoreError, Result};

pub const DEFAULT_SPONSORBLOCK_API: &str = "https://sponsor.ajay.app";

pub const DEFAULT_CATEGORIES: &[&str] = &[
    "sponsor",
    "selfpromo",
    "interaction",
    "intro",
    "outro",
    "preview",
    "filler",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SponsorBlockMode {
    #[default]
    Off,
    /// Embed sponsor segments as chapter markers in the output video.
    MarkChapters,
    /// Cut sponsor segments out of the output video.
    Remove,
}

impl SponsorBlockMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::MarkChapters => "Mark Chapters",
            Self::Remove => "Remove Sponsors",
        }
    }

    pub fn yt_dlp_args(self) -> Vec<String> {
        match self {
            Self::Off => Vec::new(),
            Self::MarkChapters => vec!["--sponsorblock-mark".to_string(), "default".to_string()],
            Self::Remove => vec![
                "--sponsorblock-remove".to_string(),
                "sponsor,selfpromo,interaction".to_string(),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SponsorSegment {
    pub start: f64,
    pub end: f64,
    pub category: String,
    pub action_type: String,
}

pub fn category_display_name(cat: &str) -> &str {
    match cat {
        "sponsor" => "Sponsor",
        "intro" => "Intermission/Intro",
        "outro" => "Endcards/Credits",
        "selfpromo" => "Self Promotion",
        "preview" => "Preview/Recap",
        "filler" => "Filler",
        "interaction" => "Interaction Reminder",
        "music_offtopic" => "Non-Music Section",
        "poi_highlight" => "Highlight",
        other => other,
    }
}

/// Builds the privacy-preserving hash-prefix request URL (`SHA-256(video_id)[..4]`)
/// so the remote API never learns the exact video ID being queried.
pub fn build_hash_prefix_url(api_base: &str, video_id: &str, categories: &[&str]) -> String {
    let digest = hex::encode(Sha256::digest(video_id.as_bytes()));
    let prefix = &digest[..4];
    let cats_json = serde_json::to_string(categories).unwrap_or_else(|_| "[]".to_string());
    let mut url = url::Url::parse(&format!(
        "{}/api/skipSegments/{prefix}",
        api_base.trim_end_matches('/')
    ))
    .expect("valid SponsorBlock base URL");
    url.query_pairs_mut()
        .append_pair("categories", &cats_json)
        .append_pair("actionTypes", r#"["skip","mute"]"#);
    url.to_string()
}

pub fn parse_segments(json: &str, video_id: &str) -> Result<Vec<SponsorSegment>> {
    let value: Value = serde_json::from_str(json)?;
    let Some(items) = value.as_array() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in items {
        if let Some(segs) = item.get("segments").and_then(Value::as_array) {
            if item.get("videoID").and_then(Value::as_str) != Some(video_id) {
                continue;
            }
            out.extend(segs.iter().filter_map(parse_single_segment));
        } else if let Some(s) = parse_single_segment(item) {
            out.push(s);
        }
    }
    out.retain(|s| s.end > s.start && s.start >= 0.0);
    out.sort_by(|a, b| {
        a.start
            .partial_cmp(&b.start)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(out)
}

pub async fn fetch_segments(
    client: &reqwest::Client,
    video_id: &str,
    categories: &[&str],
) -> Result<Vec<SponsorSegment>> {
    let url = build_hash_prefix_url(DEFAULT_SPONSORBLOCK_API, video_id, categories);
    let resp = client.get(&url).send().await.map_err(|e| CoreError::Http {
        status: e.status().map(|s| s.as_u16()),
        message: e.to_string(),
    })?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    if !resp.status().is_success() {
        return Err(CoreError::Http {
            status: Some(resp.status().as_u16()),
            message: format!("SponsorBlock returned HTTP {}", resp.status()),
        });
    }
    let body = resp.text().await.map_err(|e| CoreError::Http {
        status: None,
        message: e.to_string(),
    })?;
    parse_segments(&body, video_id)
}

fn parse_single_segment(v: &Value) -> Option<SponsorSegment> {
    let seg = v.get("segment")?.as_array()?;
    let start = seg.first()?.as_f64()?;
    let end = seg.get(1)?.as_f64()?;
    Some(SponsorSegment {
        start,
        end,
        category: v
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or("sponsor")
            .to_string(),
        action_type: v
            .get("actionType")
            .and_then(Value::as_str)
            .unwrap_or("skip")
            .to_string(),
    })
}
