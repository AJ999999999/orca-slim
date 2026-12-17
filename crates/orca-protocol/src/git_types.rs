use serde::{Deserialize, Serialize};

/// Status of a single file reported by `git status --porcelain=v2 -z`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitFileStatus {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub orig_path: Option<String>,
    /// Index (staged) status code: `M`, `A`, `D`, `R`, `C`, `T`, `U`, `?`, or `.`.
    pub index_status: String,
    /// Worktree (unstaged) status code: `M`, `A`, `D`, `R`, `C`, `T`, `U`, `?`, or `.`.
    pub worktree_status: String,
}

/// Structured git status report for a worktree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitStatusReport {
    pub worktree_id: String,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub staged: Vec<GitFileStatus>,
    pub unstaged: Vec<GitFileStatus>,
    pub untracked: Vec<String>,
    pub conflicted: Vec<GitFileStatus>,
}

/// Summary of a single file in a unified git diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiffFile {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    pub additions: u32,
    pub deletions: u32,
    pub is_binary: bool,
}

/// Unified diff result (capped at 2 MiB to protect RPC transport).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitDiffResult {
    pub files: Vec<GitDiffFile>,
    pub raw_unified: String,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_base_sha: Option<String>,
}

/// Result of inspecting `orca.yaml` and checking its SHA-256 trust approval.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookTrustStatus {
    pub found: bool,
    pub trust_sha256: Option<String>,
    pub trusted: bool,
    pub scripts: serde_json::Value,
    pub worktree: serde_json::Value,
}

/// Result of executing a trusted `orca.yaml` lifecycle hook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookRunResult {
    pub hook: String,
    pub trust_sha256: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub timed_out: bool,
    pub duration_ms: u64,
}

/// Persistent inline diff comment attached to a worktree file/line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffCommentRecord {
    pub id: String,
    pub worktree_id: String,
    pub file_path: String,
    /// `"old"` or `"new"`.
    pub side: String,
    pub line_number: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line_number: Option<i64>,
    pub body: String,
    pub author: String,
    pub resolved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Input member specification for `worktree.create_task_folder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskFolderMemberInput {
    pub name: String,
    pub source_path: String,
    pub relative_path: String,
    pub is_git: bool,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_ref: Option<String>,
    #[serde(default)]
    pub symlink_paths: Vec<String>,
    #[serde(default)]
    pub shared_directories: Vec<String>,
    #[serde(default)]
    pub include_copies: Vec<String>,
    #[serde(default)]
    pub copy_budget_bytes: u64,
}
