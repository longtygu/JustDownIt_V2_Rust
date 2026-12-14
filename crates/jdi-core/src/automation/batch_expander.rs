use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;
use url::Url;

fn wildcard_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\[(?P<start>\d+)-(?P<end>\d+)(?::(?P<step>\d+))?\]|\[(?P<cstart>[A-Za-z])-(?P<cend>[A-Za-z])\]")
            .expect("valid wildcard regex")
    })
}

/// Normalizes a URL for deduplication by lowercasing only scheme and host while preserving
/// case-sensitive path, query, and fragment segments.
fn dedup_url_key(raw: &str) -> String {
    if let Ok(mut u) = Url::parse(raw) {
        if let Some(h) = u.host_str().map(str::to_ascii_lowercase) {
            let _ = u.set_host(Some(&h));
        }
        u.to_string()
    } else {
        raw.to_string()
    }
}

pub struct BatchUrlExpander;

impl BatchUrlExpander {
    pub fn expand_pattern(pattern: &str, max_results: usize) -> Vec<String> {
        let trimmed = pattern.trim();
        if trimmed.is_empty() || max_results == 0 {
            return Vec::new();
        }
        if !wildcard_regex().is_match(trimmed) {
            return if Url::parse(trimmed).is_ok() {
                vec![trimmed.to_string()]
            } else {
                Vec::new()
            };
        }

        let mut results = Vec::new();
        expand_recursive(trimmed, &mut results, max_results);
        results
    }

    pub fn parse_from_text(raw_text: &str, max_results: usize) -> Vec<String> {
        if raw_text.trim().is_empty() || max_results == 0 {
            return Vec::new();
        }

        let mut results = Vec::new();
        let mut seen = HashSet::new();

        for line in raw_text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let remaining = max_results.saturating_sub(results.len());
            if remaining == 0 {
                break;
            }
            for expanded in Self::expand_pattern(trimmed, remaining) {
                if Url::parse(&expanded).is_ok() && seen.insert(dedup_url_key(&expanded)) {
                    results.push(expanded);
                    if results.len() >= max_results {
                        return results;
                    }
                }
            }
        }

        results
    }
}

fn expand_recursive(current: &str, results: &mut Vec<String>, max_results: usize) {
    if results.len() >= max_results {
        return;
    }

    let Some(caps) = wildcard_regex().captures(current) else {
        if Url::parse(current).is_ok() {
            results.push(current.to_string());
        }
        return;
    };

    let full = caps.get(0).unwrap();
    let prefix = &current[..full.start()];
    let suffix = &current[full.end()..];
    let limit = max_results.saturating_sub(results.len());

    for token in enumerate_tokens(&caps, limit) {
        if results.len() >= max_results {
            break;
        }
        let next = format!("{prefix}{token}{suffix}");
        expand_recursive(&next, results, max_results);
    }
}

fn enumerate_tokens(caps: &regex::Captures<'_>, max_tokens: usize) -> Vec<String> {
    if max_tokens == 0 {
        return Vec::new();
    }

    if let (Some(s_m), Some(e_m)) = (caps.name("start"), caps.name("end")) {
        let s_str = s_m.as_str();
        let e_str = e_m.as_str();
        let (Ok(start), Ok(end)) = (s_str.parse::<i64>(), e_str.parse::<i64>()) else {
            return Vec::new();
        };
        let step = caps
            .name("step")
            .and_then(|m| m.as_str().parse::<i64>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(1);
        let width = if s_str.len() > 1 && s_str.starts_with('0') {
            s_str.len()
        } else {
            0
        };

        let mut out = Vec::with_capacity(max_tokens.min(1024));
        if start <= end {
            let mut i = start;
            while i <= end && out.len() < max_tokens {
                if width > 0 {
                    out.push(format!("{i:0width$}"));
                } else {
                    out.push(i.to_string());
                }
                match i.checked_add(step) {
                    Some(next) => i = next,
                    None => break,
                }
            }
        } else {
            let mut i = start;
            while i >= end && out.len() < max_tokens {
                if width > 0 {
                    out.push(format!("{i:0width$}"));
                } else {
                    out.push(i.to_string());
                }
                match i.checked_sub(step) {
                    Some(next) => i = next,
                    None => break,
                }
            }
        }
        return out;
    }

    if let (Some(cs), Some(ce)) = (caps.name("cstart"), caps.name("cend")) {
        let start = cs.as_str().as_bytes()[0];
        let end = ce.as_str().as_bytes()[0];
        let mut out = Vec::new();
        if start <= end {
            for b in (start..=end).take(max_tokens) {
                out.push((b as char).to_string());
            }
        } else {
            for b in (end..=start).rev().take(max_tokens) {
                out.push((b as char).to_string());
            }
        }
        return out;
    }

    Vec::new()
}
