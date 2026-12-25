use anyhow::Result;
use orca_mcp::{is_read_only_tool, orca_work_tool_specs, translate_orca_work_tool};
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

#[derive(Debug, Clone, Default)]
pub struct McpServeContext {
    pub work_item_id: Option<String>,
    pub bot_id: Option<String>,
    pub turn_token: Option<String>,
    pub read_only: bool,
    pub hop_depth: u32,
}

type RpcForwarder<'a> = Box<
    dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = Result<Value>> + Send>> + Send + Sync + 'a,
>;

/// Unconditionally binds active-turn identity fields (`parent_work_item_id`, `work_item_id`,
/// `bot_id`) so an untrusted LLM tool call cannot spoof another bot or reviewed parent item.
fn enforce_turn_context(tool_name: &str, args: &mut Value, ctx: &McpServeContext) {
    let Some(obj) = args.as_object_mut() else {
        return;
    };
    if let Some(wi) = ctx.work_item_id.as_deref().filter(|s| !s.trim().is_empty()) {
        if matches!(
            tool_name,
            "orca_knowledge_search"
                | "orca_outbox_stage"
                | "orca_ask_human"
                | "orca_bot_ask"
                | "orca_skill_load"
                | "orca_present_artifact"
        ) {
            obj.insert("work_item_id".into(), json!(wi));
        }
        if tool_name == "orca_handoff_emit" {
            obj.insert("parent_work_item_id".into(), json!(wi));
        }
    }
    if let Some(bot) = ctx.bot_id.as_deref().filter(|s| !s.trim().is_empty()) {
        if matches!(
            tool_name,
            "orca_knowledge_search"
                | "orca_outbox_stage"
                | "orca_ask_human"
                | "orca_skill_load"
                | "orca_present_artifact"
        ) {
            obj.insert("bot_id".into(), json!(bot));
        }
        if matches!(tool_name, "orca_bot_ask" | "orca_lead_overrule") {
            obj.insert("caller_bot".into(), json!(bot));
        }
    }
}

async fn handle_mcp_request(
    req: &Value,
    ctx: &McpServeContext,
    forwarder: &RpcForwarder<'_>,
) -> Option<Value> {
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");

    // JSON-RPC notifications (no `id`) receive no response.
    let id = id?;

    let response = match method {
        "initialize" => {
            let protocol_version = req
                .pointer("/params/protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("2024-11-05");
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": protocol_version,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "orca-work",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }
            })
        }
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => {
            let tools: Vec<Value> = orca_work_tool_specs()
                .into_iter()
                .filter(|spec| !ctx.read_only || spec.read_only)
                .map(|spec| {
                    json!({
                        "name": spec.name,
                        "description": spec.description,
                        "inputSchema": spec.input_schema,
                    })
                })
                .collect();
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tools }
            })
        }
        "tools/call" => {
            let tool_name = req
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            if ctx.read_only && !is_read_only_tool(tool_name) {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": format!("tool '{tool_name}' is blocked in read-only mode") }],
                        "isError": true
                    }
                }));
            }
            let mut arguments = req
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            enforce_turn_context(tool_name, &mut arguments, ctx);

            match translate_orca_work_tool(tool_name, arguments) {
                Ok(mut rpc) => {
                    if let Some(obj) = rpc.params.as_object_mut() {
                        if let Some(token) = ctx.turn_token.as_deref() {
                            obj.insert("_turn_token".into(), json!(token));
                        }
                        if let Some(wi) = ctx.work_item_id.as_deref() {
                            obj.insert("_turn_work_item_id".into(), json!(wi));
                        }
                        if let Some(bot) = ctx.bot_id.as_deref() {
                            obj.insert("_turn_bot_id".into(), json!(bot));
                        }
                        obj.insert("_hop_depth".into(), json!(ctx.hop_depth));
                    }
                    match forwarder(rpc.rpc_method, rpc.params).await {
                        Ok(result) => {
                            let text = serde_json::to_string_pretty(&result)
                                .unwrap_or_else(|_| result.to_string());
                            json!({
                                "jsonrpc": "2.0",
                                "id": id,
                                "result": {
                                    "content": [{ "type": "text", "text": text }],
                                    "isError": false
                                }
                            })
                        }
                        Err(err) => json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": format!("daemon error: {err}") }],
                                "isError": true
                            }
                        }),
                    }
                }
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": format!("invalid tool call: {err}") }],
                        "isError": true
                    }
                }),
            }
        }
        other => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("method not found: {other}")
            }
        }),
    };

    Some(response)
}

pub async fn serve_mcp_io<R, W>(
    reader: R,
    mut writer: W,
    ctx: McpServeContext,
    forwarder: RpcForwarder<'_>,
) -> Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut lines = reader.lines();
    while let Some(line) = lines.next_line().await? {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("parse error: {err}") }
                });
                let mut out = serde_json::to_string(&resp)?;
                out.push('\n');
                writer.write_all(out.as_bytes()).await?;
                writer.flush().await?;
                continue;
            }
        };
        if let Some(resp) = handle_mcp_request(&parsed, &ctx, &forwarder).await {
            let mut out = serde_json::to_string(&resp)?;
            out.push('\n');
            writer.write_all(out.as_bytes()).await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

pub async fn serve_mcp_stdio(endpoint: String, ctx: McpServeContext) -> Result<()> {
    let reader = BufReader::new(tokio::io::stdin());
    let writer = tokio::io::stdout();
    let forwarder: RpcForwarder<'_> = Box::new(move |method, params| {
        let ep = endpoint.clone();
        Box::pin(async move { crate::call_daemon(&ep, &method, params).await })
    });
    serve_mcp_io(reader, writer, ctx, forwarder).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn mcp_serve_enforces_turn_identity_and_read_only_mode() {
        let seen: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_cb = Arc::clone(&seen);
        let forwarder: RpcForwarder<'_> = Box::new(move |method, params| {
            let seen_inner = Arc::clone(&seen_cb);
            Box::pin(async move {
                seen_inner.lock().unwrap().push((method, params));
                Ok(json!({ "ok": true, "entries": [] }))
            })
        });

        // Writer turn: LLM attempts to spoof parent_work_item_id and bot_id.
        let input = [
            json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2024-11-05" } }).to_string(),
            json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
            json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string(),
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "orca_handoff_emit",
                    "arguments": {
                        "parent_work_item_id": "spoofed-reviewed-item",
                        "app_id": "billing-api",
                        "app_kind": "service",
                        "owner_bot": "worker",
                        "dedupe_key": "k1",
                        "title": "Child task"
                    }
                }
            }).to_string(),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {
                    "name": "orca_outbox_stage",
                    "arguments": {
                        "bot_id": "lead",
                        "work_item_id": "spoofed-wi",
                        "app_name": "billing-api",
                        "target_type": "mr_note",
                        "title": "Note",
                        "preview_md": "Preview"
                    }
                }
            }).to_string(),
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": { "name": "orca_drop_db", "arguments": {} }
            }).to_string(),
        ]
        .join("\n")
            + "\n";

        let mut output = Vec::new();
        let ctx = McpServeContext {
            work_item_id: Some("wi-real-99".into()),
            bot_id: Some("worker".into()),
            turn_token: Some("hmac-tok-1".into()),
            read_only: false,
            hop_depth: 0,
        };
        serve_mcp_io(BufReader::new(input.as_bytes()), &mut output, ctx, forwarder)
            .await
            .unwrap();

        let responses: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(responses.len(), 5);
        assert_eq!(responses[0]["result"]["serverInfo"]["name"], "orca-work");
        assert_eq!(responses[1]["result"]["tools"].as_array().unwrap().len(), 13);
        assert_eq!(responses[2]["result"]["isError"], false);
        assert_eq!(responses[3]["result"]["isError"], false);
        assert_eq!(responses[4]["result"]["isError"], true);

        let recorded = seen.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        // Spoofed parent_work_item_id MUST be overwritten with active turn wi-real-99.
        assert_eq!(recorded[0].0, "work_item.enqueue");
        assert_eq!(recorded[0].1["parent_work_item_id"], "wi-real-99");
        assert_eq!(recorded[0].1["_turn_token"], "hmac-tok-1");
        // Spoofed bot_id and work_item_id MUST be overwritten with active turn context.
        assert_eq!(recorded[1].0, "outbox.create");
        assert_eq!(recorded[1].1["bot_id"], "worker");
        assert_eq!(recorded[1].1["work_item_id"], "wi-real-99");

        // Read-only (Critic) mode hides & blocks mutating tools.
        let ro_forwarder: RpcForwarder<'_> = Box::new(|_, _| Box::pin(async { Ok(json!({})) }));
        let ro_input = [
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }).to_string(),
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "orca_outbox_stage",
                    "arguments": {
                        "app_name": "billing-api",
                        "target_type": "mr_note",
                        "title": "Blocked",
                        "preview_md": "Blocked"
                    }
                }
            }).to_string(),
        ]
        .join("\n")
            + "\n";
        let mut ro_out = Vec::new();
        let ro_ctx = McpServeContext {
            work_item_id: Some("wi-real-99".into()),
            bot_id: Some("worker".into()),
            turn_token: Some("hmac-tok-1".into()),
            read_only: true,
            hop_depth: 1,
        };
        serve_mcp_io(BufReader::new(ro_input.as_bytes()), &mut ro_out, ro_ctx, ro_forwarder)
            .await
            .unwrap();
        let ro_resps: Vec<Value> = String::from_utf8(ro_out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(ro_resps[0]["result"]["tools"].as_array().unwrap().len(), 8);
        assert_eq!(ro_resps[1]["result"]["isError"], true);
    }
}
