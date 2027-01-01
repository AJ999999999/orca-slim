use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MindNodeRole {
    Root,
    Explore,
    Decision,
    Implement,
}

impl MindNodeRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Explore => "explore",
            Self::Decision => "decision",
            Self::Implement => "implement",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "root" => Self::Root,
            "decision" => Self::Decision,
            "implement" => Self::Implement,
            _ => Self::Explore,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MindNodeStatus {
    Todo,
    Queued,
    Running,
    Waiting,
    Decided,
    Rejected,
}

impl MindNodeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Decided => "decided",
            Self::Rejected => "rejected",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "queued" => Self::Queued,
            "running" => Self::Running,
            "waiting" => Self::Waiting,
            "decided" => Self::Decided,
            "rejected" => Self::Rejected,
            _ => Self::Todo,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Decided | Self::Rejected)
    }

    pub fn is_open(self) -> bool {
        !self.is_terminal()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MindTreeRecord {
    pub id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<String>,
    pub title: String,
    pub root_node_id: String,
    #[serde(default)]
    pub main_plan_md: String,
    #[serde(default)]
    pub main_plan_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_session_id: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MindNodeRecord {
    pub id: String,
    pub tree_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub sort_order: i64,
    pub role: String,
    pub status: String,
    pub title: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<String>,
    pub difficulty: String,
    #[serde(default)]
    pub conclusion: String,
    #[serde(default)]
    pub conclusion_edited_by_user: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_auto_conclusion: Option<String>,
    #[serde(default)]
    pub reject_reason: String,
    #[serde(default)]
    pub ref_node_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_id: Option<String>,
    #[serde(default)]
    pub dispatch_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MindTreeSnapshot {
    pub tree: MindTreeRecord,
    pub nodes: Vec<MindNodeRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MindTreeUpdatedNotification {
    pub tree_id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    pub reason: String,
    pub timestamp: i64,
}
