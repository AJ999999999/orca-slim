use crate::dispatch::DaemonState;
use orca_mcp::{McpRegistry, McpServerConfig, McpTransport, ResolvedMcpServer};
use serde_json::{json, Value};
use std::sync::Arc;
use tracing::warn;

const MCP_SERVERS_SETTING_KEY: &str = "mcp.servers";

fn load_global_mcp_servers(state: &Arc<DaemonState>) -> Result<Vec<McpServerConfig>, (i32, String)> {
    let raw = state
        .core_db
        .get_setting(MCP_SERVERS_SETTING_KEY)
        .map_err(|e| (-32000, e.to_string()))?;
    match raw {
        Some(val) => serde_json::from_value(val).map_err(|e| (-32000, e.to_string())),
        None => Ok(Vec::new()),
    }
}

fn save_global_mcp_servers(
    state: &Arc<DaemonState>,
    servers: &[McpServerConfig],
) -> Result<(), (i32, String)> {
    let val = serde_json::to_value(servers).map_err(|e| (-32000, e.to_string()))?;
    state
        .core_db
        .set_setting(MCP_SERVERS_SETTING_KEY, &val)
        .map_err(|e| (-32000, e.to_string()))
}

/// Resolves merged MCP servers for a project, ensures shared stdio servers are running
/// (restarting only when their SHA-256 config digest changes), and renders ACP `mcpServers`.
pub async fn resolve_mcp_servers_for_project(
    state: &Arc<DaemonState>,
    project_id: &str,
) -> Vec<Value> {
    let global = load_global_mcp_servers(state).unwrap_or_default();
    let project_overrides = state
        .core_db
        .get_project(project_id)
        .ok()
        .flatten()
        .map(|p| p.config.mcp_servers)
        .unwrap_or_default();

    let merged: Vec<ResolvedMcpServer> = McpRegistry::merge(&global, &project_overrides);
    for srv in &merged {
        if srv.config.enabled && srv.config.shared && srv.config.transport == McpTransport::Stdio {
            if let Err(e) = state.mcp_host.ensure_started(&srv.config).await {
                warn!("failed to start shared MCP server '{}': {e}", srv.config.id);
            }
        }
    }
    McpRegistry::to_acp_mcp_servers(&merged)
}

pub async fn try_handle_mcp(
    state: &Arc<DaemonState>,
    method: &str,
    params: Value,
) -> Option<Result<Value, (i32, String)>> {
    match method {
        "mcp.list" => Some(handle_mcp_list(state, params).await),
        "mcp.upsert" => Some(handle_mcp_upsert(state, params).await),
        "mcp.remove" => Some(handle_mcp_remove(state, params).await),
        "mcp.restart" => Some(handle_mcp_restart(state, params).await),
        _ => None,
    }
}

async fn handle_mcp_list(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let global = load_global_mcp_servers(state)?;
    let project_overrides = if let Some(pid) = params.get("project_id").and_then(Value::as_str) {
        state
            .core_db
            .get_project(pid)
            .map_err(|e| (-32000, e.to_string()))?
            .map(|p| p.config.mcp_servers)
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let merged = McpRegistry::merge(&global, &project_overrides);
    let mut items = Vec::with_capacity(merged.len());
    for srv in merged {
        let runtime = state.mcp_host.status(&srv.config.id).await;
        items.push(json!({
            "config": srv.config,
            "config_digest": srv.config_digest,
            "source": srv.source,
            "runtime": runtime,
        }));
    }
    Ok(Value::Array(items))
}

async fn handle_mcp_upsert(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let cfg_val = params.get("server").cloned().unwrap_or(params);
    let cfg: McpServerConfig =
        serde_json::from_value(cfg_val).map_err(|e| (-32602, format!("invalid mcp server: {e}")))?;
    if cfg.id.trim().is_empty() {
        return Err((-32602, "mcp server id must be non-empty".into()));
    }

    let mut global = load_global_mcp_servers(state)?;
    if let Some(slot) = global.iter_mut().find(|s| s.id == cfg.id) {
        *slot = cfg.clone();
    } else {
        global.push(cfg.clone());
    }
    save_global_mcp_servers(state, &global)?;

    let runtime = if cfg.enabled && cfg.shared && cfg.transport == McpTransport::Stdio {
        Some(
            state
                .mcp_host
                .ensure_started(&cfg)
                .await
                .map_err(|e| (-32000, e.to_string()))?,
        )
    } else {
        let _ = state.mcp_host.stop(&cfg.id).await;
        None
    };

    let digest = orca_mcp::compute_config_digest(&cfg);
    Ok(json!({
        "config": cfg,
        "config_digest": digest,
        "runtime": runtime,
    }))
}

async fn handle_mcp_remove(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| (-32602, "missing required string parameter: id".into()))?;
    let mut global = load_global_mcp_servers(state)?;
    let before = global.len();
    global.retain(|s| s.id != id);
    let removed = global.len() != before;
    save_global_mcp_servers(state, &global)?;
    let stopped = state
        .mcp_host
        .stop(id)
        .await
        .map_err(|e| (-32000, e.to_string()))?;
    Ok(json!({ "removed": removed, "stopped": stopped }))
}

async fn handle_mcp_restart(
    state: &Arc<DaemonState>,
    params: Value,
) -> Result<Value, (i32, String)> {
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| (-32602, "missing required string parameter: id".into()))?;
    let global = load_global_mcp_servers(state)?;
    let project_overrides = if let Some(pid) = params.get("project_id").and_then(Value::as_str) {
        state
            .core_db
            .get_project(pid)
            .map_err(|e| (-32000, e.to_string()))?
            .map(|p| p.config.mcp_servers)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let merged = McpRegistry::merge(&global, &project_overrides);
    let cfg = merged
        .into_iter()
        .find(|s| s.config.id == id)
        .map(|s| s.config)
        .ok_or_else(|| (-32004, format!("mcp server not found: {id}")))?;
    let info = state
        .mcp_host
        .restart(&cfg)
        .await
        .map_err(|e| (-32000, e.to_string()))?;
    Ok(serde_json::to_value(info).map_err(|e| (-32000, e.to_string()))?)
}
