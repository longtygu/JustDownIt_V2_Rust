use std::collections::HashSet;
use std::net::IpAddr;
use std::sync::OnceLock;

use regex::Regex;
use url::Url;

fn url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r#"(?i)\b(?:https?|ftps?|sftp)://[^\s<>"'`]+|magnet:\?[^\s<>"'`]*xt=urn:btih:[A-Za-z0-9]{32,40}[^\s<>"'`]*"#,
        )
        .expect("valid clipboard URL regex")
    })
}

fn trim_trailing_punctuation(raw: &str) -> &str {
    let mut s = raw;
    while let Some(last) = s.chars().last() {
        let should_strip = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' => true,
            ')' => {
                let open = s.chars().filter(|&c| c == '(').count();
                let close = s.chars().filter(|&c| c == ')').count();
                close > open
            }
            ']' => {
                let open = s.chars().filter(|&c| c == '[').count();
                let close = s.chars().filter(|&c| c == ']').count();
                close > open
            }
            '}' => {
                let open = s.chars().filter(|&c| c == '{').count();
                let close = s.chars().filter(|&c| c == '}').count();
                close > open
            }
            _ => false,
        };
        if should_strip {
            s = &s[..s.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    s
}

fn is_local_or_link_local(host: &str) -> bool {
    let clean = host.trim_matches(['[', ']']);
    if clean.eq_ignore_ascii_case("localhost") || clean.to_ascii_lowercase().ends_with(".localhost")
    {
        return true;
    }
    if let Ok(ip) = clean.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_loopback() || v4.is_unspecified() || v4.is_link_local(),
            IpAddr::V6(v6) => {
                v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        };
    }
    false
}

fn dedup_url_key(parsed: &Url) -> String {
    let mut clone = parsed.clone();
    if let Some(h) = clone.host_str().map(str::to_ascii_lowercase) {
        let _ = clone.set_host(Some(&h));
    }
    clone.to_string()
}

pub struct ClipboardUrlParser;

impl ClipboardUrlParser {
    pub fn extract_urls(text: &str) -> Vec<String> {
        if text.trim().is_empty() {
            return Vec::new();
        }

        let mut results = Vec::new();
        let mut seen = HashSet::new();

        for mat in url_regex().find_iter(text) {
            let candidate = trim_trailing_punctuation(mat.as_str());
            if candidate.is_empty() {
                continue;
            }

            if candidate.to_ascii_lowercase().starts_with("magnet:") {
                if seen.insert(candidate.to_ascii_lowercase()) {
                    results.push(candidate.to_string());
                }
                continue;
            }

            let Ok(parsed) = Url::parse(candidate) else {
                continue;
            };
            let is_local = parsed
                .host_str()
                .map(is_local_or_link_local)
                .unwrap_or(true);
            if is_local {
                continue;
            }

            let key = dedup_url_key(&parsed);
            if seen.insert(key) {
                results.push(parsed.to_string());
            }
        }

        results
    }
}
