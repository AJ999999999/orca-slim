use crate::dispatch::DaemonState;
use crate::watchers::{publish_git_changed_for_worktree, publish_git_changed_from_report};
use chrono::Utc;
use orca_acp::RewindCheckpointService;
use orca_context::{build_sealed_child_env, ChildEnvRole, SealedEnvRequest};
use orca_protocol::{
    DiffCommentRecord, HookTrustStatus, ProjectConfig, TaskFolderMemberInput, WorktreeKind,
    WorktreeRecord,
};
use orca_workspace::git_diff::{
    git_apply_hunk, git_blame, git_branch_diff, git_diff, git_list_refs, git_show_file_at_ref,
    git_stage, git_status, git_unstage, HunkApplyMode,
};
use orca_workspace::git_ops::{delete_branch_force, remove_worktree};
use orca_workspace::hooks::load_orca_yaml;
use orca_workspace::hooks_runner::{run_trusted_hook, HookRunOptions};
use orca_workspace::materializer::{
    materialize_task_folder, MaterializeSpec, TaskFolderMemberSpec,
};
use orca_workspace::WorkspaceError;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

fn req_str(params: &Value, key: &str) -> Result<String, (i32, String)> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| (-32602, format!("missing required string parameter '{key}'")))
}

fn req_i64(params: &Value, key: &str) -> Result<i64, (i32, String)> {
    params
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| (-32602, format!("missing required integer parameter '{key}'")))
}

fn internal(e: impl std::fmt::Display) -> (i32, String) {
    (-32000, e.to_string())
}

fn map_workspace_err(e: WorkspaceError) -> (i32, String) {
    match e {
        WorkspaceError::UntrustedHook(msg) => (-32003, msg),
        WorkspaceError::Containment(msg) => (-32602, msg),
        WorkspaceError::HookNotFound(msg) => (-32004, msg),
        WorkspaceError::Conflict(msg) => (-32009, msg),
        WorkspaceError::Formatter(msg) => (-32010, msg),
        other => (-32000, other.to_string()),
    }
}

fn get_worktree_record(
    state: &DaemonState,
    worktree_id: &str,
) -> Result<WorktreeRecord, (i32, String)> {
    state
        .core_db
        .get_worktree(worktree_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("worktree not found: {worktree_id}")))
}

fn parse_string_array(params: &Value, key: &str) -> Vec<String> {
    params
        .get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

pub async fn try_handle(
    state: &Arc<DaemonState>,
    method: &str,
    params: Value,
) -> Option<Result<Value, (i32, String)>> {
    let res = match method {
        "git.status" => handle_git_status(state, params).await,
        "git.diff" => handle_git_diff(state, params).await,
        "git.branch_diff" => handle_git_branch_diff(state, params).await,
        "git.stage" => handle_git_stage(state, params).await,
        "git.unstage" => handle_git_unstage(state, params).await,
        "git.stage_hunk" => handle_git_apply_hunk(state, params, HunkApplyMode::Stage).await,
        "git.unstage_hunk" => handle_git_apply_hunk(state, params, HunkApplyMode::Unstage).await,
        "git.revert_hunk" => handle_git_apply_hunk(state, params, HunkApplyMode::Revert).await,
        "git.list_refs" => handle_git_list_refs(state, params).await,
        "git.blame" => handle_git_blame(state, params).await,
        "git.file_at_ref" => handle_git_file_at_ref(state, params).await,
        "hooks.status" | "hooks.inspect" => handle_hooks_status(state, params).await,
        "hooks.trust" => handle_hooks_trust(state, params).await,
        "hooks.run" => handle_hooks_run(state, params).await,
        "worktree.create_task_folder" => handle_create_task_folder(state, params).await,
        "session.rewind_restore" => handle_rewind_restore(state, params).await,
        "project.update_config" => handle_project_update_config(state, params).await,
        "diff_comment.create" => handle_diff_comment_create(state, params).await,
        "diff_comment.list" => handle_diff_comment_list(state, params).await,
        "diff_comment.resolve" => handle_diff_comment_resolve(state, params).await,
        "diff_comment.delete" => handle_diff_comment_delete(state, params).await,
        _ => return None,
    };
    Some(res)
}

async fn handle_git_status(state: &Arc<DaemonState>, params: Value) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let wt = get_worktree_record(state, &worktree_id)?;
    let wt_path = PathBuf::from(&wt.path);
    let wt_id = wt.id.clone();
    let report = tokio::task::spawn_blocking(move || git_status(&wt_id, &wt_path))
        .await
        .map_err(internal)?
        .map_err(map_workspace_err)?;
    serde_json::to_value(report).map_err(internal)
}

async fn handle_git_diff(state: &Arc<DaemonState>, params: Value) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let path = params
        .get("path")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let staged = params
        .get("staged")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let context_lines = params
        .get("context_lines")
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    let wt = get_worktree_record(state, &worktree_id)?;
    let wt_path = PathBuf::from(&wt.path);

    let diff = tokio::task::spawn_blocking(move || {
        git_diff(&wt_path, path.as_deref(), staged, context_lines)
    })
    .await
    .map_err(internal)?
    .map_err(map_workspace_err)?;
    serde_json::to_value(diff).map_err(internal)
}

async fn handle_git_branch_diff(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let base_ref = params
        .get("base_ref")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let path = params
        .get("path")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let context_lines = params
        .get("context_lines")
        .and_then(Value::as_u64)
        .map(|n| n as u32);
    let wt = get_worktree_record(state, &worktree_id)?;
    let wt_path = PathBuf::from(&wt.path);

    let diff = tokio::task::spawn_blocking(move || {
        git_branch_diff(&wt_path, base_ref.as_deref(), path.as_deref(), context_lines)
    })
    .await
    .map_err(internal)?
    .map_err(map_workspace_err)?;
    serde_json::to_value(diff).map_err(internal)
}

async fn handle_git_stage(state: &Arc<DaemonState>, params: Value) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let paths = parse_string_array(&params, "paths");
    let all = params.get("all").and_then(Value::as_bool).unwrap_or(false);
    let wt = get_worktree_record(state, &worktree_id)?;
    let wt_path = PathBuf::from(&wt.path);
    let wt_id = wt.id.clone();

    let report = tokio::task::spawn_blocking(move || git_stage(&wt_id, &wt_path, &paths, all))
        .await
        .map_err(internal)?
        .map_err(map_workspace_err)?;
    publish_git_changed_from_report(&state.event_bus, &wt.path, &report);
    serde_json::to_value(report).map_err(internal)
}

async fn handle_git_unstage(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let paths = parse_string_array(&params, "paths");
    let all = params.get("all").and_then(Value::as_bool).unwrap_or(false);
    let wt = get_worktree_record(state, &worktree_id)?;
    let wt_path = PathBuf::from(&wt.path);
    let wt_id = wt.id.clone();

    let report = tokio::task::spawn_blocking(move || git_unstage(&wt_id, &wt_path, &paths, all))
        .await
        .map_err(internal)?
        .map_err(map_workspace_err)?;
    publish_git_changed_from_report(&state.event_bus, &wt.path, &report);
    serde_json::to_value(report).map_err(internal)
}

async fn handle_git_apply_hunk(
    state: &Arc<DaemonState>,
    params: Value,
    mode: HunkApplyMode,
) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let patch = req_str(&params, "patch")?;
    let wt = get_worktree_record(state, &worktree_id)?;
    let wt_path = PathBuf::from(&wt.path);
    let wt_id = wt.id.clone();

    let report = tokio::task::spawn_blocking(move || git_apply_hunk(&wt_id, &wt_path, &patch, mode))
        .await
        .map_err(internal)?
        .map_err(map_workspace_err)?;
    publish_git_changed_from_report(&state.event_bus, &wt.path, &report);
    serde_json::to_value(report).map_err(internal)
}

async fn handle_git_list_refs(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let wt = get_worktree_record(state, &worktree_id)?;
    let wt_path = PathBuf::from(&wt.path);
    let refs = tokio::task::spawn_blocking(move || git_list_refs(&wt_path))
        .await
        .map_err(internal)?
        .map_err(map_workspace_err)?;
    serde_json::to_value(refs).map_err(internal)
}

async fn handle_git_blame(state: &Arc<DaemonState>, params: Value) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let rel_path = req_str(&params, "path")?;
    let wt = get_worktree_record(state, &worktree_id)?;
    let wt_path = PathBuf::from(&wt.path);
    let lines = tokio::task::spawn_blocking(move || git_blame(&wt_path, &rel_path))
        .await
        .map_err(internal)?
        .map_err(map_workspace_err)?;
    serde_json::to_value(lines).map_err(internal)
}

async fn handle_git_file_at_ref(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let git_ref = params
        .get("git_ref")
        .and_then(Value::as_str)
        .unwrap_or("HEAD")
        .to_string();
    let rel_path = req_str(&params, "path")?;
    let wt = get_worktree_record(state, &worktree_id)?;
    let wt_path = PathBuf::from(&wt.path);
    let content =
        tokio::task::spawn_blocking(move || git_show_file_at_ref(&wt_path, &git_ref, &rel_path))
            .await
            .map_err(internal)?
            .map_err(map_workspace_err)?;
    Ok(json!({ "path": params.get("path"), "content": content }))
}

async fn handle_hooks_status(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let wt = get_worktree_record(state, &worktree_id)?;
    let project = state
        .core_db
        .get_project(&wt.project_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("project not found: {}", wt.project_id)))?;

    let wt_path = PathBuf::from(&wt.path);
    let repo_root = PathBuf::from(&project.root_path);
    let loaded = tokio::task::spawn_blocking(move || load_orca_yaml(&wt_path, Some(&repo_root)))
        .await
        .map_err(internal)?
        .map_err(map_workspace_err)?;

    let trusted_hash = state
        .core_db
        .get_trusted_hook_hash(&project.id)
        .map_err(internal)?;

    let status = match loaded {
        Some(yaml) => {
            let trusted = trusted_hash.as_deref() == Some(yaml.trust_sha256.as_str());
            HookTrustStatus {
                found: true,
                trust_sha256: Some(yaml.trust_sha256),
                trusted,
                scripts: serde_json::to_value(&yaml.config.scripts).unwrap_or(json!({})),
                worktree: serde_json::to_value(&yaml.config.worktree).unwrap_or(json!({})),
            }
        }
        None => HookTrustStatus {
            found: false,
            trust_sha256: None,
            trusted: false,
            scripts: json!({}),
            worktree: json!({}),
        },
    };
    serde_json::to_value(status).map_err(internal)
}

async fn handle_hooks_trust(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let project_id = req_str(&params, "project_id")?;
    let trusted = params
        .get("trusted")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let trust_sha256 = if trusted {
        Some(req_str(&params, "trust_sha256")?)
    } else {
        None
    };

    state
        .core_db
        .set_trusted_hook_hash(&project_id, trust_sha256.as_deref())
        .map_err(internal)?;

    Ok(json!({
        "project_id": project_id,
        "trusted": trusted,
        "trust_sha256": trust_sha256,
    }))
}

async fn handle_hooks_run(state: &Arc<DaemonState>, params: Value) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let hook_name = req_str(&params, "hook")?;
    let timeout_ms = params.get("timeout_ms").and_then(Value::as_u64);

    let wt = get_worktree_record(state, &worktree_id)?;
    let project = state
        .core_db
        .get_project(&wt.project_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("project not found: {}", wt.project_id)))?;
    let trusted_sha256 = state
        .core_db
        .get_trusted_hook_hash(&project.id)
        .map_err(internal)?;

    let base_env: BTreeMap<String, String> = std::env::vars().collect();
    let sealed_env = build_sealed_child_env(&SealedEnvRequest {
        base_env,
        project_env: project.config.env_vars.clone(),
        extra_scrub_keys: Vec::new(),
        session_id: None,
        bot_role: None,
        role: ChildEnvRole::SharedToolServer,
        case_insensitive_keys: cfg!(windows),
    });

    let opts = HookRunOptions {
        repo_root: PathBuf::from(&project.root_path),
        worktree_path: PathBuf::from(&wt.path),
        worktree_id: wt.id.clone(),
        hook_name,
        trusted_sha256,
        extra_env: sealed_env,
        timeout_ms,
    };

    let res = tokio::task::spawn_blocking(move || run_trusted_hook(&opts))
        .await
        .map_err(internal)?
        .map_err(map_workspace_err)?;
    serde_json::to_value(res).map_err(internal)
}

async fn handle_create_task_folder(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let project_id = req_str(&params, "project_id")?;
    let name = req_str(&params, "name")?;
    let task_root = PathBuf::from(req_str(&params, "task_root")?);
    let members_val = params
        .get("members")
        .cloned()
        .ok_or_else(|| (-32602, "missing required parameter 'members'".into()))?;
    let member_inputs: Vec<TaskFolderMemberInput> =
        serde_json::from_value(members_val).map_err(|e| (-32602, format!("invalid members: {e}")))?;

    let _project = state
        .core_db
        .get_project(&project_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("project not found: {project_id}")))?;

    let specs: Vec<TaskFolderMemberSpec> = member_inputs
        .into_iter()
        .map(|m| TaskFolderMemberSpec {
            name: m.name,
            source_path: PathBuf::from(m.source_path),
            relative_path: m.relative_path,
            is_git: m.is_git,
            branch: m.branch,
            base_ref: m.base_ref,
            materialize: MaterializeSpec {
                symlink_paths: m.symlink_paths,
                shared_directories: m.shared_directories,
                include_copies: m.include_copies,
                copy_budget_bytes: m.copy_budget_bytes,
            },
        })
        .collect();

    let task_root_clone = task_root.clone();
    let specs_clone = specs.clone();
    let created_members =
        tokio::task::spawn_blocking(move || materialize_task_folder(&task_root_clone, &specs_clone))
            .await
            .map_err(internal)?
            .map_err(map_workspace_err)?;

    let wt = WorktreeRecord {
        id: format!("{}::{}", project_id, task_root.to_string_lossy()),
        project_id,
        kind: WorktreeKind::TaskFolder,
        path: task_root.to_string_lossy().into_owned(),
        branch: Some(name),
        members: created_members.clone(),
        archived_at: None,
        created_at: Utc::now().timestamp_millis(),
    };

    if let Err(e) = state.core_db.upsert_worktree(&wt) {
        // Rollback materialized git worktrees & folder if DB persistence fails.
        for m in &created_members {
            if m.is_git {
                let src = PathBuf::from(&m.source_path);
                let target = task_root.join(&m.relative_path);
                let _ = remove_worktree(&src, &target, true);
                if let Some(br) = &m.branch {
                    let _ = delete_branch_force(&src, br);
                }
            }
        }
        let _ = std::fs::remove_dir_all(&task_root);
        return Err(internal(e));
    }

    serde_json::to_value(wt).map_err(internal)
}

async fn handle_rewind_restore(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let checkpoint_id = req_str(&params, "checkpoint_id")?;
    let create_safety_backup = params
        .get("create_safety_backup")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let clean_untracked = params
        .get("clean_untracked")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let checkpoint = state
        .core_db
        .get_rewind_checkpoint(&checkpoint_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("rewind checkpoint not found: {checkpoint_id}")))?;

    let wt = get_worktree_record(state, &checkpoint.worktree_id)?;
    let wt_id = wt.id.clone();
    let wt_path = PathBuf::from(&wt.path);
    let wt_path_for_status = wt_path.clone();
    let state_clone = Arc::clone(state);

    let res = tokio::task::spawn_blocking(move || {
        RewindCheckpointService::restore(
            &state_clone.core_db,
            &checkpoint,
            &wt_path,
            create_safety_backup,
            clean_untracked,
        )
    })
    .await
    .map_err(internal)?
    .map_err(internal)?;

    let ev_bus = state.event_bus.clone();
    let _ = tokio::task::spawn_blocking(move || {
        publish_git_changed_for_worktree(&ev_bus, &wt_id, &wt_path_for_status);
    })
    .await;

    serde_json::to_value(res).map_err(internal)
}

async fn handle_project_update_config(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let project_id = req_str(&params, "project_id")?;
    let config_val = params
        .get("config")
        .cloned()
        .ok_or_else(|| (-32602, "missing required parameter 'config'".into()))?;
    let config: ProjectConfig =
        serde_json::from_value(config_val).map_err(|e| (-32602, format!("invalid config: {e}")))?;

    let updated = state
        .core_db
        .update_project_config(&project_id, &config)
        .map_err(internal)?;
    if !updated {
        return Err((-32004, format!("project not found: {project_id}")));
    }

    let proj = state
        .core_db
        .get_project(&project_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("project not found: {project_id}")))?;
    serde_json::to_value(proj).map_err(internal)
}

async fn handle_diff_comment_create(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let file_path = req_str(&params, "file_path")?;
    let side = req_str(&params, "side")?;
    if side != "old" && side != "new" {
        return Err((-32602, "side must be 'old' or 'new'".into()));
    }
    let line_number = req_i64(&params, "line_number")?;
    let end_line_number = params.get("end_line_number").and_then(Value::as_i64);
    let body = req_str(&params, "body")?;
    let author = params
        .get("author")
        .and_then(Value::as_str)
        .unwrap_or("user")
        .to_string();
    let session_id = params
        .get("session_id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);

    let now = Utc::now().timestamp_millis();
    let record = DiffCommentRecord {
        id: Uuid::new_v4().to_string(),
        worktree_id,
        file_path,
        side,
        line_number,
        end_line_number,
        body,
        author,
        resolved: false,
        session_id,
        created_at: now,
        updated_at: now,
    };

    state
        .core_db
        .create_diff_comment(&record)
        .map_err(internal)?;
    serde_json::to_value(record).map_err(internal)
}

async fn handle_diff_comment_list(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let file_path = params.get("file_path").and_then(Value::as_str);
    let comments = state
        .core_db
        .list_diff_comments(&worktree_id, file_path)
        .map_err(internal)?;
    serde_json::to_value(comments).map_err(internal)
}

async fn handle_diff_comment_resolve(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(&params, "id")?;
    let resolved = params
        .get("resolved")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let updated = state
        .core_db
        .resolve_diff_comment(&id, resolved)
        .map_err(internal)?;
    Ok(json!({ "id": id, "resolved": resolved, "updated": updated }))
}

async fn handle_diff_comment_delete(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(&params, "id")?;
    let deleted = state.core_db.delete_diff_comment(&id).map_err(internal)?;
    Ok(json!({ "id": id, "deleted": deleted }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use crate::watchers::WorktreeWatcherRegistry;
    use orca_acp::{CompactionConfig, IdleCompactionController};
    use orca_mcp::SharedMcpHost;
    use orca_protocol::{
        AgentKind, AgentSessionRecord, DaemonNotification, PermissionMode, ProjectRecord,
    };
    use orca_pty::PtyHost;
    use orca_storage::{CoreDb, IndexDb};
    use orca_workspace::git_ops::run_git;
    use std::collections::HashMap;
    use std::fs;
    use tempfile::tempdir;
    use tokio::sync::{Mutex, Notify};

    #[tokio::test]
    async fn stage_unstage_and_rewind_restore_emit_git_changed_immediately() {
        let dir = tempdir().unwrap();
        let repo = dir.path();
        run_git(repo, &["init", "-b", "main"]).unwrap();
        run_git(repo, &["config", "user.email", "test@orca.local"]).unwrap();
        run_git(repo, &["config", "user.name", "Orca Test"]).unwrap();
        fs::write(repo.join("app.txt"), "v1\n").unwrap();
        run_git(repo, &["add", "app.txt"]).unwrap();
        run_git(repo, &["commit", "-m", "init"]).unwrap();

        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        core_db
            .upsert_project(&ProjectRecord {
                id: "p1".into(),
                name: "demo".into(),
                root_path: repo.to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: 1,
            })
            .unwrap();
        core_db
            .upsert_worktree(&WorktreeRecord {
                id: "wt1".into(),
                project_id: "p1".into(),
                kind: WorktreeKind::GitWorktree,
                path: repo.to_string_lossy().into_owned(),
                branch: Some("main".into()),
                members: vec![],
                archived_at: None,
                created_at: 1,
            })
            .unwrap();
        core_db
            .upsert_agent_session(&AgentSessionRecord {
                id: "s1".into(),
                project_id: "p1".into(),
                worktree_id: "wt1".into(),
                agent_kind: AgentKind::Copilot,
                native_session_id: None,
                model: None,
                permission_mode: PermissionMode::Auto,
                context_epoch: 1,
                compaction_deadline_at: None,
                last_usage: None,
                status: "live".into(),
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();

        let cp = RewindCheckpointService::capture(&core_db, "s1", "wt1", repo, "turn-1").unwrap();

        let state = Arc::new(DaemonState {
            endpoint: "test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(dir.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(CompactionConfig::default())),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(orca_workspace::fs_ops::SelfWriteRegistry::new()),
            ledger_dir: crate::ledger::resolve_ledger_dir(),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [
                Arc::new(tokio::sync::Semaphore::new(2)),
                Arc::new(tokio::sync::Semaphore::new(2)),
            ],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(orca_acp::WarmAcpPool::default()),
            v2: {
                let v2_dir = std::env::temp_dir().join(format!("orca-v2-test-{}", uuid::Uuid::new_v4().simple()));
                Arc::new(crate::v2_rpc::V2Runtime::init(&v2_dir, &v2_dir, &v2_dir.join("ledger")).unwrap())
            },
            shutdown: Arc::new(Notify::new()),
        });

        let mut rx = state.event_bus.subscribe();

        // 1. Mutate + git.stage -> immediate git.changed
        fs::write(repo.join("app.txt"), "v2\n").unwrap();
        handle_git_stage(
            &state,
            json!({ "worktree_id": "wt1", "paths": ["app.txt"] }),
        )
        .await
        .unwrap();
        match rx.try_recv().unwrap() {
            DaemonNotification::GitChanged(gc) => {
                assert_eq!(gc.worktree_id, "wt1");
                assert_eq!(gc.dirty_count, 1);
            }
            other => panic!("expected GitChanged after stage, got {other:?}"),
        }

        // 2. git.unstage -> immediate git.changed
        handle_git_unstage(
            &state,
            json!({ "worktree_id": "wt1", "paths": ["app.txt"] }),
        )
        .await
        .unwrap();
        match rx.try_recv().unwrap() {
            DaemonNotification::GitChanged(gc) => {
                assert_eq!(gc.worktree_id, "wt1");
                assert_eq!(gc.dirty_count, 1);
            }
            other => panic!("expected GitChanged after unstage, got {other:?}"),
        }

        // 3. session.rewind_restore -> immediate git.changed with dirty_count == 0
        handle_rewind_restore(&state, json!({ "checkpoint_id": cp.id }))
            .await
            .unwrap();
        match rx.try_recv().unwrap() {
            DaemonNotification::GitChanged(gc) => {
                assert_eq!(gc.worktree_id, "wt1");
                assert_eq!(gc.dirty_count, 0);
            }
            other => panic!("expected GitChanged after rewind_restore, got {other:?}"),
        }
    }
}
