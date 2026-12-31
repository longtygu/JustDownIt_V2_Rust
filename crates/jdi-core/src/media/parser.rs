use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{CoreError, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFormatOption {
    pub format_id: String,
    pub ext: String,
    pub height: Option<i32>,
    pub width: Option<i32>,
    pub fps: Option<f64>,
    pub vcodec: Option<String>,
    pub acodec: Option<String>,
    pub dynamic_range: Option<String>,
    pub filesize_bytes: Option<i64>,
    pub display_label: String,
    /// Optional direct resolved media/audio URL when multiple tracks are scanned on a single page.
    #[serde(default)]
    pub direct_url: Option<String>,
}

impl MediaFormatOption {
    pub fn is_audio_only(&self) -> bool {
        let no_video = self.height.is_none_or(|h| h <= 0)
            && self
                .vcodec
                .as_deref()
                .is_none_or(|v| v.trim().is_empty() || v.eq_ignore_ascii_case("none"));
        let audio_ext = matches!(
            self.ext.to_ascii_lowercase().as_str(),
            "mp3"
                | "m4a"
                | "flac"
                | "wav"
                | "aac"
                | "ogg"
                | "oga"
                | "opus"
                | "wma"
                | "aiff"
                | "weba"
        );
        audio_ext
            || (no_video
                && self
                    .acodec
                    .as_deref()
                    .is_some_and(|a| !a.eq_ignore_ascii_case("none")))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    pub source_url: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration: Option<Duration>,
    pub thumbnail_url: Option<String>,
    pub formats: Vec<MediaFormatOption>,
    pub subtitles: Vec<String>,
    #[serde(default)]
    pub resolved_stream_url: Option<String>,
    #[serde(default)]
    pub resolved_referer: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaProgressUpdate {
    pub percent: f64,
    pub total_bytes: i64,
    pub speed_bps: f64,
    pub eta: Option<Duration>,
}

fn progress_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)^\[download\]\s+(?P<pct>\d+(?:\.\d+)?)%\s+of\s+~?\s*(?P<total>\d+(?:\.\d+)?)(?P<tunit>[KMGTP]?i?B)(?:\s+in\s+\d{2}:\d{2}(?::\d{2})?)?\s+at\s+(?:(?P<speed>\d+(?:\.\d+)?)(?P<sunit>[KMGTP]?i?B)/s|Unknown\s*B/s)(?:\s+ETA\s+(?:(?P<eta>\d{2}:\d{2}(?::\d{2})?)|Unknown))?",
        )
        .expect("valid yt-dlp progress regex")
    })
}

pub struct YtDlpParser;

impl YtDlpParser {
    pub fn parse_info_json(json: &str, source_url: &str) -> Result<MediaInfo> {
        if json.trim().is_empty() {
            return Err(CoreError::InvalidArgument("empty yt-dlp JSON".into()));
        }
        let root: Value = serde_json::from_str(json)?;
        let title = get_string(&root, "title").unwrap_or_else(|| "Untitled Media".to_string());
        let uploader = get_string(&root, "uploader").or_else(|| get_string(&root, "channel"));
        let duration_secs = get_f64(&root, "duration").filter(|&d| d >= 0.0 && d.is_finite());
        let duration = duration_secs.map(Duration::from_secs_f64);
        let thumbnail_url = get_string(&root, "thumbnail");

        let mut formats = Vec::new();
        if let Some(arr) = root.get("formats").and_then(Value::as_array) {
            for f in arr {
                if !f.is_object() {
                    continue;
                }
                let Some(format_id) = get_string(f, "format_id").filter(|s| !s.trim().is_empty())
                else {
                    continue;
                };
                let ext = get_string(f, "ext").unwrap_or_else(|| "mp4".to_string());
                if ext.eq_ignore_ascii_case("mhtml") {
                    continue;
                }

                let width = get_i32(f, "width");
                let height = get_i32(f, "height");
                let fps = get_f64(f, "fps");
                let mut vcodec = get_string(f, "vcodec");
                let acodec = get_string(f, "acodec");
                let hdr = get_string(f, "dynamic_range");
                let mut filesize = get_i64(f, "filesize").or_else(|| get_i64(f, "filesize_approx"));
                if filesize.is_none_or(|s| s <= 0) {
                    if let (Some(dur), Some(tbr)) = (duration_secs, get_f64(f, "tbr")) {
                        if dur > 0.0 && tbr > 0.0 {
                            filesize = Some((tbr * 1000.0 / 8.0 * dur).round() as i64);
                        }
                    }
                }
                let note = get_string(f, "format_note");
                let protocol = get_string(f, "protocol");
                if vcodec.as_deref().is_none_or(|v| v.trim().is_empty())
                    && (height.is_some_and(|h| h > 0) || width.is_some_and(|w| w > 0))
                    && protocol
                        .as_deref()
                        .is_some_and(|p| p.to_ascii_lowercase().contains("m3u8"))
                {
                    vcodec = Some("hls".to_string());
                }

                let res_label = match height {
                    Some(h) if h > 0 => format!("{h}p"),
                    _ => note.unwrap_or_else(|| "Audio".to_string()),
                };
                let fps_label = fps
                    .filter(|&v| v >= 48.0)
                    .map(|v| format!("{}fps", v.round() as i64))
                    .unwrap_or_default();
                let hdr_label = hdr
                    .as_deref()
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("SDR"))
                    .unwrap_or_default()
                    .to_string();
                let codec_label = vcodec
                    .as_deref()
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
                    .or_else(|| {
                        acodec
                            .as_deref()
                            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
                    })
                    .unwrap_or_default()
                    .to_string();

                let parts: Vec<String> = [
                    res_label,
                    ext.to_ascii_uppercase(),
                    fps_label,
                    hdr_label,
                    codec_label,
                ]
                .into_iter()
                .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("none"))
                .collect();

                formats.push(MediaFormatOption {
                    format_id,
                    ext,
                    height,
                    width,
                    fps,
                    vcodec,
                    acodec,
                    dynamic_range: hdr,
                    filesize_bytes: filesize,
                    display_label: parts.join(" · "),
                    direct_url: None,
                });
            }
        }

        formats.sort_by_key(|a| std::cmp::Reverse(a.height.unwrap_or(0)));

        let mut subtitles = Vec::new();
        if let Some(sub_obj) = root.get("subtitles").and_then(Value::as_object) {
            subtitles.extend(sub_obj.keys().cloned());
        }

        Ok(MediaInfo {
            source_url: source_url.to_string(),
            title,
            uploader,
            duration,
            thumbnail_url,
            formats,
            subtitles,
            resolved_stream_url: None,
            resolved_referer: None,
        })
    }

    pub fn parse_progress_line(line: &str) -> Option<MediaProgressUpdate> {
        let caps = progress_regex().captures(line.trim())?;
        let pct: f64 = caps.name("pct")?.as_str().parse().ok()?;
        let total_val: f64 = caps.name("total")?.as_str().parse().ok()?;
        let total_mult = unit_multiplier(caps.name("tunit")?.as_str());
        let speed_bps = match (caps.name("speed"), caps.name("sunit")) {
            (Some(sv), Some(su)) => {
                sv.as_str().parse::<f64>().unwrap_or(0.0) * unit_multiplier(su.as_str())
            }
            _ => 0.0,
        };
        let eta = caps.name("eta").and_then(|m| parse_eta(m.as_str()));

        Some(MediaProgressUpdate {
            percent: pct.clamp(0.0, 100.0),
            total_bytes: (total_val * total_mult).round() as i64,
            speed_bps,
            eta,
        })
    }
}

fn unit_multiplier(unit: &str) -> f64 {
    match unit.to_ascii_lowercase().as_str() {
        "b" => 1.0,
        "kb" => 1_000.0,
        "kib" => 1_024.0,
        "mb" => 1_000_000.0,
        "mib" => 1_048_576.0,
        "gb" => 1_000_000_000.0,
        "gib" => 1_073_741_824.0,
        "tb" => 1_000_000_000_000.0,
        "tib" => 1_099_511_627_776.0,
        _ => 1.0,
    }
}

fn parse_eta(raw: &str) -> Option<Duration> {
    let parts: Vec<u64> = raw
        .split(':')
        .map(|p| p.parse::<u64>().ok())
        .collect::<Option<Vec<_>>>()?;
    match parts.as_slice() {
        [m, s] => Some(Duration::from_secs(m * 60 + s)),
        [h, m, s] => Some(Duration::from_secs(h * 3600 + m * 60 + s)),
        _ => None,
    }
}

fn get_string(obj: &Value, key: &str) -> Option<String> {
    match obj.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn get_f64(obj: &Value, key: &str) -> Option<f64> {
    obj.get(key)?.as_f64().filter(|v| v.is_finite())
}

fn get_i32(obj: &Value, key: &str) -> Option<i32> {
    let v = obj.get(key)?;
    v.as_i64().and_then(|n| i32::try_from(n).ok()).or_else(|| {
        v.as_f64()
            .filter(|f| f.is_finite())
            .map(|f| f.round() as i32)
    })
}

fn get_i64(obj: &Value, key: &str) -> Option<i64> {
    let v = obj.get(key)?;
    v.as_i64().or_else(|| {
        v.as_f64()
            .filter(|f| f.is_finite())
            .map(|f| f.round() as i64)
    })
}
