use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::enums::{CategoryRuleType, PostCompletionAction};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadLogEntry {
    pub id: i64,
    pub download_id: String,
    pub timestamp: DateTime<Utc>,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadQueue {
    pub id: String,
    pub name: String,
    pub max_concurrent: i32,
    pub schedule_enabled: bool,
    pub start_time: Option<String>,
    pub stop_time: Option<String>,
    pub days_mask: i32,
    pub post_action: PostCompletionAction,
    pub is_default: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategoryRule {
    pub id: String,
    pub category_name: String,
    pub target_directory: String,
    pub priority: i32,
    pub rule_type: CategoryRuleType,
    pub pattern: String,
    pub is_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ByteRange {
    pub start_offset: i64,
    pub end_offset: i64,
}

impl ByteRange {
    pub const fn new(start_offset: i64, end_offset: i64) -> Self {
        Self {
            start_offset,
            end_offset,
        }
    }

    pub const fn length(self) -> i64 {
        if self.end_offset >= self.start_offset {
            (self.end_offset - self.start_offset) + 1
        } else {
            0
        }
    }
}
