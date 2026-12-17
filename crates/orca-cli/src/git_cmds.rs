use clap::Subcommand;
use serde_json::{json, Value};

#[derive(Debug, Subcommand)]
pub enum GitAction {
    Status {
        #[arg(long)]
        worktree_id: String,
    },
    Diff {
        #[arg(long)]
        worktree_id: String,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        staged: bool,
        #[arg(long)]
        context_lines: Option<u32>,
    },
    BranchDiff {
        #[arg(long)]
        worktree_id: String,
        #[arg(long)]
        base_ref: Option<String>,
        #[arg(long)]
        path: Option<String>,
        #[arg(long)]
        context_lines: Option<u32>,
    },
    Stage {
        #[arg(long)]
        worktree_id: String,
        #[arg(long)]
        paths: Vec<String>,
        #[arg(long)]
        all: bool,
    },
    Unstage {
        #[arg(long)]
        worktree_id: String,
        #[arg(long)]
        paths: Vec<String>,
        #[arg(long)]
        all: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum HooksAction {
    Status {
        #[arg(long)]
        worktree_id: String,
    },
    Trust {
        #[arg(long)]
        project_id: String,
        #[arg(long)]
        trust_sha256: Option<String>,
        #[arg(long)]
        revoke: bool,
    },
    Run {
        #[arg(long)]
        worktree_id: String,
        #[arg(long)]
        hook: String,
        #[arg(long)]
        timeout_ms: Option<u64>,
    },
}

#[derive(Debug, Subcommand)]
pub enum DiffCommentAction {
    Create {
        #[arg(long)]
        worktree_id: String,
        #[arg(long)]
        file_path: String,
        #[arg(long, default_value = "new")]
        side: String,
        #[arg(long)]
        line_number: i64,
        #[arg(long)]
        end_line_number: Option<i64>,
        #[arg(long)]
        body: String,
        #[arg(long, default_value = "user")]
        author: String,
        #[arg(long)]
        session_id: Option<String>,
    },
    List {
        #[arg(long)]
        worktree_id: String,
        #[arg(long)]
        file_path: Option<String>,
    },
    Resolve {
        #[arg(long)]
        id: String,
        #[arg(long)]
        reopen: bool,
    },
    Delete {
        #[arg(long)]
        id: String,
    },
}

pub fn git_action_to_rpc(action: GitAction) -> (&'static str, Value) {
    match action {
        GitAction::Status { worktree_id } => ("git.status", json!({ "worktree_id": worktree_id })),
        GitAction::Diff {
            worktree_id,
            path,
            staged,
            context_lines,
        } => (
            "git.diff",
            json!({
                "worktree_id": worktree_id,
                "path": path,
                "staged": staged,
                "context_lines": context_lines,
            }),
        ),
        GitAction::BranchDiff {
            worktree_id,
            base_ref,
            path,
            context_lines,
        } => (
            "git.branch_diff",
            json!({
                "worktree_id": worktree_id,
                "base_ref": base_ref,
                "path": path,
                "context_lines": context_lines,
            }),
        ),
        GitAction::Stage {
            worktree_id,
            paths,
            all,
        } => (
            "git.stage",
            json!({
                "worktree_id": worktree_id,
                "paths": paths,
                "all": all,
            }),
        ),
        GitAction::Unstage {
            worktree_id,
            paths,
            all,
        } => (
            "git.unstage",
            json!({
                "worktree_id": worktree_id,
                "paths": paths,
                "all": all,
            }),
        ),
    }
}

pub fn hooks_action_to_rpc(action: HooksAction) -> (&'static str, Value) {
    match action {
        HooksAction::Status { worktree_id } => {
            ("hooks.status", json!({ "worktree_id": worktree_id }))
        }
        HooksAction::Trust {
            project_id,
            trust_sha256,
            revoke,
        } => (
            "hooks.trust",
            json!({
                "project_id": project_id,
                "trust_sha256": trust_sha256,
                "trusted": !revoke,
            }),
        ),
        HooksAction::Run {
            worktree_id,
            hook,
            timeout_ms,
        } => (
            "hooks.run",
            json!({
                "worktree_id": worktree_id,
                "hook": hook,
                "timeout_ms": timeout_ms,
            }),
        ),
    }
}

pub fn diff_comment_action_to_rpc(action: DiffCommentAction) -> (&'static str, Value) {
    match action {
        DiffCommentAction::Create {
            worktree_id,
            file_path,
            side,
            line_number,
            end_line_number,
            body,
            author,
            session_id,
        } => (
            "diff_comment.create",
            json!({
                "worktree_id": worktree_id,
                "file_path": file_path,
                "side": side,
                "line_number": line_number,
                "end_line_number": end_line_number,
                "body": body,
                "author": author,
                "session_id": session_id,
            }),
        ),
        DiffCommentAction::List {
            worktree_id,
            file_path,
        } => (
            "diff_comment.list",
            json!({
                "worktree_id": worktree_id,
                "file_path": file_path,
            }),
        ),
        DiffCommentAction::Resolve { id, reopen } => (
            "diff_comment.resolve",
            json!({ "id": id, "resolved": !reopen }),
        ),
        DiffCommentAction::Delete { id } => ("diff_comment.delete", json!({ "id": id })),
    }
}
