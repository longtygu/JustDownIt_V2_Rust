use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;
use url::Url;

fn url_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?i)\b(?:https?|ftps?|sftp)://[^\s<>"'`]+|magnet:\?xt=urn:btih:[A-Za-z0-9]{32,40}[^\s<>"'`]*"#)
            .expect("valid clipboard URL regex")
    })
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
            let candidate = mat
                .as_str()
                .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}', '\'', '"']);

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
            let is_loopback = parsed
                .host_str()
                .map(|h| {
                    h.eq_ignore_ascii_case("localhost")
                        || h == "127.0.0.1"
                        || h == "::1"
                        || h == "[::1]"
                })
                .unwrap_or(true);
            if is_loopback {
                continue;
            }

            let normalized = parsed.as_str();
            if seen.insert(normalized.to_ascii_lowercase()) {
                results.push(normalized.to_string());
            }
        }

        results
    }
}
