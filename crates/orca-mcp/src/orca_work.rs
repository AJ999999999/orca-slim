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
            description: "Emit a child WorkItem / handoff packet (enforces parent review_pipeline gate; parent_work_item_id is bound to the active turn).",
            read_only: false,
            input_schema: json!({
                "type": "object",
                "required": ["app_id", "app_kind", "owner_bot", "dedupe_key", "title"],
                "properties": {
                    "parent_work_item_id": { "type": "string" },
                    "app_id": { "type": "string" },
                    "app_kind": { "type": "string", "enum": ["web", "service", "etl", "openshift"] },
                    "owner_bot": { "type": "string", "enum": ["lead", "worker", "ea"] },
                    "dedupe_key": { "type": "string" },
                    "title": { "type": "string" },
                    "lane": { "type": "string", "enum": ["ops", "campaign"] },
                    "campaign_id": { "type": "string" },
                    "wave_id": { "type": "string" },
                    "track": { "type": "string", "enum": ["infra", "code", "data", "qa"] },
                    "depends_on": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Upstream WorkItem IDs that must reach review_ready/decided/distilled before this child is claimed."
                    }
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
        OrcaWorkToolSpec {
            name: "orca_outbox_stage",
            description: "Stage an external side effect in action_outbox for explicit human approval (never executes directly; bot_id/work_item_id are bound to the active turn).",
            read_only: false,
            input_schema: json!({
                "type": "object",
                "required": ["app_name", "target_type", "title", "preview_md"],
                "properties": {
                    "bot_id": { "type": "string", "enum": ["lead", "worker", "ea"] },
                    "project_id": { "type": "string" },
                    "work_item_id": { "type": "string" },
                    "app_name": { "type": "string" },
                    "target_type": {
                        "type": "string",
                        "enum": ["jira_reply", "mr_note", "mr_create", "deploy_promote", "agent_dispatch", "ledger_write"]
                    },
                    "target_ref": { "type": "string" },
                    "title": { "type": "string" },
                    "preview_md": { "type": "string" },
                    "payload_json": { "type": ["object", "string"] },
                    "evidence_status": { "type": "string", "enum": ["verified", "partial_verified", "not_verified"] },
                    "likely_failure_point": { "type": "string" }
                },
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_ask_human",
            description: "Suspend the active WorkItem in waiting_for_answer and ask the human a clarifying question with optional quick-answer choices (releases app_locks immediately).",
            read_only: false,
            input_schema: json!({
                "type": "object",
                "required": ["question"],
                "properties": {
                    "work_item_id": { "type": "string" },
                    "bot_id": { "type": "string", "enum": ["lead", "worker", "ea"] },
                    "question": { "type": "string" },
                    "recommended_option": { "type": "string" },
                    "options": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["id", "label"],
                            "properties": {
                                "id": { "type": "string" },
                                "label": { "type": "string" },
                                "description": { "type": "string" },
                                "recommended": { "type": "boolean" }
                            }
                        }
                    }
                },
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_bot_ask",
            description: "Ask a specialist peer bot a bounded, read-only question on a dedicated consult semaphore (never acquires app_locks; max hop_depth <= 2; output fenced as untrusted peer consult).",
            read_only: true,
            input_schema: json!({
                "type": "object",
                "required": ["target_bot", "question"],
                "properties": {
                    "target_bot": { "type": "string", "enum": ["lead", "worker", "ea"] },
                    "question": { "type": "string" },
                    "app_id": { "type": "string" },
                    "context_refs": { "type": "array", "items": { "type": "string" } },
                    "work_item_id": { "type": "string" },
                    "caller_bot": { "type": "string", "enum": ["lead", "worker", "ea"] }
                },
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_skill_search",
            description: "Search active skills in skills_fts by query, stack traits, or bot role (read-only).",
            read_only: true,
            input_schema: json!({
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "traits": { "type": "array", "items": { "type": "string" } },
                    "bot_role": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 15 }
                },
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_skill_load",
            description: "Load the full fenced SKILL.md playbook for a skill ID on demand and record invocation telemetry (read-only).",
            read_only: true,
            input_schema: json!({
                "type": "object",
                "required": ["skill_id"],
                "properties": {
                    "skill_id": { "type": "string" },
                    "work_item_id": { "type": "string" },
                    "bot_id": { "type": "string" }
                },
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_lead_overrule",
            description: "Team Lead (lead only) overrules a worker WorkItem: cancel, re-scope prompt, swap assigned_skills (max 3) or role_profile, or force require_critic. Cannot bypass failed evals or Critic wrong_count > 0.",
            read_only: false,
            input_schema: json!({
                "type": "object",
                "required": ["target_work_item_id", "action", "reason"],
                "properties": {
                    "target_work_item_id": { "type": "string" },
                    "action": { "type": "string", "enum": ["cancel", "rescope"] },
                    "reason": { "type": "string" },
                    "new_prompt": { "type": "string" },
                    "assigned_skills": { "type": "array", "items": { "type": "string" }, "maxItems": 3 },
                    "role_profile": { "type": "string", "enum": ["readonly-diag", "code-builder", "data-builder", "ci-builder", "issue-triage"] },
                    "require_critic": { "type": "boolean" }
                },
                "additionalProperties": false
            }),
        },
        OrcaWorkToolSpec {
            name: "orca_present_artifact",
            description: "Deterministically render a CSP-safe visual review artifact (decision_matrix, diff_story, ui, api, etl) from structured JSON and post a compact summary card in chat. Never accepts raw HTML or bot-authored diff lines.",
            read_only: false,
            input_schema: json!({
                "type": "object",
                "required": ["kind", "spec"],
                "properties": {
                    "work_item_id": { "type": "string" },
                    "bot_id": { "type": "string", "enum": ["lead", "worker", "ea"] },
                    "kind": { "type": "string", "enum": ["decision_matrix", "diff_story", "ui", "api", "etl"] },
                    "spec": { "type": "object" }
                },
                "additionalProperties": false
            }),
        },
    ]
}

pub fn is_read_only_tool(tool_name: &str) -> bool {
    orca_work_tool_specs()
        .into_iter()
        .find(|s| s.name == tool_name)
        .is_some_and(|s| s.read_only)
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
            if let Some(deps) = obj.get("depends_on").and_then(Value::as_array) {
                for dep in deps {
                    let s = dep
                        .as_str()
                        .ok_or_else(|| "depends_on entries must be string slugs".to_string())?;
                    orca_protocol::validate_slug(s)?;
                }
            }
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
        "orca_outbox_stage" => {
            let bot_id = obj
                .get("bot_id")
                .and_then(Value::as_str)
                .and_then(orca_protocol::BotId::from_str)
                .map(|b| b.as_str())
                .ok_or_else(|| "invalid or missing bot_id".to_string())?;
            let app_name = obj
                .get("app_name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing app_name".to_string())?;
            let target_type = obj
                .get("target_type")
                .and_then(Value::as_str)
                .filter(|s| {
                    matches!(
                        *s,
                        "jira_reply"
                            | "mr_note"
                            | "mr_create"
                            | "deploy_promote"
                            | "agent_dispatch"
                            | "ledger_write"
                    )
                })
                .ok_or_else(|| "invalid or missing target_type".to_string())?;
            let title = obj
                .get("title")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing title".to_string())?;
            let preview_md = obj
                .get("preview_md")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing preview_md".to_string())?;
            if let Some(wi) = obj.get("work_item_id").and_then(Value::as_str) {
                orca_protocol::validate_slug(wi)?;
            }
            let evidence_status = obj
                .get("evidence_status")
                .and_then(Value::as_str)
                .unwrap_or("partial_verified");
            if !matches!(
                evidence_status,
                "verified" | "partial_verified" | "not_verified"
            ) {
                return Err(format!("invalid evidence_status: {evidence_status}"));
            }
            let payload_json = match obj.get("payload_json") {
                Some(Value::String(s)) => s.clone(),
                Some(v) => serde_json::to_string(v).unwrap_or_else(|_| "{}".into()),
                None => "{}".into(),
            };
            let mut params = json!({
                "bot_id": bot_id,
                "app_name": app_name,
                "target_type": target_type,
                "title": title,
                "preview_md": preview_md,
                "payload_json": payload_json,
                "evidence_status": evidence_status,
            });
            for opt_key in ["project_id", "work_item_id", "target_ref", "likely_failure_point"] {
                if let Some(v) = obj.get(opt_key).and_then(Value::as_str) {
                    params[opt_key] = json!(v);
                }
            }
            Ok(OrcaWorkRpcCall {
                rpc_method: "outbox.create".into(),
                params,
            })
        }
        "orca_ask_human" => {
            let wi = obj
                .get("work_item_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing work_item_id".to_string())?;
            orca_protocol::validate_slug(wi)?;
            let bot_id = obj
                .get("bot_id")
                .and_then(Value::as_str)
                .and_then(orca_protocol::BotId::from_str)
                .map(|b| b.as_str())
                .ok_or_else(|| "invalid or missing bot_id".to_string())?;
            let question = obj
                .get("question")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing question".to_string())?;
            let mut params = json!({
                "work_item_id": wi,
                "bot_id": bot_id,
                "question": question,
            });
            if let Some(opts) = obj.get("options") {
                params["options"] = opts.clone();
            }
            if let Some(rec) = obj.get("recommended_option").and_then(Value::as_str) {
                params["recommended_option"] = json!(rec);
            }
            Ok(OrcaWorkRpcCall {
                rpc_method: "question.ask".into(),
                params,
            })
        }
        "orca_bot_ask" => {
            let target_bot = obj
                .get("target_bot")
                .and_then(Value::as_str)
                .and_then(orca_protocol::BotId::from_str)
                .map(|b| b.as_str())
                .ok_or_else(|| "invalid or missing target_bot".to_string())?;
            let question = obj
                .get("question")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing question".to_string())?;
            if let Some(wi) = obj.get("work_item_id").and_then(Value::as_str) {
                orca_protocol::validate_slug(wi)?;
            }
            if let Some(app_id) = obj.get("app_id").and_then(Value::as_str) {
                orca_protocol::validate_slug(app_id)?;
            }
            let mut params = json!({
                "target_bot": target_bot,
                "question": question,
            });
            for k in ["work_item_id", "caller_bot", "app_id"] {
                if let Some(v) = obj.get(k).and_then(Value::as_str) {
                    params[k] = json!(v);
                }
            }
            if let Some(refs) = obj.get("context_refs").and_then(Value::as_array) {
                params["context_refs"] = Value::Array(refs.iter().take(12).cloned().collect());
            }
            Ok(OrcaWorkRpcCall {
                rpc_method: "bot.consult".into(),
                params,
            })
        }
        "orca_skill_search" => {
            let q = obj
                .get("query")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing query".to_string())?;
            let limit = obj
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .clamp(1, 15);
            let mut params = json!({ "query": q, "limit": limit });
            if let Some(traits) = obj.get("traits").and_then(Value::as_array) {
                params["traits"] = Value::Array(traits.iter().take(12).cloned().collect());
            }
            if let Some(role) = obj.get("bot_role").and_then(Value::as_str) {
                orca_protocol::validate_slug(role)?;
                params["bot_role"] = json!(role);
            }
            Ok(OrcaWorkRpcCall {
                rpc_method: "skill.search".into(),
                params,
            })
        }
        "orca_skill_load" => {
            let skill_id = obj
                .get("skill_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing skill_id".to_string())?;
            orca_protocol::validate_slug(skill_id)?;
            let mut params = json!({ "skill_id": skill_id });
            for k in ["work_item_id", "bot_id"] {
                if let Some(v) = obj.get(k).and_then(Value::as_str) {
                    orca_protocol::validate_slug(v)?;
                    params[k] = json!(v);
                }
            }
            Ok(OrcaWorkRpcCall {
                rpc_method: "skill.load".into(),
                params,
            })
        }
        "orca_lead_overrule" => {
            let target_wi = obj
                .get("target_work_item_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing target_work_item_id".to_string())?;
            orca_protocol::validate_slug(target_wi)?;
            let action = obj
                .get("action")
                .and_then(Value::as_str)
                .filter(|s| matches!(*s, "cancel" | "rescope"))
                .ok_or_else(|| "invalid action (expected 'cancel' or 'rescope')".to_string())?;
            let reason = obj
                .get("reason")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| "missing reason".to_string())?;
            let mut params = json!({
                "target_work_item_id": target_wi,
                "action": action,
                "reason": reason,
            });
            if let Some(p) = obj.get("new_prompt").and_then(Value::as_str) {
                params["new_prompt"] = json!(p);
            }
            if let Some(skills) = obj.get("assigned_skills").and_then(Value::as_array) {
                if skills.len() > 3 {
                    return Err("assigned_skills allows at most 3 skills".into());
                }
                let mut valid = Vec::with_capacity(skills.len());
                for s in skills {
                    let id = s
                        .as_str()
                        .ok_or_else(|| "assigned_skills entries must be strings".to_string())?;
                    orca_protocol::validate_slug(id)?;
                    valid.push(json!(id));
                }
                params["assigned_skills"] = Value::Array(valid);
            }
            if let Some(prof) = obj.get("role_profile").and_then(Value::as_str) {
                if !matches!(
                    prof,
                    "readonly-diag"
                        | "code-builder"
                        | "data-builder"
                        | "ci-builder"
                        | "issue-triage"
                ) {
                    return Err(format!("invalid role_profile: {prof}"));
                }
                params["role_profile"] = json!(prof);
            }
            if let Some(req_c) = obj.get("require_critic").and_then(Value::as_bool) {
                params["require_critic"] = json!(req_c);
            }
            Ok(OrcaWorkRpcCall {
                rpc_method: "work_item.overrule".into(),
                params,
            })
        }
        "orca_present_artifact" => {
            let kind = obj
                .get("kind")
                .and_then(Value::as_str)
                .filter(|s| matches!(*s, "decision_matrix" | "diff_story" | "ui" | "api" | "etl"))
                .ok_or_else(|| "invalid or missing artifact kind".to_string())?;
            let spec = obj
                .get("spec")
                .filter(|v| v.is_object())
                .cloned()
                .ok_or_else(|| "missing spec object".to_string())?;
            let wi = obj
                .get("work_item_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "missing work_item_id".to_string())?;
            orca_protocol::validate_slug(wi)?;
            let bot_id = obj
                .get("bot_id")
                .and_then(Value::as_str)
                .and_then(orca_protocol::BotId::from_str)
                .map(|b| b.as_str())
                .ok_or_else(|| "invalid or missing bot_id".to_string())?;
            Ok(OrcaWorkRpcCall {
                rpc_method: "artifact.present".into(),
                params: json!({
                    "work_item_id": wi,
                    "bot_id": bot_id,
                    "kind": kind,
                    "spec": spec,
                }),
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
        assert_eq!(orca_work_tool_specs().len(), 13);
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

        // Outbox stage: validates bot/target_type/work_item_id and routes to outbox.create.
        let staged = translate_orca_work_tool(
            "orca_outbox_stage",
            json!({
                "bot_id": "app",
                "app_name": "billing-api",
                "work_item_id": "wi-123",
                "target_type": "mr_note",
                "title": "Post review summary",
                "preview_md": "All checks passed."
            }),
        )
        .unwrap();
        assert_eq!(staged.rpc_method, "outbox.create");
        assert_eq!(staged.params["evidence_status"], "partial_verified");
        assert!(translate_orca_work_tool(
            "orca_outbox_stage",
            json!({
                "bot_id": "app",
                "app_name": "billing-api",
                "target_type": "rm_rf",
                "title": "Bad",
                "preview_md": "Bad"
            }),
        )
        .is_err());
        assert!(translate_orca_work_tool(
            "orca_outbox_stage",
            json!({
                "bot_id": "app",
                "app_name": "billing-api",
                "work_item_id": "../escape",
                "target_type": "mr_note",
                "title": "Bad",
                "preview_md": "Bad"
            }),
        )
        .is_err());
    }
}
