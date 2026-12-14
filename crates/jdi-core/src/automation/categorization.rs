use std::path::Path;
use std::sync::Arc;

use regex::RegexBuilder;
use url::Url;

use crate::models::{CategoryRule, CategoryRuleType, PortableSettings};
use crate::traits::CategoryRuleRepository;
use crate::Result;

const BUILT_IN_GROUPS: &[(&str, &[&str])] = &[
    (
        "Video",
        &[
            ".mp4", ".mkv", ".avi", ".mov", ".webm", ".flv", ".ts", ".m4v",
        ],
    ),
    (
        "Audio",
        &[".mp3", ".flac", ".wav", ".aac", ".m4a", ".ogg", ".opus"],
    ),
    (
        "Archives",
        &[".zip", ".rar", ".7z", ".tar", ".gz", ".xz", ".bz2", ".iso"],
    ),
    (
        "Documents",
        &[
            ".pdf", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".txt", ".md", ".csv",
        ],
    ),
    (
        "Programs",
        &[
            ".exe",
            ".msi",
            ".msix",
            ".appx",
            ".bat",
            ".ps1",
            ".dmg",
            ".pkg",
            ".deb",
            ".rpm",
            ".appimage",
        ],
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategorizationResult {
    pub category_name: String,
    pub target_directory: String,
    pub matched_rule_id: Option<String>,
}

pub struct CategorizationService {
    rule_repo: Arc<dyn CategoryRuleRepository>,
    settings: Option<PortableSettings>,
}

impl CategorizationService {
    pub fn new(
        rule_repo: Arc<dyn CategoryRuleRepository>,
        settings: Option<PortableSettings>,
    ) -> Self {
        Self {
            rule_repo,
            settings,
        }
    }

    pub async fn resolve(
        &self,
        filename: &str,
        source_url: &str,
        default_root_dir: &Path,
    ) -> Result<CategorizationResult> {
        let mut rules: Vec<CategoryRule> = self
            .rule_repo
            .get_all()
            .await?
            .into_iter()
            .filter(|r| r.is_enabled)
            .collect();
        rules.sort_by_key(|r| r.priority);

        // 1. RegexFilename (highest precedence)
        for rule in rules
            .iter()
            .filter(|r| r.rule_type == CategoryRuleType::RegexFilename)
        {
            if is_pattern_match(filename, &rule.pattern) {
                return Ok(build_result(rule, default_root_dir));
            }
        }

        // 2. RegexDomain (match strictly against parsed hostname to prevent path-based domain spoofing)
        let parsed = Url::parse(source_url).ok();
        let host = parsed
            .as_ref()
            .and_then(|u| u.host_str())
            .unwrap_or_default();
        if !host.is_empty() {
            for rule in rules
                .iter()
                .filter(|r| r.rule_type == CategoryRuleType::RegexDomain)
            {
                if is_pattern_match(host, &rule.pattern) {
                    return Ok(build_result(rule, default_root_dir));
                }
            }
        }

        // 3. Custom Extension rules
        let ext = Path::new(filename)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_default();

        if !ext.is_empty() {
            for rule in rules
                .iter()
                .filter(|r| r.rule_type == CategoryRuleType::Extension)
            {
                if matches_extension_list(&ext, &rule.pattern) {
                    return Ok(build_result(rule, default_root_dir));
                }
            }

            // 4. Built-in extension groups
            for (category, extensions) in BUILT_IN_GROUPS {
                if extensions.contains(&ext.as_str()) {
                    return Ok(CategorizationResult {
                        category_name: (*category).to_string(),
                        target_directory: self.resolve_category_dir(category, default_root_dir),
                        matched_rule_id: None,
                    });
                }
            }
        }

        Ok(CategorizationResult {
            category_name: "General".to_string(),
            target_directory: self.resolve_category_dir("General", default_root_dir),
            matched_rule_id: None,
        })
    }

    fn resolve_category_dir(&self, category: &str, default_root_dir: &Path) -> String {
        if let Some(s) = &self.settings {
            if s.enable_per_type_default_folders {
                let configured = match category {
                    "Video" => &s.default_video_folder,
                    "Audio" => &s.default_audio_folder,
                    "Documents" => &s.default_documents_folder,
                    "Archives" => &s.default_archives_folder,
                    "Programs" => &s.default_programs_folder,
                    _ => &s.default_other_folder,
                };
                if !configured.trim().is_empty() {
                    return configured.trim().to_string();
                }
            }
        }
        default_root_dir
            .join(category)
            .to_string_lossy()
            .into_owned()
    }
}

fn build_result(rule: &CategoryRule, default_root_dir: &Path) -> CategorizationResult {
    let target = if rule.target_directory.trim().is_empty() {
        default_root_dir
            .join(&rule.category_name)
            .to_string_lossy()
            .into_owned()
    } else {
        rule.target_directory.trim().to_string()
    };
    CategorizationResult {
        category_name: rule.category_name.clone(),
        target_directory: target,
        matched_rule_id: Some(rule.id.clone()),
    }
}

fn matches_extension_list(ext: &str, pattern: &str) -> bool {
    pattern
        .split([',', ';', ' ', '\t'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|token| {
            let cleaned = token.trim_start_matches('*');
            let normalized = if cleaned.starts_with('.') {
                cleaned.to_ascii_lowercase()
            } else {
                format!(".{}", cleaned.to_ascii_lowercase())
            };
            normalized == ext
        })
}

fn looks_like_wildcard_glob(pattern: &str) -> bool {
    (pattern.contains('*') || pattern.contains('?'))
        && !pattern.contains(".*")
        && !pattern.starts_with('^')
        && !pattern.ends_with('$')
        && !pattern.contains('(')
        && !pattern.contains('[')
}

fn is_pattern_match(input: &str, pattern: &str) -> bool {
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return false;
    }

    if looks_like_wildcard_glob(trimmed) {
        return trimmed
            .split([',', ';'])
            .map(str::trim)
            .filter(|g| !g.is_empty())
            .any(|glob| {
                let re_str = format!(
                    "^{}$",
                    regex::escape(glob).replace(r"\*", ".*").replace(r"\?", ".")
                );
                RegexBuilder::new(&re_str)
                    .case_insensitive(true)
                    .size_limit(1 << 18)
                    .build()
                    .map(|re| re.is_match(input))
                    .unwrap_or(false)
            });
    }

    if let Ok(re) = RegexBuilder::new(trimmed)
        .case_insensitive(true)
        .size_limit(1 << 18)
        .build()
    {
        return re.is_match(input);
    }

    // Graceful fallback: treat malformed regex as glob.
    let fallback = regex::escape(trimmed)
        .replace(r"\*", ".*")
        .replace(r"\?", ".");
    RegexBuilder::new(&fallback)
        .case_insensitive(true)
        .size_limit(1 << 18)
        .build()
        .map(|re| re.is_match(input))
        .unwrap_or(false)
}
