use std::collections::HashMap;
use std::path::Path;

use url::Url;

use crate::models::{DownloadRequest, PortableSettings, SiteRule};

pub struct SiteRulesService {
    settings: PortableSettings,
}

impl SiteRulesService {
    pub fn new(settings: PortableSettings) -> Self {
        Self { settings }
    }

    pub fn rules(&self) -> &[SiteRule] {
        &self.settings.site_rules
    }

    pub fn match_url(&self, raw_url: &str) -> Option<&SiteRule> {
        let url = Url::parse(raw_url).ok()?;
        let host = url.host_str()?.trim().to_ascii_lowercase();
        if host.is_empty() || self.settings.site_rules.is_empty() {
            return None;
        }

        let mut best: Option<&SiteRule> = None;
        let mut best_score: i32 = -1;

        for rule in &self.settings.site_rules {
            if !rule.is_enabled || rule.domain_pattern.trim().is_empty() {
                continue;
            }
            let pattern = rule.domain_pattern.trim().to_ascii_lowercase();
            let score = compute_match_score(&host, &pattern);
            if score > best_score {
                best_score = score;
                best = Some(rule);
            }
        }
        best
    }

    pub fn apply_rule(&self, mut req: DownloadRequest) -> DownloadRequest {
        let Some(rule) = self.match_url(&req.url).cloned() else {
            return req;
        };

        if let Some(rule_headers) = &rule.custom_headers {
            let mut merged: HashMap<String, String> = HashMap::new();
            for (k, v) in rule_headers {
                if !k.trim().is_empty() {
                    merged.insert(k.clone(), v.clone());
                }
            }
            for (k, v) in req.headers {
                if !k.trim().is_empty() {
                    merged.insert(k, v);
                }
            }
            req.headers = merged;
        }

        if let Some(mc) = rule.max_connections.filter(|&v| v > 0) {
            req.max_connections = Some(mc.clamp(1, 48));
        }

        if req.speed_limit_bps == 0 {
            if let Some(limit) = rule.speed_limit_bps.filter(|&v| v > 0) {
                req.speed_limit_bps = limit;
            }
        }

        if let Some(rule_dir) = rule
            .save_directory
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let is_default_dir = req.save_directory.trim().is_empty()
                || paths_equal_ci(
                    &req.save_directory,
                    &self.settings.default_download_directory,
                );
            if is_default_dir {
                req.save_directory = rule_dir.to_string();
            }
        }

        if req.proxy.is_none() && rule.proxy.is_some() {
            req.proxy = rule.proxy;
        }

        if rule.sequential_mode {
            req.sequential_mode = true;
        }

        req
    }
}

fn compute_match_score(host: &str, pattern: &str) -> i32 {
    if host == pattern {
        return 1000 + (pattern.len() as i32);
    }
    if let Some(suffix) = pattern.strip_prefix("*.") {
        if host == suffix || host.ends_with(&format!(".{suffix}")) {
            return 500 + (suffix.len() as i32);
        }
    }
    if pattern.contains('*') {
        let re_str = format!("^{}$", regex::escape(pattern).replace(r"\*", ".*"));
        if let Ok(re) = regex::Regex::new(&re_str) {
            if re.is_match(host) {
                return 200 + (pattern.len() as i32);
            }
        }
    }
    -1
}

fn paths_equal_ci(a: &str, b: &str) -> bool {
    let pa = Path::new(a.trim());
    let pb = Path::new(b.trim());
    pa.to_string_lossy()
        .eq_ignore_ascii_case(&pb.to_string_lossy())
}
