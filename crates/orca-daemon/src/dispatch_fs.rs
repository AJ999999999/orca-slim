use crate::dispatch::DaemonState;
use crate::watchers::publish_git_changed_for_worktree;
use orca_protocol::FormatResult;
use orca_workspace::formatter::format_editor_text;
use orca_workspace::fs_ops::{
    list_contained_dir, read_contained_file, stat_contained_file, write_contained_file_atomic,
    DEFAULT_MAX_EDIT_FILE_BYTES,
};
use orca_workspace::WorkspaceError;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;

fn req_str(params: &Value, key: &str) -> Result<String, (i32, String)> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| (-32602, format!("missing required string parameter '{key}'")))
}

fn internal(e: impl std::fmt::Display) -> (i32, String) {
    (-32000, e.to_string())
}

fn map_ws_err(e: WorkspaceError) -> (i32, String) {
    match e {
        WorkspaceError::Containment(msg) => (-32602, msg),
        WorkspaceError::Conflict(msg) => (-32009, msg),
        WorkspaceError::Formatter(msg) => (-32010, msg),
        WorkspaceError::UntrustedHook(msg) => (-32003, msg),
        WorkspaceError::HookNotFound(msg) => (-32004, msg),
        other => (-32000, other.to_string()),
    }
}

pub async fn try_handle_fs(
    state: &Arc<DaemonState>,
    method: &str,
    params: Value,
) -> Option<Result<Value, (i32, String)>> {
    let res = match method {
        "fs.read" => handle_fs_read(state, params).await,
        "fs.stat" => handle_fs_stat(state, params).await,
        "fs.write" => handle_fs_write(state, params).await,
        "fs.list" => handle_fs_list(state, params).await,
        "editor.format" => handle_editor_format(state, params).await,
        _ => return None,
    };
    Some(res)
}

fn get_wt_and_project(
    state: &DaemonState,
    worktree_id: &str,
) -> Result<(PathBuf, String), (i32, String)> {
    let wt = state
        .core_db
        .get_worktree(worktree_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("worktree not found: {worktree_id}")))?;
    Ok((PathBuf::from(wt.path), wt.project_id))
}

async fn handle_fs_read(state: &Arc<DaemonState>, params: Value) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let rel_path = req_str(&params, "path")?;
    let max_bytes = params
        .get("max_bytes")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).min(DEFAULT_MAX_EDIT_FILE_BYTES))
        .unwrap_or(DEFAULT_MAX_EDIT_FILE_BYTES);
    let (wt_path, _) = get_wt_and_project(state, &worktree_id)?;
    let res = tokio::task::spawn_blocking(move || read_contained_file(&wt_path, &rel_path, max_bytes))
        .await
        .map_err(internal)?
        .map_err(map_ws_err)?;
    serde_json::to_value(res).map_err(internal)
}

async fn handle_fs_stat(state: &Arc<DaemonState>, params: Value) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let rel_path = req_str(&params, "path")?;
    let (wt_path, _) = get_wt_and_project(state, &worktree_id)?;
    let res = tokio::task::spawn_blocking(move || stat_contained_file(&wt_path, &rel_path))
        .await
        .map_err(internal)?
        .map_err(map_ws_err)?;
    serde_json::to_value(res).map_err(internal)
}

async fn handle_fs_write(state: &Arc<DaemonState>, params: Value) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let rel_path = req_str(&params, "path")?;
    let mut content = req_str(&params, "content")?;
    let expected_sha256 = params
        .get("expected_sha256")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let force = params.get("force").and_then(Value::as_bool).unwrap_or(false);
    let format_on_save = params
        .get("format_on_save")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let (wt_path, project_id) = get_wt_and_project(state, &worktree_id)?;

    // Optional safe stdin/stdout format-on-save before atomic write.
    if format_on_save {
        if let Ok(Some(proj)) = state.core_db.get_project(&project_id) {
            if let Some(fmt_cfg) = proj.config.formatter {
                if fmt_cfg.format_on_save && !fmt_cfg.command.trim().is_empty() {
                    let wp = wt_path.clone();
                    let rp = rel_path.clone();
                    let src = content.clone();
                    if let Ok(Ok(FormatResult::Formatted { text })) =
                        tokio::task::spawn_blocking(move || format_editor_text(&wp, &rp, &src, &fmt_cfg))
                            .await
                    {
                        content = text;
                    }
                }
            }
        }
    }

    // Record self-write BEFORE writing so the watcher suppresses our own atomic rename.
    state.self_writes.record_write(&worktree_id, &rel_path);

    let wt_path_for_write = wt_path.clone();
    let rel_for_write = rel_path.clone();
    let content_for_write = content.clone();
    let res = tokio::task::spawn_blocking(move || {
        write_contained_file_atomic(
            &wt_path_for_write,
            &rel_for_write,
            &content_for_write,
            expected_sha256.as_deref(),
            force,
        )
    })
    .await
    .map_err(internal)?
    .map_err(map_ws_err)?;

    let ev_bus = state.event_bus.clone();
    let wt_id_ev = worktree_id.clone();
    let _ = tokio::task::spawn_blocking(move || {
        publish_git_changed_for_worktree(&ev_bus, &wt_id_ev, &wt_path);
    })
    .await;

    let mut out = serde_json::to_value(res).map_err(internal)?;
    if let Some(obj) = out.as_object_mut() {
        obj.insert("content".into(), Value::String(content));
    }
    Ok(out)
}

async fn handle_fs_list(state: &Arc<DaemonState>, params: Value) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let rel_dir = params
        .get("dir")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let max_entries = params
        .get("max_entries")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).min(2000))
        .unwrap_or(500);
    let (wt_path, _) = get_wt_and_project(state, &worktree_id)?;
    let entries = tokio::task::spawn_blocking(move || list_contained_dir(&wt_path, &rel_dir, max_entries))
        .await
        .map_err(internal)?
        .map_err(map_ws_err)?;
    serde_json::to_value(entries).map_err(internal)
}

async fn handle_editor_format(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let worktree_id = req_str(&params, "worktree_id")?;
    let rel_path = req_str(&params, "path")?;
    let content = req_str(&params, "content")?;
    let (wt_path, project_id) = get_wt_and_project(state, &worktree_id)?;
    let proj = state
        .core_db
        .get_project(&project_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("project not found: {project_id}")))?;
    let Some(fmt_cfg) = proj.config.formatter else {
        return serde_json::to_value(FormatResult::Skipped).map_err(internal);
    };
    let res = tokio::task::spawn_blocking(move || format_editor_text(&wt_path, &rel_path, &content, &fmt_cfg))
        .await
        .map_err(internal)?
        .map_err(map_ws_err)?;
    serde_json::to_value(res).map_err(internal)
}
