pub mod formatter;
pub mod fs_ops;
pub mod git_diff;
pub mod git_ops;
pub mod hooks;
pub mod hooks_runner;
pub mod materializer;
pub mod watcher;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum WorkspaceError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("git command failed: {0}")]
    Git(String),
    #[error("path containment violation: {0}")]
    Containment(String),
    #[error("file conflict: {0}")]
    Conflict(String),
    #[error("formatter error: {0}")]
    Formatter(String),
    #[error("copy byte budget exceeded ({used} > {limit} bytes)")]
    CopyBudgetExceeded { used: u64, limit: u64 },
    #[error("yaml parse error: {0}")]
    Yaml(#[from] serde_yaml::Error),
    #[error("invalid archive target: {0}")]
    InvalidArchiveTarget(String),
    #[error("untrusted hook: {0}")]
    UntrustedHook(String),
    #[error("hook not found: {0}")]
    HookNotFound(String),
}

pub type WorkspaceResult<T> = Result<T, WorkspaceError>;
