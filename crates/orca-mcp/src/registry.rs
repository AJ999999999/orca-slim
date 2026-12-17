use orca_protocol::{McpServerConfig, McpTransport};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedMcpServer {
    pub config: McpServerConfig,
    pub config_digest: String,
    pub source: String,
}

/// Computes a deterministic SHA-256 hex digest over the canonical config fields.
pub fn compute_config_digest(cfg: &McpServerConfig) -> String {
    let canonical = json!({
        "id": cfg.id,
        "name": cfg.name,
        "transport": cfg.transport,
        "command": cfg.command,
        "args": cfg.args,
        "url": cfg.url,
        "env": cfg.env,
        "headers": cfg.headers,
        "enabled": cfg.enabled,
        "shared": cfg.shared,
        "extra_scrub_keys": cfg.extra_scrub_keys,
    });
    let bytes = serde_json::to_vec(&canonical).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Merges global MCP server definitions with project-level overrides and renders ACP payloads.
pub struct McpRegistry;

impl McpRegistry {
    /// Merge global servers with project overrides (project overrides global by `id`).
    pub fn merge(
        global: &[McpServerConfig],
        project_overrides: &[McpServerConfig],
    ) -> Vec<ResolvedMcpServer> {
        let mut by_id: BTreeMap<String, (McpServerConfig, &'static str)> = BTreeMap::new();
        for cfg in global {
            by_id.insert(cfg.id.clone(), (cfg.clone(), "global"));
        }
        for cfg in project_overrides {
            by_id.insert(cfg.id.clone(), (cfg.clone(), "project"));
        }
        by_id
            .into_values()
            .map(|(config, source)| {
                let config_digest = compute_config_digest(&config);
                ResolvedMcpServer {
                    config,
                    config_digest,
                    source: source.to_string(),
                }
            })
            .collect()
    }

    /// Renders enabled servers into ACP `session/new` / `session/resume` `mcpServers` entries.
    pub fn to_acp_mcp_servers(servers: &[ResolvedMcpServer]) -> Vec<Value> {
        servers
            .iter()
            .filter(|s| s.config.enabled)
            .filter_map(|s| render_acp_entry(&s.config))
            .collect()
    }
}

fn render_acp_entry(cfg: &McpServerConfig) -> Option<Value> {
    let name = cfg.name.as_deref().unwrap_or(&cfg.id);
    match cfg.transport {
        McpTransport::Stdio => {
            let command = cfg.command.as_deref()?;
            let env: Vec<Value> = cfg
                .env
                .iter()
                .filter(|(k, _)| !k.to_ascii_uppercase().starts_with("ORCA_"))
                .map(|(k, v)| json!({ "name": k, "value": v }))
                .collect();
            Some(json!({
                "name": name,
                "command": command,
                "args": cfg.args,
                "env": env,
            }))
        }
        McpTransport::Http | McpTransport::Sse => {
            let url = cfg.url.as_deref()?;
            let kind = match cfg.transport {
                McpTransport::Http => "http",
                McpTransport::Sse => "sse",
                McpTransport::Stdio => unreachable!(),
            };
            let headers: Vec<Value> = cfg
                .headers
                .iter()
                .map(|(k, v)| json!({ "name": k, "value": v }))
                .collect();
            Some(json!({
                "name": name,
                "type": kind,
                "url": url,
                "headers": headers,
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_cfg(id: &str, cmd: &str) -> McpServerConfig {
        McpServerConfig {
            id: id.into(),
            name: Some(format!("srv-{id}")),
            transport: McpTransport::Stdio,
            command: Some(cmd.into()),
            args: vec!["--stdio".into()],
            url: None,
            env: BTreeMap::from([
                ("FOO".into(), "bar".into()),
                ("ORCA_SECRET".into(), "must-not-leak".into()),
            ]),
            headers: BTreeMap::new(),
            enabled: true,
            shared: true,
            extra_scrub_keys: vec![],
        }
    }

    #[test]
    fn config_digest_is_deterministic_and_sensitive_to_changes() {
        let a = sample_cfg("fs", "mcp-fs");
        let b = sample_cfg("fs", "mcp-fs");
        assert_eq!(compute_config_digest(&a), compute_config_digest(&b));

        let mut c = sample_cfg("fs", "mcp-fs");
        c.args.push("--readonly".into());
        assert_ne!(compute_config_digest(&a), compute_config_digest(&c));
    }

    #[test]
    fn registry_merge_prefers_project_override_and_renders_acp_without_orca_env() {
        let global = vec![sample_cfg("fs", "global-fs"), sample_cfg("db", "global-db")];
        let mut proj_fs = sample_cfg("fs", "project-fs");
        proj_fs.args = vec!["--root".into(), ".".into()];
        let merged = McpRegistry::merge(&global, &[proj_fs]);
        assert_eq!(merged.len(), 2);

        let fs_entry = merged.iter().find(|s| s.config.id == "fs").unwrap();
        assert_eq!(fs_entry.source, "project");
        assert_eq!(fs_entry.config.command.as_deref(), Some("project-fs"));

        let acp_entries = McpRegistry::to_acp_mcp_servers(&merged);
        assert_eq!(acp_entries.len(), 2);
        let serialized = serde_json::to_string(&acp_entries).unwrap();
        assert!(!serialized.contains("ORCA_SECRET"));
        assert!(serialized.contains("FOO"));
    }
}
