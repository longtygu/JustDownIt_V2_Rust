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

const COMPOUND_EXTENSIONS: &[&str] = &[".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst"];

fn is_windows_reserved_stem(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_matches(['.', ' '])
        .to_ascii_uppercase();
    WINDOWS_RESERVED.contains(&stem.as_str())
}

fn split_preserved_extension(name: &str) -> (&str, &str) {
    let bytes = name.as_bytes();
    for &comp in COMPOUND_EXTENSIONS {
        if bytes.len() > comp.len() {
            let idx = bytes.len() - comp.len();
            if bytes[idx..].eq_ignore_ascii_case(comp.as_bytes()) {
                return name.split_at(idx);
            }
        }
    }

    if let Some(dot) = name.rfind('.') {
        if dot > 0 {
            let ext = &name[dot..];
            if (2..=16).contains(&ext.len())
                && ext[1..]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return (&name[..dot], ext);
            }
        }
    }

    (name, "")
}

fn truncate_utf8_on_boundary(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut cut = max_bytes;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    &s[..cut]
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
    if is_windows_reserved_stem(&result) {
        result.insert(0, '_');
    }

    if result.len() > MAX_FILENAME_UTF8_BYTES {
        let (stem_part, ext_part) = split_preserved_extension(&result);
        let stem_budget = MAX_FILENAME_UTF8_BYTES.saturating_sub(ext_part.len());
        let mut trunc_stem = truncate_utf8_on_boundary(stem_part, stem_budget)
            .trim_end_matches(['.', ' '])
            .to_string();

        if trunc_stem.is_empty() {
            return "download.bin".to_string();
        }

        if is_windows_reserved_stem(&trunc_stem) {
            let reserved_budget = stem_budget.saturating_sub(1);
            let adjusted = truncate_utf8_on_boundary(&trunc_stem, reserved_budget)
                .trim_end_matches(['.', ' '])
                .to_string();
            trunc_stem = format!("_{adjusted}");
        }

        return format!("{trunc_stem}{ext_part}");
    }

    result
}
