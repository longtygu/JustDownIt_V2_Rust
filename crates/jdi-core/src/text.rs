use percent_encoding::percent_decode_str;

const MAX_FILENAME_UTF8_BYTES: usize = 240;

const WINDOWS_RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

fn is_bidi_override(ch: char) -> bool {
    matches!(
        ch,
        '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

pub fn parse_content_disposition_filename(header: &str) -> Option<String> {
    // Prefer RFC 5987 `filename*=` over legacy `filename=`.
    let mut plain_candidate: Option<String> = None;

    for part in header.split(';') {
        let trimmed = part.trim();
        let lower = trimmed.to_ascii_lowercase();

        if lower.starts_with("filename*=") {
            let raw = trimmed["filename*=".len()..].trim().trim_matches('"');
            let value = if let Some((_, rest)) = raw.split_once("''") {
                rest
            } else {
                raw
            };
            let decoded = percent_decode_str(value).decode_utf8_lossy().into_owned();
            let clean = sanitize_filename(&decoded);
            if !clean.is_empty() && clean != "download.bin" {
                return Some(clean);
            }
        } else if lower.starts_with("filename=") {
            let raw = trimmed["filename=".len()..].trim().trim_matches('"');
            let decoded = percent_decode_str(raw).decode_utf8_lossy().into_owned();
            let clean = sanitize_filename(&decoded);
            if !clean.is_empty() && clean != "download.bin" {
                plain_candidate = Some(clean);
            }
        }
    }

    plain_candidate
}

pub fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();

    let mut cleaned = String::with_capacity(base.len());
    for ch in base.chars() {
        if ch.is_control() || ch == '\0' || is_bidi_override(ch) {
            continue;
        }
        match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => cleaned.push('_'),
            _ => cleaned.push(ch),
        }
    }

    let trimmed = cleaned.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return "download.bin".to_string();
    }

    let mut result = trimmed.to_string();
    let stem = result
        .split('.')
        .next()
        .unwrap_or(&result)
        .trim()
        .to_ascii_uppercase();
    if WINDOWS_RESERVED.contains(&stem.as_str()) {
        result.insert(0, '_');
    }

    if result.len() > MAX_FILENAME_UTF8_BYTES {
        let mut cut = MAX_FILENAME_UTF8_BYTES;
        while cut > 0 && !result.is_char_boundary(cut) {
            cut -= 1;
        }
        let truncated = result[..cut].trim_end_matches(['.', ' ']).to_string();
        if truncated.is_empty() {
            return "download.bin".to_string();
        }
        return truncated;
    }

    result
}
