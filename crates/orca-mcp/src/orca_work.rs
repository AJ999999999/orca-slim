use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Built-in typed MCP tool descriptors exposed to Copilot bot sessions via `orca-work`.
/// Keeps bots off raw shell scraping / direct SQLite access while enforcing slug validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrcaWorkToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub read_only: bool,
    pub input_schema: Value,
}

/// Maps an `orca-work` MCP tool call to the underlying `orca-daemon` JSON-RPC method name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrcaWorkRpcCall {
    pub rpc_method: String,
    pub params: Value,
}

pub fn orca_work_tool_specs() -> Vec<OrcaWorkToolSpec> {
    vec![
        OrcaWorkToolSpec {
            name: "orca_work_item_get",
            description: "Read a single WorkItem record by slug ID (read-only).",
            read_only: true,
            input_schema: json!({
                "type": "object",
                "required": ["work_item_id"],
                "properties": { "work_item_id": { "type": "string" } },
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_handoff_emit",
            description: "Emit a child WorkItem / handoff packet (enforces parent review_pipeline gate).",
            read_only: false,
            input_schema: json!({
                "type": "object",
                "required": ["parent_work_item_id", "app_id", "app_kind", "owner_bot", "dedupe_key", "title"],
                "properties": {
                    "parent_work_item_id": { "type": "string" },
                    "app_id": { "type": "string" },
                    "app_kind": { "type": "string", "enum": ["web", "service", "etl", "openshift"] },
                    "owner_bot": { "type": "string", "enum": ["cos", "sre", "cicd", "triage", "app", "etl"] },
                    "dedupe_key": { "type": "string" },
                    "title": { "type": "string" },
                    "lane": { "type": "string", "enum": ["ops", "campaign"] },
                    "campaign_id": { "type": "string" },
                    "wave_id": { "type": "string" },
                    "track": { "type": "string", "enum": ["infra", "code", "data", "qa"] }
                },
                "additionalProperties": true
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_eval_report",
            description: "Fetch the latest cached golden eval report summary (read-only).",
            read_only: true,
            input_schema: json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_review_get_pack",
            description: "Read a verified DecisionGate and its SHA-256-checked review.html pack (read-only).",
            read_only: true,
            input_schema: json!({
                "type": "object",
                "required": ["gate_id"],
                "properties": { "gate_id": { "type": "string" } },
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_knowledge_search",
            description: "Pull active knowledge entries (skeleton facts + quotes) in scope, recording a used citation (read-only).",
            read_only: true,
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "app_id": { "type": "string" },
                    "bot_id": { "type": "string" },
                    "work_item_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 20 }
                },
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_insights_query",
            description: "Search distilled JudgmentAssets and historical decisions in orca-index.db (read-only).",
            read_only: true,
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 50 }
                },
                "additionalProperties": false
            }),
        },
    ]
}

/// Validates and translates an `orca-work` MCP tool invocation into an allowlisted daemon RPC call.
pub fn translate_orca_work_tool(tool_name: &str, args: Value) -> Result<OrcaWorkRpcCall, String> {
    let obj = args
        .as_object()
        .ok_or_else(|| "tool arguments must be a JSON object".to_string())?;
    match tool_name {
        "orca_work_item_get" => {
            let id = obj
                .get("work_item_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing work_item_id".to_string())?;
            orca_protocol::validate_slug(id)?;
            Ok(OrcaWorkRpcCall {
                rpc_method: "work_item.get".into(),
                params: json!({ "work_item_id": id }),
            })
        }
        "orca_handoff_emit" => {
            let parent = obj
                .get("parent_work_item_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing parent_work_item_id".to_string())?;
            orca_protocol::validate_slug(parent)?;
            let app_id = obj
                .get("app_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing app_id".to_string())?;
            orca_protocol::validate_slug(app_id)?;
            Ok(OrcaWorkRpcCall {
                rpc_method: "work_item.enqueue".into(),
                params: args,
            })
        }
        "orca_eval_report" => Ok(OrcaWorkRpcCall {
            rpc_method: "eval.report".into(),
            params: json!({}),
        }),
        "orca_review_get_pack" => {
            let gate_id = obj
                .get("gate_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing gate_id".to_string())?;
            orca_protocol::validate_slug(gate_id)?;
            Ok(OrcaWorkRpcCall {
                rpc_method: "review.get_pack".into(),
                params: json!({ "gate_id": gate_id }),
            })
        }
        "orca_knowledge_search" => {
            let q = obj
                .get("query")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing query".to_string())?;
            for key in ["app_id", "bot_id", "work_item_id"] {
                if let Some(v) = obj.get(key).and_then(Value::as_str) {
                    orca_protocol::validate_slug(v)?;
                }
            }
            let limit = obj
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 20);
            let mut params = json!({ "query": q, "limit": limit });
            for key in ["app_id", "bot_id", "work_item_id"] {
                if let Some(v) = obj.get(key).and_then(Value::as_str) {
                    params[key] = json!(v);
                }
            }
            Ok(OrcaWorkRpcCall {
                rpc_method: "knowledge.search".into(),
                params,
            })
        }
        "orca_insights_query" => {
            let q = obj
                .get("query")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing query".to_string())?;
            let limit = obj.get("limit").and_then(Value::as_u64).unwrap_or(10).min(50);
            Ok(OrcaWorkRpcCall {
                rpc_method: "insights.query".into(),
                params: json!({ "query": q, "limit": limit }),
            })
        }
        other => Err(format!("unknown orca-work tool: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orca_work_tools_allowlist_and_reject_traversal() {
        assert_eq!(orca_work_tool_specs().len(), 6);
        assert!(translate_orca_work_tool(
            "orca_work_item_get",
            json!({ "work_item_id": "../secret" })
        )
        .is_err());
        let ok = translate_orca_work_tool(
            "orca_handoff_emit",
            json!({
                "parent_work_item_id": "cos-1",
                "app_id": "billing-api",
                "app_kind": "service",
                "owner_bot": "app",
                "dedupe_key": "k1",
                "title": "Apply fix"
            }),
        )
        .unwrap();
        assert_eq!(ok.rpc_method, "work_item.enqueue");
        assert!(translate_orca_work_tool("orca_drop_db", json!({})).is_err());

        // Knowledge pull: validates slugs, clamps limit, rejects empty query.
        let pull = translate_orca_work_tool(
            "orca_knowledge_search",
            json!({ "query": "invoice rounding", "app_id": "billing-api", "limit": 99 }),
        )
        .unwrap();
        assert_eq!(pull.rpc_method, "knowledge.search");
        assert_eq!(pull.params["limit"], 20);
        assert_eq!(pull.params["app_id"], "billing-api");
        assert!(translate_orca_work_tool("orca_knowledge_search", json!({ "query": " " })).is_err());
        assert!(translate_orca_work_tool(
            "orca_knowledge_search",
            json!({ "query": "x", "app_id": "../escape" })
        )
        .is_err());
    }
}
