use crate::PermissionMode;
use serde::{Deserialize, Serialize};

fn default_contract_version() -> u32 {
    1
}

/// The authority a bot contract grants. `None` allowlists mean "inherit the legacy default"
/// for configs that predate contracts; an explicit list restricts to the named entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorityEnvelope {
    /// MCP server ids the bot may launch/attach to. `None` = inherit all project servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_servers: Option<Vec<String>>,
    /// Reserved tool allowlist (recorded for future enforcement).
    #[serde(default)]
    pub allowed_tools: Vec<String>,
    /// Repository-relative path scopes the bot may target.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Maximum permission mode the bot may be launched with.
    pub permission_ceiling: PermissionMode,
    /// Maximum in-flight work items for this bot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent: Option<u32>,
    /// Reserved per-item token budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget_per_item: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AutonomyPolicy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_clean_streak: Option<u32>,
    #[serde(default)]
    pub eligible_tiers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_diff_lines: Option<i64>,
}

/// The first-class bot object: a versioned grant of authority plus its escalation edges.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotContract {
    pub id: String,
    #[serde(default = "default_contract_version")]
    pub contract_version: u32,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    pub envelope: AuthorityEnvelope,
    #[serde(default)]
    pub escalation_targets: Vec<String>,
    #[serde(default)]
    pub autonomy_policy: AutonomyPolicy,
}
