use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeKind {
    GitWorktree,
    Folder,
    TaskFolder,
}

impl WorktreeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::GitWorktree => "git_worktree",
            Self::Folder => "folder",
            Self::TaskFolder => "task_folder",
        }
    }

    pub fn from_db(s: &str) -> Option<Self> {
        match s {
            "git_worktree" => Some(Self::GitWorktree),
            "folder" => Some(Self::Folder),
            "task_folder" => Some(Self::TaskFolder),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Copilot,
    Antigravity,
}

impl AgentKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Copilot => "copilot",
            Self::Antigravity => "antigravity",
        }
    }

    pub fn from_db(s: &str) -> Option<Self> {
        match s {
            "copilot" => Some(Self::Copilot),
            "antigravity" => Some(Self::Antigravity),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PermissionMode {
    Ask,
    AcceptEdits,
    Auto,
    FullAccess,
}

impl PermissionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::AcceptEdits => "accept-edits",
            Self::Auto => "auto",
            Self::FullAccess => "full-access",
        }
    }

    pub fn from_db(s: &str) -> Option<Self> {
        match s {
            "ask" => Some(Self::Ask),
            "accept-edits" => Some(Self::AcceptEdits),
            "auto" => Some(Self::Auto),
            "full-access" => Some(Self::FullAccess),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContextUsage {
    pub used_tokens: u64,
    pub context_window: Option<u64>,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub auto_compact_at_tokens: Option<u64>,
    pub cache_ttl_ms: Option<u64>,
}

impl ContextUsage {
    /// Ratio of prompt tokens served from cache (`0.0..=1.0`).
    pub fn cache_hit_ratio(&self) -> f64 {
        let denom = self.cache_read_tokens + self.cache_write_tokens;
        if denom == 0 {
            0.0
        } else {
            self.cache_read_tokens as f64 / denom as f64
        }
    }

    /// Flags a sudden mid-session cache miss / rebuild spike.
    pub fn is_cache_creation_spike(&self, threshold_tokens: u64) -> bool {
        self.cache_write_tokens >= threshold_tokens && self.cache_hit_ratio() < 0.25
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgentSessionRecord {
    pub id: String,
    pub project_id: String,
    pub worktree_id: String,
    pub agent_kind: AgentKind,
    pub native_session_id: Option<String>,
    pub model: Option<String>,
    pub permission_mode: PermissionMode,
    pub context_epoch: i64,
    pub compaction_deadline_at: Option<i64>,
    pub last_usage: Option<ContextUsage>,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
}

fn default_journal_channel() -> crate::OrcaChannel {
    crate::OrcaChannel::Final
}

fn default_journal_recipient() -> crate::OrcaRecipient {
    crate::OrcaRecipient::Human
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEventRecord {
    pub seq: i64,
    pub session_id: String,
    pub epoch: i64,
    pub turn_id: Option<String>,
    pub event_type: String,
    #[serde(default = "default_journal_channel")]
    pub channel: crate::OrcaChannel,
    #[serde(default = "default_journal_recipient")]
    pub recipient: crate::OrcaRecipient,
    #[serde(default)]
    pub droppable_after_final: bool,
    pub payload: serde_json::Value,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewindCheckpointRecord {
    pub id: String,
    pub session_id: String,
    pub worktree_id: String,
    pub turn_id: String,
    pub git_tree_sha: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InsightKind {
    Decision,
    FailureSignature,
    Convention,
    Artifact,
    JudgmentAsset,
}

impl InsightKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::FailureSignature => "failure_signature",
            Self::Convention => "convention",
            Self::Artifact => "artifact",
            Self::JudgmentAsset => "judgment_asset",
        }
    }

    pub fn from_db(s: &str) -> Option<Self> {
        match s {
            "decision" => Some(Self::Decision),
            "failure_signature" => Some(Self::FailureSignature),
            "convention" => Some(Self::Convention),
            "artifact" => Some(Self::Artifact),
            "judgment_asset" => Some(Self::JudgmentAsset),
            _ => None,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpTransport {
    #[default]
    Stdio,
    Http,
    Sse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerConfig {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub transport: McpTransport,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub shared: bool,
    #[serde(default)]
    pub extra_scrub_keys: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorFormatterConfig {
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub include: Vec<String>,
    #[serde(default)]
    pub format_on_save: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectConfig {
    #[serde(default)]
    pub env_vars: BTreeMap<String, String>,
    #[serde(default)]
    pub secret_connectors: BTreeMap<String, String>,
    #[serde(default)]
    pub symlink_paths: Vec<String>,
    #[serde(default)]
    pub instructions_path: Option<String>,
    #[serde(default)]
    pub disabled_skills: Vec<String>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    #[serde(default)]
    pub formatter: Option<EditorFormatterConfig>,
    /// Optional Work Environment isolation tag (e.g. `"corp"`, `"client-a"`).
    /// `None` means personal/untagged (never receives `env:<domain>` memories).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_domain: Option<String>,
}

/// Normalizes a workspace environment domain tag (lowercase ASCII slug, no `"env:"` prefix).
pub fn normalize_workspace_domain(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let stripped = trimmed.strip_prefix("env:").unwrap_or(&trimmed).trim();
    let mut out = String::with_capacity(stripped.len());
    for ch in stripped.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else if ch.is_whitespace() && !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let clean = out.trim_matches(|c| c == '-' || c == '_').to_string();
    if clean.is_empty() { None } else { Some(clean) }
}

impl ProjectConfig {
    pub fn normalized_workspace_domain(&self) -> Option<String> {
        self.workspace_domain
            .as_deref()
            .and_then(normalize_workspace_domain)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub root_path: String,
    pub config: ProjectConfig,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFolderMemberRecord {
    pub name: String,
    pub source_path: String,
    pub relative_path: String,
    pub is_git: bool,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeRecord {
    pub id: String,
    pub project_id: String,
    pub kind: WorktreeKind,
    pub path: String,
    pub branch: Option<String>,
    pub members: Vec<TaskFolderMemberRecord>,
    pub archived_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtySessionInfo {
    pub id: String,
    pub worktree_id: Option<String>,
    pub cwd: String,
    pub shell: String,
    pub cols: u16,
    pub rows: u16,
    pub exited: bool,
    pub exit_code: Option<u32>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtySnapshot {
    pub id: String,
    pub cols: u16,
    pub rows: u16,
    pub screen_text: String,
    pub raw_ansi_bytes: usize,
    pub exited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonHealth {
    pub status: String,
    pub version: String,
    pub pid: u32,
    pub endpoint: String,
    pub active_ptys: usize,
    pub core_db_paused: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_domain_normalization_and_backward_compat() {
        assert_eq!(normalize_workspace_domain(" Corp "), Some("corp".into()));
        assert_eq!(normalize_workspace_domain("env:Client-A"), Some("client-a".into()));
        assert_eq!(normalize_workspace_domain("   "), None);
        assert_eq!(normalize_workspace_domain("env:"), None);
        assert_eq!(normalize_workspace_domain("Client B!"), Some("client-b".into()));

        let parsed: ProjectConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed.workspace_domain, None);
        assert_eq!(parsed.normalized_workspace_domain(), None);

        let with_domain = ProjectConfig {
            workspace_domain: Some("env:Corp".into()),
            ..ProjectConfig::default()
        };
        assert_eq!(with_domain.normalized_workspace_domain(), Some("corp".into()));
    }
}
