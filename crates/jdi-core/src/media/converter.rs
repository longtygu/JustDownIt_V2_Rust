//! Dedicated FFmpeg Media Converter (ported from JustDownIt v0.3.1 `MediaConverterService`)
//! combined with Prism Download Manager's "Make Smaller" (target-size 2-pass video/audio/image
//! compression planner & executor, MIT-licensed design).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::{CoreError, Result};

pub const VIDEO_FORMATS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "gif"];
pub const AUDIO_FORMATS: &[&str] = &["mp3", "m4a", "flac", "wav", "opus", "ogg", "aac"];

const SHRINK_SAFETY_FACTOR: f64 = 0.95;
const MIN_VIDEO_KBPS: f64 = 150.0;
const MIN_AUDIO_KBPS: f64 = 32.0;
const MAX_AUDIO_KBPS: u32 = 320;
const MP3_BITRATES: &[u32] = &[
    32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaProbeSummary {
    pub file_path: String,
    pub file_size_bytes: u64,
    pub duration_secs: Option<f64>,
    pub video_codec: Option<String>,
    pub resolution: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub audio_codec: Option<String>,
    pub audio_bitrate_kbps: Option<u32>,
    pub audio_sample_rate_hz: Option<u32>,
    pub has_video: bool,
    pub has_audio: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaConvertRequest {
    pub input_path: String,
    pub output_directory: String,
    pub target_format: String,
    pub overwrite_original: bool,
    pub video_codec: String, // "auto", "copy", "libx264", "libx265", "libvpx-vp9"
    pub crf: u8,             // 18..=36 (default 23)
    pub preset: String,      // "ultrafast".."veryslow" (default "medium")
    pub max_height: Option<u32>,
    pub audio_bitrate_kbps: u32, // 64..=320 (default 192)
    pub trim_start: Option<String>,
    pub trim_end: Option<String>,
}

impl Default for MediaConvertRequest {
    fn default() -> Self {
        Self {
            input_path: String::new(),
            output_directory: String::new(),
            target_format: "mp4".to_string(),
            overwrite_original: false,
            video_codec: "auto".to_string(),
            crf: 23,
            preset: "medium".to_string(),
            max_height: None,
            audio_bitrate_kbps: 192,
            trim_start: None,
            trim_end: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShrinkPreset {
    Discord10Mb,
    WhatsApp16Mb,
    Email25Mb,
    CustomMb(u64),
}

impl ShrinkPreset {
    pub fn target_bytes(self) -> u64 {
        let mb = match self {
            Self::Discord10Mb => 10,
            Self::WhatsApp16Mb => 16,
            Self::Email25Mb => 25,
            Self::CustomMb(v) => v.max(1),
        };
        mb * 1024 * 1024
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Discord10Mb => "Discord (10 MB)",
            Self::WhatsApp16Mb => "WhatsApp (16 MB)",
            Self::Email25Mb => "Email (25 MB)",
            Self::CustomMb(_) => "Custom MB",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShrinkVerdict {
    Ok,
    AlreadySmall,
    TooLong,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShrinkGrade {
    Low,
    Ok,
    Good,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShrinkPlan {
    pub verdict: ShrinkVerdict,
    pub grade: Option<ShrinkGrade>,
    pub target_bytes: u64,
    pub estimated_bytes: Option<u64>,
    pub output_ext: String,
    pub max_height: Option<u32>,
    pub target_fps: Option<u32>,
    pub video_kbps: Option<u32>,
    pub audio_kbps: Option<u32>,
    pub summary: String,
}

fn duration_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"Duration:\s*(?P<h>\d{2}):(?P<m>\d{2}):(?P<s>\d{2}(?:\.\d+)?)")
            .expect("duration regex")
    })
}

fn video_stream_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"Stream\s+#\d+:\d+[^:]*:\s*Video:\s*(?P<codec>[a-zA-Z0-9_]+).*?(?P<w>\d{2,5})x(?P<h>\d{2,5})(?:.*?(?P<fps>\d+(?:\.\d+)?)\s*fps)?")
            .expect("video stream regex")
    })
}

fn audio_stream_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"Stream\s+#\d+:\d+[^:]*:\s*Audio:\s*(?P<codec>[a-zA-Z0-9_]+)(?:.*?(?P<hz>\d{4,6})\s*Hz)?(?:.*?(?P<kbps>\d+)\s*kb/s)?")
            .expect("audio stream regex")
    })
}

pub fn is_audio_format(fmt: &str) -> bool {
    let clean = fmt.trim().trim_start_matches('.').to_ascii_lowercase();
    AUDIO_FORMATS.contains(&clean.as_str())
}

pub fn is_video_format(fmt: &str) -> bool {
    let clean = fmt.trim().trim_start_matches('.').to_ascii_lowercase();
    VIDEO_FORMATS.contains(&clean.as_str())
}

pub fn parse_probe_output(
    full_path: &str,
    file_size_bytes: u64,
    ffmpeg_stderr: &str,
) -> MediaProbeSummary {
    let duration_secs = duration_re().captures(ffmpeg_stderr).and_then(|c| {
        let h: f64 = c["h"].parse().ok()?;
        let m: f64 = c["m"].parse().ok()?;
        let s: f64 = c["s"].parse().ok()?;
        Some(h * 3600.0 + m * 60.0 + s)
    });

    let mut video_codec = None;
    let mut resolution = None;
    let mut width = None;
    let mut height = None;
    let mut fps = None;
    let mut has_video = false;
    if let Some(c) = video_stream_re().captures(ffmpeg_stderr) {
        let codec = c["codec"].to_string();
        if !codec.eq_ignore_ascii_case("mjpeg") && !codec.eq_ignore_ascii_case("png") {
            has_video = true;
            let w: Option<u32> = c["w"].parse().ok();
            let h: Option<u32> = c["h"].parse().ok();
            width = w;
            height = h;
            resolution = Some(format!("{}x{}", &c["w"], &c["h"]));
            fps = c.name("fps").and_then(|m| m.as_str().parse::<f64>().ok());
            video_codec = Some(codec);
        }
    }

    let mut audio_codec = None;
    let mut audio_sample_rate_hz = None;
    let mut audio_bitrate_kbps = None;
    let mut has_audio = false;
    if let Some(c) = audio_stream_re().captures(ffmpeg_stderr) {
        has_audio = true;
        audio_codec = Some(c["codec"].to_string());
        audio_sample_rate_hz = c.name("hz").and_then(|m| m.as_str().parse::<u32>().ok());
        audio_bitrate_kbps = c.name("kbps").and_then(|m| m.as_str().parse::<u32>().ok());
    }

    MediaProbeSummary {
        file_path: full_path.to_string(),
        file_size_bytes,
        duration_secs,
        video_codec,
        resolution,
        width,
        height,
        fps,
        audio_codec,
        audio_bitrate_kbps,
        audio_sample_rate_hz,
        has_video,
        has_audio,
    }
}

/// Pure planner for Prism-inspired "Make Smaller" compression: computes the exact video/audio
/// bitrates, resolution cap, FPS cap, and visual quality grade before invoking FFmpeg.
pub fn plan_shrink(probe: &MediaProbeSummary, target_bytes: u64) -> ShrinkPlan {
    if probe.file_size_bytes > 0 && probe.file_size_bytes <= target_bytes {
        return ShrinkPlan {
            verdict: ShrinkVerdict::AlreadySmall,
            grade: Some(ShrinkGrade::Good),
            target_bytes,
            estimated_bytes: Some(probe.file_size_bytes),
            output_ext: if probe.has_video {
                "mp4".to_string()
            } else {
                "mp3".to_string()
            },
            max_height: probe.height,
            target_fps: None,
            video_kbps: None,
            audio_kbps: probe.audio_bitrate_kbps,
            summary: format!(
                "Already under limit ({:.1} MB <= {:.1} MB).",
                probe.file_size_bytes as f64 / (1024.0 * 1024.0),
                target_bytes as f64 / (1024.0 * 1024.0)
            ),
        };
    }

    let Some(dur) = probe.duration_secs.filter(|&d| d > 0.1 && d.is_finite()) else {
        return ShrinkPlan {
            verdict: ShrinkVerdict::Unknown,
            grade: None,
            target_bytes,
            estimated_bytes: None,
            output_ext: if probe.has_video { "mp4" } else { "mp3" }.to_string(),
            max_height: None,
            target_fps: None,
            video_kbps: None,
            audio_kbps: None,
            summary: "Could not read media duration (FFmpeg probe required).".to_string(),
        };
    };

    let usable_bits = (target_bytes as f64) * SHRINK_SAFETY_FACTOR * 8.0;
    let total_kbps = usable_bits / dur / 1000.0;

    if probe.has_video {
        let audio_kbps = if !probe.has_audio {
            0u32
        } else if total_kbps >= 1500.0 {
            128
        } else if total_kbps >= 600.0 {
            96
        } else {
            64
        };
        let video_kbps = total_kbps - f64::from(audio_kbps);
        if video_kbps < MIN_VIDEO_KBPS {
            return ShrinkPlan {
                verdict: ShrinkVerdict::TooLong,
                grade: None,
                target_bytes,
                estimated_bytes: None,
                output_ext: "mp4".to_string(),
                max_height: None,
                target_fps: None,
                video_kbps: None,
                audio_kbps: Some(audio_kbps),
                summary: format!(
                    "Video too long ({:.0}s) to fit inside {:.1} MB cleanly.",
                    dur,
                    target_bytes as f64 / (1024.0 * 1024.0)
                ),
            };
        }

        let max_height = if video_kbps >= 2500.0 {
            1080
        } else if video_kbps >= 1200.0 {
            720
        } else if video_kbps >= 600.0 {
            480
        } else {
            360
        };
        let eff_height = probe.height.map_or(max_height, |h| h.min(max_height));
        let target_fps = (video_kbps < 1500.0).then_some(30);
        let grade = if video_kbps >= 1800.0 {
            ShrinkGrade::Good
        } else if video_kbps >= 650.0 {
            ShrinkGrade::Ok
        } else {
            ShrinkGrade::Low
        };
        let v_kbps = video_kbps.floor() as u32;
        let est_bytes = (((f64::from(v_kbps + audio_kbps) * 1000.0) / 8.0) * dur) as u64;

        ShrinkPlan {
            verdict: ShrinkVerdict::Ok,
            grade: Some(grade),
            target_bytes,
            estimated_bytes: Some(est_bytes.min(target_bytes)),
            output_ext: "mp4".to_string(),
            max_height: Some(eff_height),
            target_fps,
            video_kbps: Some(v_kbps),
            audio_kbps: (audio_kbps > 0).then_some(audio_kbps),
            summary: format!(
                "MP4 H.264 {eff_height}p{} · {v_kbps} kbps video + {audio_kbps} kbps audio ({grade:?})",
                target_fps.map_or(String::new(), |f| format!(" @{f}fps"))
            ),
        }
    } else if probe.has_audio {
        if total_kbps < MIN_AUDIO_KBPS {
            return ShrinkPlan {
                verdict: ShrinkVerdict::TooLong,
                grade: None,
                target_bytes,
                estimated_bytes: None,
                output_ext: "mp3".to_string(),
                max_height: None,
                target_fps: None,
                video_kbps: None,
                audio_kbps: None,
                summary: format!(
                    "Audio too long ({:.0}s) to fit inside {:.1} MB.",
                    dur,
                    target_bytes as f64 / (1024.0 * 1024.0)
                ),
            };
        }
        let capped = (total_kbps.floor() as u32).min(MAX_AUDIO_KBPS);
        let chosen = MP3_BITRATES
            .iter()
            .copied()
            .rev()
            .find(|&r| r <= capped)
            .unwrap_or(32);
        let grade = if chosen >= 160 {
            ShrinkGrade::Good
        } else if chosen >= 96 {
            ShrinkGrade::Ok
        } else {
            ShrinkGrade::Low
        };
        let est_bytes = (((f64::from(chosen) * 1000.0) / 8.0) * dur) as u64;
        ShrinkPlan {
            verdict: ShrinkVerdict::Ok,
            grade: Some(grade),
            target_bytes,
            estimated_bytes: Some(est_bytes.min(target_bytes)),
            output_ext: "mp3".to_string(),
            max_height: None,
            target_fps: None,
            video_kbps: None,
            audio_kbps: Some(chosen),
            summary: format!("MP3 {chosen} kbps ({grade:?})"),
        }
    } else {
        ShrinkPlan {
            verdict: ShrinkVerdict::Unknown,
            grade: None,
            target_bytes,
            estimated_bytes: None,
            output_ext: "mp4".to_string(),
            max_height: None,
            target_fps: None,
            video_kbps: None,
            audio_kbps: None,
            summary: "Unsupported media stream for target-size shrinking.".to_string(),
        }
    }
}

pub fn build_convert_ffmpeg_args(
    req: &MediaConvertRequest,
    output_path: &Path,
    emit_progress_pipe: bool,
) -> Result<Vec<String>> {
    let fmt = req
        .target_format
        .trim()
        .trim_start_matches('.')
        .to_ascii_lowercase();
    let is_audio = is_audio_format(&fmt);
    let is_video = is_video_format(&fmt);
    if !is_audio && !is_video {
        return Err(CoreError::InvalidArgument(format!(
            "unsupported target format '{fmt}'"
        )));
    }

    let mut args = vec![
        "-y".to_string(),
        "-hide_banner".to_string(),
        "-loglevel".to_string(),
        "error".to_string(),
    ];
    if emit_progress_pipe {
        args.push("-progress".to_string());
        args.push("pipe:1".to_string());
    }
    if let Some(start) = req
        .trim_start
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("-ss".to_string());
        args.push(start.to_string());
    }
    args.push("-i".to_string());
    args.push(req.input_path.clone());
    if let Some(end) = req
        .trim_end
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("-to".to_string());
        args.push(end.to_string());
    }

    if is_audio {
        args.push("-vn".to_string());
        let (acodec, needs_bitrate) = match fmt.as_str() {
            "mp3" => ("libmp3lame", true),
            "m4a" | "aac" => ("aac", true),
            "opus" => ("libopus", true),
            "ogg" => ("libvorbis", true),
            "flac" => ("flac", false),
            "wav" => ("pcm_s16le", false),
            _ => ("aac", true),
        };
        args.push("-c:a".to_string());
        args.push(acodec.to_string());
        if needs_bitrate {
            args.push("-b:a".to_string());
            args.push(format!("{}k", req.audio_bitrate_kbps.clamp(64, 320)));
        }
    } else if fmt == "gif" {
        let scale = req.max_height.unwrap_or(480).clamp(144, 1080);
        args.push("-vf".to_string());
        args.push(format!("fps=15,scale=-2:'min({scale},ih)':flags=lanczos"));
    } else {
        let vcodec = match req.video_codec.trim().to_ascii_lowercase().as_str() {
            "copy" => "copy",
            "libx265" | "hevc" | "h265" => "libx265",
            "libvpx-vp9" | "vp9" => "libvpx-vp9",
            "libx264" | "h264" => "libx264",
            _ if fmt == "webm" => "libvpx-vp9",
            _ => "libx264",
        };
        args.push("-c:v".to_string());
        args.push(vcodec.to_string());
        if vcodec != "copy" {
            args.push("-crf".to_string());
            args.push(req.crf.clamp(16, 36).to_string());
            if vcodec == "libx264" || vcodec == "libx265" {
                let preset = if req.preset.trim().is_empty() {
                    "medium"
                } else {
                    req.preset.trim()
                };
                args.push("-preset".to_string());
                args.push(preset.to_string());
                args.push("-pix_fmt".to_string());
                args.push("yuv420p".to_string());
            }
            if let Some(h) = req.max_height.filter(|&v| v >= 144) {
                args.push("-vf".to_string());
                args.push(format!("scale=-2:'min({h},ih)'"));
            }
        }
        let acodec = if fmt == "webm" { "libopus" } else { "aac" };
        args.push("-c:a".to_string());
        args.push(acodec.to_string());
        args.push("-b:a".to_string());
        args.push(format!("{}k", req.audio_bitrate_kbps.clamp(64, 320)));
        if fmt == "mp4" || fmt == "mov" {
            args.push("-movflags".to_string());
            args.push("+faststart".to_string());
        }
    }

    args.push(output_path.to_string_lossy().into_owned());
    Ok(args)
}

pub struct MediaConverterService {
    ffmpeg_override: Option<PathBuf>,
}

impl MediaConverterService {
    pub fn new(ffmpeg_override: Option<PathBuf>) -> Self {
        Self { ffmpeg_override }
    }

    pub fn resolve_ffmpeg_path(&self) -> Option<PathBuf> {
        if let Some(p) = &self.ffmpeg_override {
            if p.is_file() {
                return Some(p.clone());
            }
        }
        #[cfg(windows)]
        let names = ["ffmpeg.exe", "ffmpeg"];
        #[cfg(not(windows))]
        let names = ["ffmpeg"];

        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            for name in names {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        None
    }

    pub async fn probe_file(&self, input_path: &Path) -> Result<MediaProbeSummary> {
        if !input_path.is_file() {
            return Err(CoreError::NotFound(format!(
                "source media file not found: {}",
                input_path.display()
            )));
        }
        let size_bytes = tokio::fs::metadata(input_path).await?.len();
        let full_str = input_path.to_string_lossy().into_owned();
        let Some(ffmpeg) = self.resolve_ffmpeg_path() else {
            return Ok(MediaProbeSummary {
                file_path: full_str,
                file_size_bytes: size_bytes,
                duration_secs: None,
                video_codec: None,
                resolution: None,
                width: None,
                height: None,
                fps: None,
                audio_codec: None,
                audio_bitrate_kbps: None,
                audio_sample_rate_hz: None,
                has_video: false,
                has_audio: false,
            });
        };

        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-i"])
            .arg(input_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let out = tokio::time::timeout(Duration::from_secs(15), cmd.output())
            .await
            .map_err(|_| CoreError::Internal("FFmpeg media probe timed out".into()))??;
        let stderr = String::from_utf8_lossy(&out.stderr);
        Ok(parse_probe_output(&full_str, size_bytes, &stderr))
    }

    pub async fn convert_file<F>(
        &self,
        req: &MediaConvertRequest,
        mut on_progress_pct: F,
    ) -> Result<PathBuf>
    where
        F: FnMut(f64),
    {
        let ffmpeg = self
            .resolve_ffmpeg_path()
            .ok_or_else(|| CoreError::NotFound("FFmpeg binary not found".into()))?;
        let input = PathBuf::from(&req.input_path);
        if !input.is_file() {
            return Err(CoreError::NotFound(format!(
                "input file not found: {}",
                input.display()
            )));
        }
        let probe = self.probe_file(&input).await.ok();
        let total_us = probe
            .as_ref()
            .and_then(|p| p.duration_secs)
            .map(|d| (d * 1_000_000.0) as u64)
            .unwrap_or(0);

        let fmt = req
            .target_format
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase();
        let out_dir = if req.output_directory.trim().is_empty() {
            input
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."))
        } else {
            PathBuf::from(req.output_directory.trim())
        };
        tokio::fs::create_dir_all(&out_dir).await?;

        let stem = input
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("converted");
        let final_out = out_dir.join(format!("{stem}.{fmt}"));
        let temp_out = out_dir.join(format!(
            ".{stem}.{}.tmp.{fmt}",
            uuid::Uuid::new_v4().simple()
        ));

        let args = build_convert_ffmpeg_args(req, &temp_out, true)?;
        let status = run_ffmpeg_with_progress(&ffmpeg, &args, total_us, &mut on_progress_pct).await;
        if let Err(e) = status {
            let _ = tokio::fs::remove_file(&temp_out).await;
            return Err(e);
        }

        finalize_converted_output(&input, &temp_out, &final_out, req.overwrite_original).await
    }

    /// Compresses `input_path` to fit inside `target_bytes` using a 2-pass H.264 plan for video
    /// or targeted CBR MP3 for audio.
    pub async fn shrink_file<F>(
        &self,
        input_path: &Path,
        output_dir: Option<&Path>,
        target_bytes: u64,
        mut on_progress_pct: F,
    ) -> Result<(PathBuf, ShrinkPlan)>
    where
        F: FnMut(f64),
    {
        let ffmpeg = self
            .resolve_ffmpeg_path()
            .ok_or_else(|| CoreError::NotFound("FFmpeg binary not found".into()))?;
        let probe = self.probe_file(input_path).await?;
        let plan = plan_shrink(&probe, target_bytes);
        if plan.verdict != ShrinkVerdict::Ok {
            return Err(CoreError::InvalidArgument(plan.summary.clone()));
        }

        let total_us = probe
            .duration_secs
            .map(|d| (d * 1_000_000.0) as u64)
            .unwrap_or(0);
        let out_dir = output_dir
            .map(Path::to_path_buf)
            .or_else(|| input_path.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        tokio::fs::create_dir_all(&out_dir).await?;

        let stem = input_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("shrunk");
        let target_mb = (target_bytes / (1024 * 1024)).max(1);
        let final_out = out_dir.join(format!("{stem}_under{target_mb}MB.{}", plan.output_ext));
        let temp_out = out_dir.join(format!(
            ".{stem}.{}.shrink.{}",
            uuid::Uuid::new_v4().simple(),
            plan.output_ext
        ));

        if let Some(v_kbps) = plan.video_kbps {
            let passlog = out_dir.join(format!(".jdi_2pass_{}", uuid::Uuid::new_v4().simple()));
            let mut vf_parts = Vec::new();
            if let Some(h) = plan.max_height {
                vf_parts.push(format!("scale=-2:'min({h},ih)'"));
            }
            if let Some(fps) = plan.target_fps {
                vf_parts.push(format!("fps={fps}"));
            }
            let vf = vf_parts.join(",");

            // Pass 1 (analysis -> null sink)
            let mut pass1 = vec![
                "-y".into(),
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-progress".into(),
                "pipe:1".into(),
                "-i".into(),
                input_path.to_string_lossy().into_owned(),
                "-c:v".into(),
                "libx264".into(),
                "-b:v".into(),
                format!("{v_kbps}k"),
                "-pass".into(),
                "1".into(),
                "-passlogfile".into(),
                passlog.to_string_lossy().into_owned(),
                "-an".into(),
                "-f".into(),
                "null".into(),
            ];
            if !vf.is_empty() {
                pass1.insert(pass1.len() - 4, "-vf".into());
                pass1.insert(pass1.len() - 4, vf.clone());
            }
            pass1.push(if cfg!(windows) { "NUL" } else { "/dev/null" }.into());

            let res1 = run_ffmpeg_with_progress(&ffmpeg, &pass1, total_us, &mut |p| {
                on_progress_pct(p * 0.45);
            })
            .await;

            // Pass 2 (actual encode -> temp_out)
            let res2 = if res1.is_ok() {
                let mut pass2 = vec![
                    "-y".into(),
                    "-hide_banner".into(),
                    "-loglevel".into(),
                    "error".into(),
                    "-progress".into(),
                    "pipe:1".into(),
                    "-i".into(),
                    input_path.to_string_lossy().into_owned(),
                    "-c:v".into(),
                    "libx264".into(),
                    "-pix_fmt".into(),
                    "yuv420p".into(),
                    "-b:v".into(),
                    format!("{v_kbps}k"),
                    "-pass".into(),
                    "2".into(),
                    "-passlogfile".into(),
                    passlog.to_string_lossy().into_owned(),
                ];
                if !vf.is_empty() {
                    pass2.push("-vf".into());
                    pass2.push(vf);
                }
                if let Some(a_kbps) = plan.audio_kbps {
                    pass2.extend([
                        "-c:a".into(),
                        "aac".into(),
                        "-b:a".into(),
                        format!("{a_kbps}k"),
                    ]);
                } else {
                    pass2.push("-an".into());
                }
                pass2.extend([
                    "-movflags".into(),
                    "+faststart".into(),
                    temp_out.to_string_lossy().into_owned(),
                ]);
                run_ffmpeg_with_progress(&ffmpeg, &pass2, total_us, &mut |p| {
                    on_progress_pct(45.0 + p * 0.55);
                })
                .await
            } else {
                res1
            };

            // Clean up 2-pass log files
            for suffix in ["-0.log", "-0.log.mbtree"] {
                let mut p = passlog.as_os_str().to_owned();
                p.push(suffix);
                let _ = tokio::fs::remove_file(PathBuf::from(p)).await;
            }
            if let Err(e) = res2 {
                let _ = tokio::fs::remove_file(&temp_out).await;
                return Err(e);
            }
        } else if let Some(a_kbps) = plan.audio_kbps {
            let args = vec![
                "-y".into(),
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-progress".into(),
                "pipe:1".into(),
                "-i".into(),
                input_path.to_string_lossy().into_owned(),
                "-vn".into(),
                "-c:a".into(),
                "libmp3lame".into(),
                "-b:a".into(),
                format!("{a_kbps}k"),
                temp_out.to_string_lossy().into_owned(),
            ];
            if let Err(e) =
                run_ffmpeg_with_progress(&ffmpeg, &args, total_us, &mut on_progress_pct).await
            {
                let _ = tokio::fs::remove_file(&temp_out).await;
                return Err(e);
            }
        }

        let final_path =
            finalize_converted_output(input_path, &temp_out, &final_out, false).await?;
        Ok((final_path, plan))
    }
}

async fn run_ffmpeg_with_progress<F>(
    ffmpeg: &Path,
    args: &[String],
    total_us: u64,
    on_progress_pct: &mut F,
) -> Result<()>
where
    F: FnMut(f64),
{
    let mut cmd = Command::new(ffmpeg);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;

    // Concurrently drain stderr in a bounded buffer so FFmpeg never deadlocks on a full OS pipe.
    let stderr_handle = child.stderr.take().map(|mut stderr| {
        tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut tail = Vec::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                tail.extend_from_slice(&buf[..n]);
                if tail.len() > 8192 {
                    let excess = tail.len() - 4096;
                    tail.drain(..excess);
                }
            }
            String::from_utf8_lossy(&tail).into_owned()
        })
    });

    let stdout_opt = child.stdout.take();
    let run_fut = async {
        if let Some(stdout) = stdout_opt {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(val) = line.strip_prefix("out_time_us=") {
                    if total_us > 0 {
                        if let Ok(us) = val.trim().parse::<u64>() {
                            let pct = ((us as f64) / (total_us as f64) * 100.0).clamp(0.0, 99.9);
                            on_progress_pct(pct);
                        }
                    }
                } else if line.trim() == "progress=end" {
                    on_progress_pct(100.0);
                }
            }
        }
        child.wait().await
    };

    let status = tokio::time::timeout(Duration::from_secs(3600), run_fut)
        .await
        .map_err(|_| CoreError::Internal("FFmpeg conversion timed out".into()))??;
    let stderr_tail = match stderr_handle {
        Some(h) => h.await.unwrap_or_default(),
        None => String::new(),
    };
    if !status.success() {
        return Err(CoreError::Internal(format!(
            "FFmpeg exited with status {status}: {}",
            stderr_tail.trim()
        )));
    }
    Ok(())
}

async fn finalize_converted_output(
    input: &Path,
    temp_out: &Path,
    final_out: &Path,
    overwrite_original: bool,
) -> Result<PathBuf> {
    let mut target = final_out.to_path_buf();
    if !overwrite_original && tokio::fs::try_exists(&target).await.unwrap_or(false) {
        let stem = final_out
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("output");
        let ext = final_out
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("mp4");
        let parent = final_out.parent().unwrap_or_else(|| Path::new("."));
        for i in 1..1000 {
            let cand = parent.join(format!("{stem} ({i}).{ext}"));
            if !tokio::fs::try_exists(&cand).await.unwrap_or(false) {
                target = cand;
                break;
            }
        }
    } else if overwrite_original && tokio::fs::try_exists(&target).await.unwrap_or(false) {
        let _ = tokio::fs::remove_file(&target).await;
    }

    tokio::fs::rename(temp_out, &target).await?;
    if overwrite_original && input != target {
        let _ = tokio::fs::remove_file(input).await;
    }
    Ok(target)
}
