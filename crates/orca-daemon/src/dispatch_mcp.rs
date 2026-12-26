use crate::dispatch::DaemonState;
use orca_mcp::{McpRegistry, McpServerConfig, ResolvedMcpServer};
use orca_storage::compute_dispatch_nonce_hmac;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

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

/// Filters merged servers against a contract allowlist (`None` = inherit all).
fn filter_allowed_servers(
    mut merged: Vec<ResolvedMcpServer>,
    allowed_servers: Option<&[String]>,
) -> Vec<ResolvedMcpServer> {
    if let Some(allowed) = allowed_servers {
        merged.retain(|srv| {
            allowed.iter().any(|a| {
                a == &srv.config.id || srv.config.name.as_deref() == Some(a.as_str())
            })
        });
    }
    merged
}

/// Resolves `orca-cli` next to the running `orca-daemon` executable so packaged builds
/// find the bundled CLI even when it is not on global `PATH`.
pub fn resolve_orca_cli_binary() -> String {
    let bin_name = if cfg!(windows) {
        "orca-cli.exe"
    } else {
        "orca-cli"
    };
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join(bin_name);
            if sibling.is_file() {
                return sibling.to_string_lossy().into_owned();
            }
            // In `cargo test`, `current_exe()` lives in `target/debug/deps/`; check parent dir.
            if let Some(parent_dir) = dir.parent() {
                let parent_sibling = parent_dir.join(bin_name);
                if parent_sibling.is_file() {
                    return parent_sibling.to_string_lossy().into_owned();
                }
            }
        }
    }
    PathBuf::from(bin_name).to_string_lossy().into_owned()
}

/// Computes the signed per-turn HMAC token binding `(work_item_id, bot_id, hop_depth)`.
/// When `hop_depth == 0`, uses the base `(work_item_id, bot_id)` scope; when `hop_depth > 0`,
/// binds `format!("{bot_id}:hop{hop_depth}")` so nested consults cannot forge a lower hop depth.
pub fn compute_turn_token(
    hmac_secret: &[u8],
    work_item_id: &str,
    bot_id: &str,
    hop_depth: u32,
) -> String {
    if hop_depth == 0 {
        compute_dispatch_nonce_hmac(hmac_secret, work_item_id, bot_id)
    } else {
        compute_dispatch_nonce_hmac(
            hmac_secret,
            work_item_id,
            &format!("{bot_id}:hop{hop_depth}"),
        )
    }
}

/// Builds the ACP `mcpServers` stdio descriptor for the built-in `orca-memory` MCP bridge
/// mounted in interactive Chat sessions (and synced to `~/.copilot/mcp-config.json` for CLI).
pub fn build_builtin_orca_memory_mcp_server(state: &DaemonState) -> Value {
    let command = resolve_orca_cli_binary();
    json!({
        "name": "orca-memory",
        "command": command,
        "args": ["--endpoint", state.endpoint, "mcp-memory"],
        "env": []
    })
}

/// Builds the ACP `mcpServers` stdio descriptor for the built-in `orca-work` MCP bridge.
/// Passes a per-turn HMAC token via CLI argument (never via stripped `ORCA_*` env vars)
/// and strictly honors `BotContract.envelope.allowed_servers`.
pub fn build_builtin_orca_work_mcp_server(
    state: &DaemonState,
    work_item_id: Option<&str>,
    bot_id: Option<&str>,
    allowed_servers: Option<&[String]>,
    read_only: bool,
    hop_depth: u32,
) -> Option<Value> {
    if let Some(allowed) = allowed_servers {
        if !allowed.iter().any(|s| s == "orca-work") {
            return None;
        }
    }
    let mut args = vec![
        "--endpoint".to_string(),
        state.endpoint.clone(),
        "mcp-serve".to_string(),
    ];
    if read_only {
        args.push("--read-only".into());
    }
    if hop_depth > 0 {
        args.push("--hop-depth".into());
        args.push(hop_depth.to_string());
    }
    if let Some(wi) = work_item_id.filter(|s| !s.trim().is_empty()) {
        args.push("--work-item-id".into());
        args.push(wi.to_string());
    }
    if let Some(bot) = bot_id.filter(|s| !s.trim().is_empty()) {
        args.push("--bot-id".into());
        args.push(bot.to_string());
    }
    if let Some(wi) = work_item_id.filter(|s| !s.trim().is_empty()) {
        let token = compute_turn_token(
            &state.hmac_secret,
            wi,
            bot_id.unwrap_or("bot"),
            hop_depth,
        );
        args.push("--turn-token".into());
        args.push(token);
    }
    Some(json!({
        "name": "orca-work",
        "command": resolve_orca_cli_binary(),
        "args": args,
        "env": [],
    }))
}

/// Resolves merged MCP servers for a project and renders ACP `mcpServers`.
/// ACP owns the stdio child lifecycle directly per session, so we do NOT pre-spawn
/// disconnected dummy stdio children in `SharedMcpHost`.
/// When `allowed_servers` is `Some`, only servers whose id or name is listed are returned;
/// `None` inherits the full merged set.
pub async fn resolve_mcp_servers_for_project(
    state: &Arc<DaemonState>,
    project_id: &str,
    allowed_servers: Option<&[String]>,
) -> Vec<Value> {
    let global = load_global_mcp_servers(state).unwrap_or_default();
    let project_overrides = state
        .core_db
        .get_project(project_id)
        .ok()
        .flatten()
        .map(|p| p.config.mcp_servers)
        .unwrap_or_default();

    let merged: Vec<ResolvedMcpServer> = filter_allowed_servers(
        McpRegistry::merge(&global, &project_overrides),
        allowed_servers,
    );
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

    if !cfg.enabled {
        let _ = state.mcp_host.stop(&cfg.id).await;
    }
    let runtime = state.mcp_host.status(&cfg.id).await;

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

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{McpServerConfig, McpTransport};

    fn srv(id: &str, name: Option<&str>) -> ResolvedMcpServer {
        ResolvedMcpServer {
            config: McpServerConfig {
                id: id.into(),
                name: name.map(ToOwned::to_owned),
                transport: McpTransport::Stdio,
                command: None,
                args: vec![],
                url: None,
                env: Default::default(),
                headers: Default::default(),
                enabled: true,
                shared: false,
                extra_scrub_keys: vec![],
            },
            config_digest: "d".into(),
            source: "test".into(),
        }
    }

    #[test]
    fn allowlist_filters_by_id_or_name_and_none_inherits_all() {
        let all = vec![srv("orca-work", None), srv("git", Some("git-tools")), srv("shell", None)];
        let inherited = filter_allowed_servers(all.clone(), None);
        assert_eq!(inherited.len(), 3);

        let allowed = vec!["orca-work".to_string(), "git-tools".to_string()];
        let filtered = filter_allowed_servers(all, Some(&allowed));
        let ids: Vec<&str> = filtered.iter().map(|s| s.config.id.as_str()).collect();
        assert_eq!(ids, vec!["orca-work", "git"]);

        let none_allowed = filter_allowed_servers(
            vec![srv("orca-work", None), srv("shell", None)],
            Some(&[]),
        );
        assert!(none_allowed.is_empty());
    }
}
