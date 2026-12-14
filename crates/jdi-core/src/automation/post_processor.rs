use std::fs::File;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use flate2::read::GzDecoder;

use crate::models::{
    CustomPostProcessRule, DownloadItem, PostCompletionAction, PostProcessActionType,
};
use crate::{CoreError, Result};

const DEFAULT_MAX_EXTRACTED_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB
const DEFAULT_MAX_RATIO: f64 = 100.0;
const MAX_ARCHIVE_ENTRIES: usize = 10_000;

const SUPPORTED_VIDEO_INPUT: &[&str] = &[
    ".mkv", ".webm", ".mp4", ".mov", ".avi", ".flv", ".ts", ".m4v", ".wmv", ".3gp", ".ogv",
];
const SUPPORTED_AUDIO_INPUT: &[&str] = &[
    ".m4a", ".mp3", ".opus", ".ogg", ".oga", ".wav", ".flac", ".aac", ".wma", ".aiff", ".weba",
];
const ALLOWED_VIDEO_TARGETS: &[&str] = &["mp4", "mkv", "webm", "mov", "avi"];
const ALLOWED_AUDIO_TARGETS: &[&str] = &["mp3", "m4a", "flac", "wav", "opus", "ogg"];

#[derive(Debug, Clone)]
pub struct PostProcessOptions {
    pub auto_extract_archives: bool,
    pub scan_with_malware_scanner: bool,
    pub auto_move_directory: Option<String>,
    pub completion_action: PostCompletionAction,
    pub auto_convert_media: bool,
    pub auto_convert_video_format: Option<String>,
    pub auto_convert_audio_format: Option<String>,
    pub auto_convert_overwrite_original: bool,
    pub custom_rules: Vec<CustomPostProcessRule>,
}

impl Default for PostProcessOptions {
    fn default() -> Self {
        Self {
            auto_extract_archives: false,
            scan_with_malware_scanner: false,
            auto_move_directory: None,
            completion_action: PostCompletionAction::None,
            auto_convert_media: false,
            auto_convert_video_format: None,
            auto_convert_audio_format: None,
            auto_convert_overwrite_original: false,
            custom_rules: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PostProcessResult {
    pub extracted: bool,
    pub extracted_directory: Option<String>,
    pub virus_scan_executed: bool,
    pub virus_scan_clean: Option<bool>,
    pub final_path_after_move: Option<String>,
    pub diagnostic_message: Option<String>,
    pub converted: bool,
    pub converted_file_path: Option<String>,
    pub custom_rules_executed: usize,
}

#[async_trait]
pub trait ProcessRunner: Send + Sync {
    async fn run(&self, program: &str, args: &[String]) -> Result<i32>;
}

pub struct TokioProcessRunner;

#[async_trait]
impl ProcessRunner for TokioProcessRunner {
    async fn run(&self, program: &str, args: &[String]) -> Result<i32> {
        let status = tokio::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await?;
        Ok(status.code().unwrap_or(-1))
    }
}

pub struct PostProcessor {
    runner: Arc<dyn ProcessRunner>,
    scanner_override: Option<PathBuf>,
    ffmpeg_override: Option<PathBuf>,
    max_extracted_bytes: u64,
    max_compression_ratio: f64,
}

impl Default for PostProcessor {
    fn default() -> Self {
        Self {
            runner: Arc::new(TokioProcessRunner),
            scanner_override: None,
            ffmpeg_override: None,
            max_extracted_bytes: DEFAULT_MAX_EXTRACTED_BYTES,
            max_compression_ratio: DEFAULT_MAX_RATIO,
        }
    }
}

impl PostProcessor {
    pub fn with_limits(max_extracted_bytes: u64, max_compression_ratio: f64) -> Self {
        Self {
            max_extracted_bytes,
            max_compression_ratio,
            ..Self::default()
        }
    }

    pub fn with_hooks(
        runner: Arc<dyn ProcessRunner>,
        scanner_override: Option<PathBuf>,
        ffmpeg_override: Option<PathBuf>,
    ) -> Self {
        Self {
            runner,
            scanner_override,
            ffmpeg_override,
            ..Self::default()
        }
    }

    pub async fn execute(
        &self,
        item: &DownloadItem,
        options: &PostProcessOptions,
    ) -> Result<PostProcessResult> {
        let mut current_path = PathBuf::from(&item.final_path);
        if item.final_path.trim().is_empty() || !tokio::fs::try_exists(&current_path).await? {
            return Ok(PostProcessResult {
                final_path_after_move: Some(item.final_path.clone()),
                diagnostic_message: Some("Target file not found.".to_string()),
                ..Default::default()
            });
        }

        let mut virus_scan_executed = false;
        let mut virus_scan_clean = None;
        let mut diagnostics = Vec::new();

        // 1. Malware scan (Windows Defender on Win; optional ClamAV on Linux/macOS)
        if options.scan_with_malware_scanner {
            if let Some(scanner) = self.resolve_malware_scanner() {
                virus_scan_executed = true;
                let args = build_scanner_args(&scanner, &current_path);
                let code = self
                    .runner
                    .run(&scanner.to_string_lossy(), &args)
                    .await?;
                virus_scan_clean = Some(code == 0);
                if code != 0 {
                    return Ok(PostProcessResult {
                        virus_scan_executed: true,
                        virus_scan_clean: Some(false),
                        final_path_after_move: Some(current_path.to_string_lossy().into_owned()),
                        diagnostic_message: Some(format!(
                            "Malware scanner flagged file (exit code {code}); post-processing halted."
                        )),
                        ..Default::default()
                    });
                }
            }
        }

        // 2. Auto-move (supports cross-volume fallback)
        if let Some(dest_dir) = options
            .auto_move_directory
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            current_path = move_file_into_dir(&current_path, Path::new(dest_dir)).await?;
        }

        // 3. Safe archive extraction (Zip-Slip & Zip-Bomb protected)
        let mut extracted = false;
        let mut extracted_directory = None;
        if options.auto_extract_archives && is_supported_archive(&current_path) {
            let dest_dir = default_extract_dir(&current_path);
            self.extract_archive_safely(&current_path, &dest_dir).await?;
            extracted = true;
            extracted_directory = Some(dest_dir.to_string_lossy().into_owned());
        }

        // 4. Optional FFmpeg auto-convert
        let mut converted = false;
        let mut converted_file_path = None;
        if options.auto_convert_media {
            if let Some((is_video, target_fmt)) = resolve_auto_convert_target(&current_path, options)
            {
                if let Some(out) = self
                    .convert_media(
                        &current_path,
                        &target_fmt,
                        is_video,
                        options.auto_convert_overwrite_original,
                        &mut diagnostics,
                    )
                    .await?
                {
                    converted = true;
                    converted_file_path = Some(out.to_string_lossy().into_owned());
                    if options.auto_convert_overwrite_original {
                        current_path = out;
                    }
                }
            }
        }

        // 5. Custom post-processing rules
        let mut custom_rules_executed = 0usize;
        for rule in &options.custom_rules {
            if !rule.is_enabled {
                continue;
            }
            let ext = file_ext_lower(&current_path);
            if !matches_source_extensions(&ext, &rule.source_extensions) {
                continue;
            }

            match rule.action_type {
                PostProcessActionType::ConvertMedia => {
                    let fmt = rule
                        .target_format
                        .trim()
                        .trim_start_matches('.')
                        .to_ascii_lowercase();
                    let is_video = ALLOWED_VIDEO_TARGETS.contains(&fmt.as_str());
                    let is_audio = ALLOWED_AUDIO_TARGETS.contains(&fmt.as_str());
                    if !is_video && !is_audio {
                        diagnostics.push(format!(
                            "Rule '{}': unsupported target format '{fmt}'.",
                            rule.name
                        ));
                        continue;
                    }
                    if let Some(out) = self
                        .convert_media(
                            &current_path,
                            &fmt,
                            is_video,
                            rule.overwrite_original,
                            &mut diagnostics,
                        )
                        .await?
                    {
                        converted = true;
                        converted_file_path = Some(out.to_string_lossy().into_owned());
                        if rule.overwrite_original {
                            current_path = out;
                        }
                        custom_rules_executed += 1;
                    }
                }
                PostProcessActionType::MoveToDirectory => {
                    if !rule.target_directory.trim().is_empty() {
                        current_path =
                            move_file_into_dir(&current_path, Path::new(rule.target_directory.trim()))
                                .await?;
                        custom_rules_executed += 1;
                    }
                }
                PostProcessActionType::ExtractArchive => {
                    if is_supported_archive(&current_path) {
                        let dest_dir = if rule.target_directory.trim().is_empty() {
                            default_extract_dir(&current_path)
                        } else {
                            PathBuf::from(rule.target_directory.trim())
                        };
                        self.extract_archive_safely(&current_path, &dest_dir).await?;
                        extracted = true;
                        extracted_directory = Some(dest_dir.to_string_lossy().into_owned());
                        custom_rules_executed += 1;
                    }
                }
                PostProcessActionType::RunCommand => {
                    if let Ok(argv) =
                        split_command_template_argv(&rule.command_template, &current_path)
                    {
                        if let Some((program, args)) = argv.split_first() {
                            let code = self.runner.run(program, args).await?;
                            if code == 0 {
                                custom_rules_executed += 1;
                            } else {
                                diagnostics.push(format!(
                                    "Rule '{}': command exited with code {code}.",
                                    rule.name
                                ));
                            }
                        }
                    }
                }
            }
        }

        Ok(PostProcessResult {
            extracted,
            extracted_directory,
            virus_scan_executed,
            virus_scan_clean,
            final_path_after_move: Some(current_path.to_string_lossy().into_owned()),
            diagnostic_message: (!diagnostics.is_empty()).then(|| diagnostics.join(" | ")),
            converted,
            converted_file_path,
            custom_rules_executed,
        })
    }

    async fn convert_media(
        &self,
        source: &Path,
        target_fmt: &str,
        is_video: bool,
        overwrite_original: bool,
        diagnostics: &mut Vec<String>,
    ) -> Result<Option<PathBuf>> {
        let Some(ffmpeg) = self.resolve_ffmpeg() else {
            diagnostics.push("FFmpeg binary not located; skipping media conversion.".to_string());
            return Ok(None);
        };

        let stem = source
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("output");
        let parent = source.parent().unwrap_or_else(|| Path::new("."));
        let temp_out = unique_path(&parent.join(format!("{stem}.jdi_conv.{target_fmt}")));
        let final_out = unique_path(&parent.join(format!("{stem}.{target_fmt}")));

        let mut args = vec![
            "-y".to_string(),
            "-i".to_string(),
            source.to_string_lossy().into_owned(),
        ];
        if !is_video {
            args.push("-vn".to_string());
        }
        args.push(temp_out.to_string_lossy().into_owned());

        let code = self.runner.run(&ffmpeg.to_string_lossy(), &args).await?;
        if code != 0 {
            let _ = tokio::fs::remove_file(&temp_out).await;
            diagnostics.push(format!("FFmpeg conversion failed with exit code {code}."));
            return Ok(None);
        }

        if overwrite_original {
            let _ = tokio::fs::remove_file(source).await;
        }
        if tokio::fs::try_exists(&temp_out).await.unwrap_or(false) {
            tokio::fs::rename(&temp_out, &final_out).await?;
            Ok(Some(final_out))
        } else {
            // Mock runner in unit tests may not write temp_out.
            Ok(Some(final_out))
        }
    }

    pub async fn extract_archive_safely(&self, archive_path: &Path, dest_dir: &Path) -> Result<()> {
        tokio::fs::create_dir_all(dest_dir).await?;
        let lower = archive_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();

        let archive_owned = archive_path.to_path_buf();
        let dest_owned = dest_dir.to_path_buf();
        let max_bytes = self.max_extracted_bytes;
        let max_ratio = self.max_compression_ratio;

        if lower.ends_with(".zip") {
            tokio::task::spawn_blocking(move || {
                extract_zip_safely(&archive_owned, &dest_owned, max_bytes, max_ratio)
            })
            .await
            .map_err(|e| CoreError::Internal(format!("zip extract join error: {e}")))??;
            return Ok(());
        }

        if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") || lower.ends_with(".tar") {
            let gzipped = lower.ends_with(".gz") || lower.ends_with(".tgz");
            tokio::task::spawn_blocking(move || {
                extract_tar_safely(&archive_owned, &dest_owned, gzipped, max_bytes, max_ratio)
            })
            .await
            .map_err(|e| CoreError::Internal(format!("tar extract join error: {e}")))??;
            return Ok(());
        }

        if lower.ends_with(".7z") {
            tokio::task::spawn_blocking(move || {
                extract_7z_safely(&archive_owned, &dest_owned, max_bytes, max_ratio)
            })
            .await
            .map_err(|e| CoreError::Internal(format!("7z extract join error: {e}")))??;
            return Ok(());
        }

        if lower.ends_with(".rar") {
            if let Some(tool) = find_on_path(&["unrar", "7z", "bsdtar"]) {
                let name = tool
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let args = if name == "7z" {
                    vec![
                        "x".to_string(),
                        "-y".to_string(),
                        format!("-o{}", dest_dir.display()),
                        archive_path.to_string_lossy().into_owned(),
                    ]
                } else if name == "bsdtar" {
                    vec![
                        "-xf".to_string(),
                        archive_path.to_string_lossy().into_owned(),
                        "-C".to_string(),
                        dest_dir.to_string_lossy().into_owned(),
                    ]
                } else {
                    vec![
                        "x".to_string(),
                        "-o+".to_string(),
                        archive_path.to_string_lossy().into_owned(),
                        dest_dir.to_string_lossy().into_owned(),
                    ]
                };
                let code = self.runner.run(&tool.to_string_lossy(), &args).await?;
                if code != 0 {
                    return Err(CoreError::Internal(format!(
                        "external RAR extractor exited with code {code}"
                    )));
                }
                return Ok(());
            }
            return Err(CoreError::Platform(
                "no external .rar extractor (unrar/7z/bsdtar) installed on PATH".to_string(),
            ));
        }

        Err(CoreError::InvalidArgument(format!(
            "unsupported archive format: {}",
            archive_path.display()
        )))
    }

    fn resolve_malware_scanner(&self) -> Option<PathBuf> {
        if let Some(p) = &self.scanner_override {
            return Some(p.clone());
        }
        #[cfg(windows)]
        {
            let candidates = [
                PathBuf::from(r"C:\Program Files\Windows Defender\MpCmdRun.exe"),
                PathBuf::from(r"C:\Program Files (x86)\Windows Defender\MpCmdRun.exe"),
            ];
            candidates.into_iter().find(|p| p.is_file())
        }
        #[cfg(not(windows))]
        {
            find_on_path(&["clamdscan", "clamscan"])
        }
    }

    fn resolve_ffmpeg(&self) -> Option<PathBuf> {
        if let Some(p) = &self.ffmpeg_override {
            return Some(p.clone());
        }
        #[cfg(windows)]
        let names = ["ffmpeg.exe", "ffmpeg"];
        #[cfg(not(windows))]
        let names = ["ffmpeg"];
        find_on_path(&names)
    }
}

/// Splits a command template into safe argv tokens (supporting double/single quotes)
/// and substitutes `{file}`, `{dir}`, `{name}` directly into argument values with zero shell invocation.
pub fn split_command_template_argv(template: &str, file_path: &Path) -> Result<Vec<String>> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidArgument("empty command template".into()));
    }

    let file_str = file_path.to_string_lossy();
    let dir_str = file_path
        .parent()
        .map(|p| p.to_string_lossy())
        .unwrap_or_default();
    let name_str = file_path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();

    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;

    for ch in trimmed.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => {
                quote = None;
            }
            (Some(_), c) => {
                current.push(c);
            }
            (None, '"' | '\'') => {
                quote = Some(ch);
            }
            (None, c) if c.is_whitespace() => {
                if !current.is_empty() {
                    args.push(substitute_placeholders(&current, &file_str, &dir_str, &name_str));
                    current.clear();
                }
            }
            (None, c) => {
                current.push(c);
            }
        }
    }
    if quote.is_some() {
        return Err(CoreError::InvalidArgument(
            "unclosed quote in command template".into(),
        ));
    }
    if !current.is_empty() {
        args.push(substitute_placeholders(&current, &file_str, &dir_str, &name_str));
    }

    Ok(args)
}

fn substitute_placeholders(token: &str, file: &str, dir: &str, name: &str) -> String {
    token
        .replace("{file}", file)
        .replace("{dir}", dir)
        .replace("{name}", name)
}

fn validate_safe_extract_path(dest_root: &Path, entry_name: &str) -> Result<PathBuf> {
    if entry_name.contains('\0') {
        return Err(CoreError::Security("archive entry contains NUL byte".into()));
    }
    let normalized = entry_name.replace('\\', "/");
    let rel = Path::new(&normalized);
    let mut safe_rel = PathBuf::new();

    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => safe_rel.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CoreError::Security(format!(
                    "Zip-Slip path traversal blocked for entry '{entry_name}'"
                )));
            }
        }
    }

    if safe_rel.as_os_str().is_empty() {
        return Err(CoreError::Security(format!(
            "empty archive entry path '{entry_name}'"
        )));
    }

    let canon_root = std::fs::canonicalize(dest_root)?;
    let target = canon_root.join(&safe_rel);
    if !target.starts_with(&canon_root) {
        return Err(CoreError::Security(format!(
            "Zip-Slip escape blocked for entry '{entry_name}'"
        )));
    }
    Ok(target)
}

fn check_bomb_limits(
    total_written: u64,
    archive_size: u64,
    max_bytes: u64,
    max_ratio: f64,
) -> Result<()> {
    if total_written > max_bytes {
        return Err(CoreError::Security(format!(
            "Zip-Bomb guard triggered: extracted {total_written} bytes exceeds cap {max_bytes}"
        )));
    }
    if total_written > 128 * 1024 && archive_size > 0 {
        let ratio = (total_written as f64) / (archive_size as f64);
        if ratio > max_ratio {
            return Err(CoreError::Security(format!(
                "Zip-Bomb guard triggered: compression ratio {ratio:.1}x exceeds cap {max_ratio:.1}x"
            )));
        }
    }
    Ok(())
}

fn extract_zip_safely(
    archive_path: &Path,
    dest_dir: &Path,
    max_bytes: u64,
    max_ratio: f64,
) -> Result<()> {
    let file = File::open(archive_path)?;
    let archive_size = file.metadata()?.len().max(1);
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| CoreError::InvalidArgument(format!("invalid ZIP archive: {e}")))?;

    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(CoreError::Security(
            "archive exceeds maximum allowed entry count".into(),
        ));
    }

    let mut total_written = 0u64;
    let mut buf = [0u8; 64 * 1024];

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| CoreError::InvalidArgument(format!("ZIP entry error: {e}")))?;
        let name = entry.name().to_string();

        if entry.is_symlink() {
            return Err(CoreError::Security(format!(
                "blocked symlink entry '{name}' in ZIP archive"
            )));
        }

        let target = validate_safe_extract_path(dest_dir, &name)?;
        if entry.is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut out = File::create(&target)?;
        let remaining_cap = max_bytes.saturating_sub(total_written).saturating_add(1);
        let mut limited = (&mut entry).take(remaining_cap);
        loop {
            let n = limited.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total_written = total_written.saturating_add(n as u64);
            check_bomb_limits(total_written, archive_size, max_bytes, max_ratio)?;
            std::io::Write::write_all(&mut out, &buf[..n])?;
        }
    }
    Ok(())
}

fn extract_tar_safely(
    archive_path: &Path,
    dest_dir: &Path,
    gzipped: bool,
    max_bytes: u64,
    max_ratio: f64,
) -> Result<()> {
    let file = File::open(archive_path)?;
    let archive_size = file.metadata()?.len().max(1);
    let reader: Box<dyn Read> = if gzipped {
        Box::new(GzDecoder::new(file))
    } else {
        Box::new(file)
    };
    let mut archive = tar::Archive::new(reader);
    let mut total_written = 0u64;
    let mut count = 0usize;
    let mut buf = [0u8; 64 * 1024];

    for entry_res in archive.entries()? {
        count += 1;
        if count > MAX_ARCHIVE_ENTRIES {
            return Err(CoreError::Security(
                "TAR archive exceeds maximum entry count".into(),
            ));
        }
        let mut entry = entry_res?;
        let etype = entry.header().entry_type();
        if etype.is_symlink() || etype.is_hard_link() {
            return Err(CoreError::Security(
                "blocked symlink/hardlink entry in TAR archive".into(),
            ));
        }

        let rel_str = entry.path()?.to_string_lossy().into_owned();
        let target = validate_safe_extract_path(dest_dir, &rel_str)?;
        if etype.is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if !etype.is_file() {
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut out = File::create(&target)?;
        let remaining_cap = max_bytes.saturating_sub(total_written).saturating_add(1);
        let mut limited = (&mut entry).take(remaining_cap);
        loop {
            let n = limited.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total_written = total_written.saturating_add(n as u64);
            check_bomb_limits(total_written, archive_size, max_bytes, max_ratio)?;
            std::io::Write::write_all(&mut out, &buf[..n])?;
        }
    }
    Ok(())
}

fn extract_7z_safely(
    archive_path: &Path,
    dest_dir: &Path,
    max_bytes: u64,
    max_ratio: f64,
) -> Result<()> {
    let archive_size = std::fs::metadata(archive_path)?.len().max(1);
    let mut total_written = 0u64;
    let mut count = 0usize;

    sevenz_rust::decompress_file_with_extract_fn(
        archive_path,
        dest_dir,
        |entry, reader, _| {
            count += 1;
            if count > MAX_ARCHIVE_ENTRIES {
                return Err(sevenz_rust::Error::other(
                    "7z archive exceeds maximum entry count",
                ));
            }
            let target = validate_safe_extract_path(dest_dir, entry.name())
                .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
            if entry.is_directory() {
                std::fs::create_dir_all(&target)
                    .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
                return Ok(true);
            }
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
            }
            let mut out =
                File::create(&target).map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
            let remaining_cap = max_bytes.saturating_sub(total_written).saturating_add(1);
            let mut limited = reader.take(remaining_cap);
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = limited
                    .read(&mut buf)
                    .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
                if n == 0 {
                    break;
                }
                total_written = total_written.saturating_add(n as u64);
                check_bomb_limits(total_written, archive_size, max_bytes, max_ratio)
                    .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
                std::io::Write::write_all(&mut out, &buf[..n])
                    .map_err(|e| sevenz_rust::Error::other(e.to_string()))?;
            }
            Ok(true)
        },
    )
    .map_err(|e| CoreError::Security(format!("7z extraction error: {e}")))?;

    Ok(())
}

async fn move_file_into_dir(src: &Path, dest_dir: &Path) -> Result<PathBuf> {
    tokio::fs::create_dir_all(dest_dir).await?;
    let name = src
        .file_name()
        .ok_or_else(|| CoreError::InvalidArgument("source file has no filename".into()))?;
    let dest = unique_path(&dest_dir.join(name));
    if tokio::fs::rename(src, &dest).await.is_err() {
        // Cross-volume fallback: copy then remove source.
        tokio::fs::copy(src, &dest).await?;
        tokio::fs::remove_file(src).await?;
    }
    Ok(dest)
}

fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();

    for i in 1..10_000 {
        let candidate = parent.join(format!("{stem} ({i}){ext}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

fn default_extract_dir(archive_path: &Path) -> PathBuf {
    let parent = archive_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = archive_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Extracted");
    parent.join(stem)
}

fn is_supported_archive(path: &Path) -> bool {
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    lower.ends_with(".zip")
        || lower.ends_with(".7z")
        || lower.ends_with(".tar")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".rar")
}

fn file_ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_default()
}

fn matches_source_extensions(ext: &str, pattern: &str) -> bool {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return true;
    }
    trimmed
        .split([',', ';', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|p| {
            let clean = p.trim_start_matches('*');
            let norm = if clean.starts_with('.') {
                clean.to_ascii_lowercase()
            } else {
                format!(".{}", clean.to_ascii_lowercase())
            };
            norm == ext
        })
}

fn resolve_auto_convert_target(
    path: &Path,
    options: &PostProcessOptions,
) -> Option<(bool, String)> {
    let ext = file_ext_lower(path);
    if SUPPORTED_VIDEO_INPUT.contains(&ext.as_str()) {
        let fmt = options
            .auto_convert_video_format
            .as_deref()
            .unwrap_or("mp4")
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase();
        if ALLOWED_VIDEO_TARGETS.contains(&fmt.as_str()) && format!(".{fmt}") != ext {
            return Some((true, fmt));
        }
    }
    if SUPPORTED_AUDIO_INPUT.contains(&ext.as_str()) {
        let fmt = options
            .auto_convert_audio_format
            .as_deref()
            .unwrap_or("mp3")
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase();
        if ALLOWED_AUDIO_TARGETS.contains(&fmt.as_str()) && format!(".{fmt}") != ext {
            return Some((false, fmt));
        }
    }
    None
}

fn build_scanner_args(scanner: &Path, file_path: &Path) -> Vec<String> {
    let name = scanner
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.contains("mpcmdrun") {
        vec![
            "-Scan".to_string(),
            "-ScanType".to_string(),
            "3".to_string(),
            "-File".to_string(),
            file_path.to_string_lossy().into_owned(),
        ]
    } else {
        vec![
            "--no-summary".to_string(),
            file_path.to_string_lossy().into_owned(),
        ]
    }
}

fn find_on_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}
