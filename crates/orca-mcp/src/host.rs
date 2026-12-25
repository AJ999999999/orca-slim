use crate::registry::compute_config_digest;
use crate::{McpError, McpResult};
use chrono::Utc;
use orca_context::{build_sealed_child_env, seal_shared_tool_env, ChildEnvRole, SealedEnvRequest};
use orca_protocol::{McpServerConfig, McpTransport};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::process::Stdio;
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedMcpInstanceInfo {
    pub server_id: String,
    pub config_digest: String,
    pub pid: Option<u32>,
    pub started_at: i64,
    pub running: bool,
    pub restarted: bool,
}

struct RunningMcpServer {
    config_digest: String,
    pid: Option<u32>,
    started_at: i64,
    child: Child,
}

/// Seals environment for a shared MCP child process:
/// - Strips ALL `ORCA_*` keys (case-folded on Win32) via `orca-context` sealer.
/// - Applies non-ORCA server-specific `env` without allowing `ORCA_*` resurrection.
pub fn seal_mcp_child_env(
    base_env: BTreeMap<String, String>,
    server_env: BTreeMap<String, String>,
    extra_scrub_keys: Vec<String>,
    case_insensitive_keys: bool,
) -> BTreeMap<String, String> {
    if server_env.is_empty() && case_insensitive_keys == cfg!(windows) {
        return seal_shared_tool_env(base_env, extra_scrub_keys);
    }
    build_sealed_child_env(&SealedEnvRequest {
        base_env,
        project_env: server_env,
        extra_scrub_keys,
        session_id: None,
        bot_role: None,
        role: ChildEnvRole::SharedToolServer,
        case_insensitive_keys,
    })
}

/// Manages shared host-level MCP child processes keyed by `server_id` and `config_digest`.
pub struct SharedMcpHost {
    running: Mutex<HashMap<String, RunningMcpServer>>,
}

impl Default for SharedMcpHost {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedMcpHost {
    pub fn new() -> Self {
        Self {
            running: Mutex::new(HashMap::new()),
        }
    }

    /// Ensures the shared MCP server is running with the current `config_digest`.
    /// Restarts ONLY if the digest changed or the child process has exited.
    pub async fn ensure_started(&self, cfg: &McpServerConfig) -> McpResult<SharedMcpInstanceInfo> {
        self.spawn_or_reuse(cfg, false).await
    }

    /// Forces a restart of the shared MCP server regardless of digest match.
    pub async fn restart(&self, cfg: &McpServerConfig) -> McpResult<SharedMcpInstanceInfo> {
        self.spawn_or_reuse(cfg, true).await
    }

    async fn spawn_or_reuse(
        &self,
        cfg: &McpServerConfig,
        force_restart: bool,
    ) -> McpResult<SharedMcpInstanceInfo> {
        if cfg.transport != McpTransport::Stdio {
            return Err(McpError::InvalidConfig(format!(
                "shared host only spawns stdio command MCPs (server '{}')",
                cfg.id
            )));
        }
        let command = cfg
            .command
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                McpError::InvalidConfig(format!("missing command for MCP server '{}'", cfg.id))
            })?;

        let digest = compute_config_digest(cfg);
        let mut guard = self.running.lock().await;

        if let Some(existing) = guard.get_mut(&cfg.id) {
            let still_alive = existing.child.try_wait().ok().flatten().is_none();
            if !force_restart && still_alive && existing.config_digest == digest {
                return Ok(SharedMcpInstanceInfo {
                    server_id: cfg.id.clone(),
                    config_digest: existing.config_digest.clone(),
                    pid: existing.pid,
                    started_at: existing.started_at,
                    running: true,
                    restarted: false,
                });
            }
            let _ = existing.child.kill().await;
            let _ = existing.child.wait().await;
            guard.remove(&cfg.id);
        }

        let base_env: BTreeMap<String, String> = std::env::vars().collect();
        let sealed_env = seal_mcp_child_env(
            base_env,
            cfg.env.clone(),
            cfg.extra_scrub_keys.clone(),
            cfg!(windows),
        );

        let mut cmd = Command::new(command);
        cmd.args(&cfg.args)
            .env_clear()
            .envs(&sealed_env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut child = cmd.spawn()?;
        if let Some(mut stdout) = child.stdout.take() {
            tokio::spawn(async move {
                let mut sink = tokio::io::sink();
                let _ = tokio::io::copy(&mut stdout, &mut sink).await;
            });
        }
        let pid = child.id();
        let started_at = Utc::now().timestamp_millis();

        guard.insert(
            cfg.id.clone(),
            RunningMcpServer {
                config_digest: digest.clone(),
                pid,
                started_at,
                child,
            },
        );

        Ok(SharedMcpInstanceInfo {
            server_id: cfg.id.clone(),
            config_digest: digest,
            pid,
            started_at,
            running: true,
            restarted: true,
        })
    }

    pub async fn stop(&self, server_id: &str) -> McpResult<bool> {
        let mut guard = self.running.lock().await;
        if let Some(mut existing) = guard.remove(server_id) {
            let _ = existing.child.kill().await;
            let _ = existing.child.wait().await;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub async fn status(&self, server_id: &str) -> Option<SharedMcpInstanceInfo> {
        let mut guard = self.running.lock().await;
        let existing = guard.get_mut(server_id)?;
        let running = existing.child.try_wait().ok().flatten().is_none();
        Some(SharedMcpInstanceInfo {
            server_id: server_id.to_string(),
            config_digest: existing.config_digest.clone(),
            pid: existing.pid,
            started_at: existing.started_at,
            running,
            restarted: false,
        })
    }

    pub async fn list_running(&self) -> Vec<SharedMcpInstanceInfo> {
        let mut guard = self.running.lock().await;
        let mut out = Vec::with_capacity(guard.len());
        for (id, srv) in guard.iter_mut() {
            let running = srv.child.try_wait().ok().flatten().is_none();
            out.push(SharedMcpInstanceInfo {
                server_id: id.clone(),
                config_digest: srv.config_digest.clone(),
                pid: srv.pid,
                started_at: srv.started_at,
                running,
                restarted: false,
            });
        }
        out.sort_by(|a, b| a.server_id.cmp(&b.server_id));
        out
    }

    pub async fn stop_all(&self) {
        let mut guard = self.running.lock().await;
        for (_, mut srv) in guard.drain() {
            let _ = srv.child.kill().await;
            let _ = srv.child.wait().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::tempdir;

    #[test]
    fn seal_mcp_child_env_case_folds_and_drops_all_orca_vars() {
        let mut base = BTreeMap::new();
        base.insert("PATH".into(), "/usr/bin".into());
        base.insert("ORCA_AGENT_SESSION_ID".into(), "sess-1".into());
        base.insert("orca_bot_tools_token".into(), "tok-1".into());
        base.insert("OrCa_Custom_Secret".into(), "tok-2".into());
        base.insert("EXTRA_SECRET".into(), "drop-me".into());

        let mut server_env = BTreeMap::new();
        server_env.insert("ORCA_RESURRECT".into(), "nope".into());
        server_env.insert("MCP_LOG_LEVEL".into(), "info".into());

        let sealed = seal_mcp_child_env(base, server_env, vec!["extra_secret".into()], true);
        assert!(sealed
            .keys()
            .all(|k| !k.to_ascii_uppercase().starts_with("ORCA_")));
        assert!(sealed
            .keys()
            .all(|k| !k.eq_ignore_ascii_case("EXTRA_SECRET")));
        assert_eq!(
            sealed.get("MCP_LOG_LEVEL").map(String::as_str),
            Some("info")
        );
    }

    #[tokio::test]
    async fn shared_mcp_host_seals_child_env_and_restarts_only_on_digest_change() {
        let dir = tempdir().unwrap();
        let script = dir.path().join("mock-mcp.mjs");
        let dump_file = dir.path().join("env-dump.json");
        std::fs::write(
            &script,
            r#"
import fs from 'node:fs';
const outFile = process.argv[2];
fs.writeFileSync(outFile, JSON.stringify({ pid: process.pid, keys: Object.keys(process.env), custom: process.env.MCP_CUSTOM_FLAG || null }));
setInterval(() => {}, 60_000);
"#,
        )
        .unwrap();

        let host = SharedMcpHost::new();
        let mut cfg = McpServerConfig {
            id: "test-mcp".into(),
            name: Some("Test MCP".into()),
            transport: McpTransport::Stdio,
            command: Some("node".into()),
            args: vec![
                script.to_string_lossy().into_owned(),
                dump_file.to_string_lossy().into_owned(),
            ],
            url: None,
            env: BTreeMap::from([
                ("ORCA_LEAK_ATTEMPT".into(), "secret".into()),
                ("orca_mixed_leak".into(), "secret2".into()),
                ("MCP_CUSTOM_FLAG".into(), "v1".into()),
            ]),
            headers: BTreeMap::new(),
            enabled: true,
            shared: true,
            extra_scrub_keys: vec![],
        };

        let first = host.ensure_started(&cfg).await.unwrap();
        assert!(first.restarted);
        assert!(first.running);

        // Wait for mock-mcp to write env dump
        for _ in 0..40 {
            if dump_file.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let dumped: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&dump_file).unwrap()).unwrap();
        let keys: Vec<String> = dumped["keys"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
            .collect();
        assert!(
            keys.iter()
                .all(|k| !k.to_ascii_uppercase().starts_with("ORCA_")),
            "child received ORCA_* env var: {keys:?}"
        );
        assert_eq!(dumped["custom"].as_str(), Some("v1"));

        // Second call with identical config MUST reuse exact same PID
        let second = host.ensure_started(&cfg).await.unwrap();
        assert!(!second.restarted);
        assert_eq!(second.pid, first.pid);
        assert_eq!(second.config_digest, first.config_digest);

        // Mutating config changes digest and MUST restart with a new PID
        cfg.env.insert("MCP_CUSTOM_FLAG".into(), "v2".into());
        let third = host.ensure_started(&cfg).await.unwrap();
        assert!(third.restarted);
        assert_ne!(third.config_digest, first.config_digest);
        assert_ne!(third.pid, first.pid);

        host.stop_all().await;
    }
}
