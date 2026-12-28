use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use chrono::Local;

const MAX_MEMORY_LINES: usize = 500;
const MAX_LOG_FILE_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Default)]
struct ActivityLogState {
    lines: VecDeque<String>,
    file_path: Option<PathBuf>,
}

fn global_state() -> &'static Mutex<ActivityLogState> {
    static STATE: OnceLock<Mutex<ActivityLogState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(ActivityLogState::default()))
}

/// Global in-memory + optional file-backed activity log for full app diagnostics.
/// Automatically redacts secrets, cookies, bearer tokens, and authorization headers.
pub struct ActivityLog;

impl ActivityLog {
    /// Records an activity entry with timestamp, level, source tag, and redacted message.
    pub fn record(level: &str, source: &str, message: &str) {
        let now = Local::now().format("%H:%M:%S");
        let lvl = level.trim().to_ascii_uppercase();
        let src = source.trim();
        let clean = redact_secrets(message);
        let line = format!("[{now}] [{lvl}] [{src}] {clean}");

        let maybe_path = {
            let Ok(mut state) = global_state().lock() else {
                return;
            };
            if state.lines.len() >= MAX_MEMORY_LINES {
                state.lines.pop_front();
            }
            state.lines.push_back(line.clone());
            state.file_path.clone()
        };

        if let Some(path) = maybe_path {
            append_line_to_file(&path, &line);
        }
    }

    /// Configures or disables the persistent file sink (`<logs_dir>/activity.log`).
    pub fn set_file_sink(path: Option<PathBuf>) {
        if let Ok(mut state) = global_state().lock() {
            state.file_path = path;
        }
    }

    /// Returns the currently configured log file path, if enabled.
    pub fn file_sink() -> Option<PathBuf> {
        global_state().lock().ok().and_then(|s| s.file_path.clone())
    }

    /// Returns up to the most recent `limit` log lines joined by newlines (newest at bottom).
    pub fn snapshot(limit: usize) -> String {
        let Ok(state) = global_state().lock() else {
            return String::new();
        };
        let max = limit.max(1);
        let skip = state.lines.len().saturating_sub(max);
        state
            .lines
            .iter()
            .skip(skip)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Returns total entries currently held in the ring buffer.
    pub fn len() -> usize {
        global_state().lock().map(|s| s.lines.len()).unwrap_or(0)
    }

    /// Returns true if no entries are currently buffered.
    pub fn is_empty() -> bool {
        Self::len() == 0
    }

    /// Clears all buffered in-memory entries.
    pub fn clear_memory() {
        if let Ok(mut state) = global_state().lock() {
            state.lines.clear();
        }
    }

    /// Clears the in-memory buffer and truncates the active log file (if any).
    pub fn clear_all() {
        let path = {
            let Ok(mut state) = global_state().lock() else {
                return;
            };
            state.lines.clear();
            state.file_path.clone()
        };
        if let Some(p) = path {
            let _ = fs::remove_file(&p);
            let backup = p.with_extension("log.1");
            let _ = fs::remove_file(&backup);
        }
    }
}

fn append_line_to_file(path: &PathBuf, line: &str) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() >= MAX_LOG_FILE_BYTES {
            let backup = path.with_extension("log.1");
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(path, &backup);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Redacts common credential patterns (cookies, authorization headers, bearer tokens, API keys).
pub fn redact_secrets(raw: &str) -> String {
    let mut out = raw.replace(['\r', '\n'], " ");
    for key in [
        "bearer ",
        "basic ",
        "authorization=",
        "authorization:",
        "cookie=",
        "cookie:",
        "set-cookie:",
        "x-api-key:",
        "api_key=",
        "apikey=",
        "password=",
        "token=",
    ] {
        out = redact_key_value(&out, key);
    }
    out
}

fn redact_key_value(input: &str, needle_lower: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        let rest_lower = rest.to_ascii_lowercase();
        let Some(pos) = rest_lower.find(needle_lower) else {
            result.push_str(rest);
            break;
        };
        let end_key = pos + needle_lower.len();
        result.push_str(&rest[..end_key]);
        let after = &rest[end_key..];
        let trimmed_lead = after.len() - after.trim_start().len();
        result.push_str(&after[..trimmed_lead]);
        let val_part = &after[trimmed_lead..];
        let val_lower = val_part.to_ascii_lowercase();
        if (needle_lower == "authorization:" || needle_lower == "authorization=")
            && (val_lower.starts_with("bearer ")
                || val_lower.starts_with("basic ")
                || val_lower.starts_with("digest "))
        {
            // Keep the scheme word; the credential token right after it was already redacted
            // by the earlier "bearer "/"basic " pass (or redact it now for "digest ").
            let scheme_end = val_part.find(' ').unwrap_or(val_part.len());
            result.push_str(&val_part[..scheme_end]);
            let after_scheme = &val_part[scheme_end..];
            let sp = after_scheme.len() - after_scheme.trim_start().len();
            result.push_str(&after_scheme[..sp]);
            let tok_part = &after_scheme[sp..];
            let tok_end = tok_part
                .find([' ', ';', '&', ',', '"', '\'', '}'])
                .unwrap_or(tok_part.len());
            if tok_end > 0 {
                result.push_str("[REDACTED]");
            }
            rest = &tok_part[tok_end..];
            continue;
        }
        let val_end = val_part
            .find([' ', ';', '&', ',', '"', '\'', '}'])
            .unwrap_or(val_part.len());
        if val_end > 0 {
            result.push_str("[REDACTED]");
        }
        rest = &val_part[val_end..];
    }
    result
}
