use anyhow::Result;
use serde_json::{json, Value};
use std::future::Future;
use std::pin::Pin;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

type RpcForwarder<'a> = Box<
    dyn Fn(String, Value) -> Pin<Box<dyn Future<Output = Result<Value>> + Send>> + Send + Sync + 'a,
>;

fn memory_tool_specs() -> Vec<Value> {
    vec![
        json!({
            "name": "orca_memory_search",
            "description": "Search verified Orca project memory, scar-tissue recoveries, and pinned invariants (returns compact skeleton facts with verbatim quotes and evidence refs).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Search terms or error signature" },
                    "project_name": { "type": "string", "description": "Optional project name or folder slug to scope results" },
                    "limit": { "type": "integer", "default": 5, "minimum": 1, "maximum": 20 }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "orca_state_get",
            "description": "Retrieve the active project Working State capsule (STATE.md): active goal, verified on-disk output file paths & sizes, recent blockers, and resume next step.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_name": { "type": "string", "description": "Project name or folder basename (e.g. localLLM, orca-slim)" },
                    "project_id": { "type": "string", "description": "Optional registered Orca project UUID" }
                }
            }
        }),
        json!({
            "name": "orca_vault_search",
            "description": "Full-text FTS5 search across past Copilot CLI and Orca Chat session transcripts.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "FTS5 search query" },
                    "project_id": { "type": "string", "description": "Optional project filter" },
                    "limit": { "type": "integer", "default": 10, "minimum": 1, "maximum": 30 }
                },
                "required": ["query"]
            }
        }),
        json!({
            "name": "orca_memory_capture",
            "description": "Stage a quote-gated project decision, scar-tissue fix, or convention into Orca Memory. Requires a verbatim supporting quote (>=16 chars).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_name": { "type": "string", "description": "Project name or 'global'" },
                    "title": { "type": "string", "description": "Concise 1-sentence rule or lesson" },
                    "quote": { "type": "string", "description": "Verbatim supporting quote or error output (>=16 chars)" },
                    "kind": { "type": "string", "enum": ["pattern", "anti_pattern", "ruling", "judgment"], "default": "pattern" }
                },
                "required": ["project_name", "title", "quote"]
            }
        }),
    ]
}

fn translate_memory_tool(tool_name: &str, args: Value) -> Result<(String, Value), String> {
    match tool_name {
        "orca_memory_search" => Ok(("memory.search".into(), args)),
        "orca_state_get" => Ok(("memory.state_get".into(), args)),
        "orca_vault_search" => Ok(("vault.search".into(), args)),
        "orca_memory_capture" => Ok(("memory.capture".into(), args)),
        other => Err(format!("unknown orca-memory tool: {other}")),
    }
}

async fn handle_request(req: &Value, forwarder: &RpcForwarder<'_>) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");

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
                        "name": "orca-memory",
                        "version": env!("CARGO_PKG_VERSION"),
                    }
                }
            })
        }
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "tools": memory_tool_specs() }
        }),
        "tools/call" => {
            let tool_name = req
                .pointer("/params/name")
                .and_then(Value::as_str)
                .unwrap_or("");
            let args = req
                .pointer("/params/arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match translate_memory_tool(tool_name, args) {
                Ok((rpc_method, rpc_params)) => match forwarder(rpc_method, rpc_params).await {
                    Ok(res) => {
                        let text = serde_json::to_string_pretty(&res)
                            .unwrap_or_else(|_| res.to_string());
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": text }],
                                "isError": false
                            }
                        })
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let label = if msg.starts_with("RPC error ") {
                            format!("orca-memory query error: {msg}")
                        } else {
                            format!("orca-daemon unavailable: {msg}")
                        };
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "content": [{ "type": "text", "text": label }],
                                "isError": true
                            }
                        })
                    }
                },
                Err(err) => json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": err }],
                        "isError": true
                    }
                }),
            }
        }
        other => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("method not found: {other}") }
        }),
    };

    Some(response)
}

pub async fn serve_memory_mcp_io<R, W>(
    reader: R,
    mut writer: W,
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
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(resp) = handle_request(&req, &forwarder).await {
            let mut out = serde_json::to_string(&resp)?;
            out.push('\n');
            writer.write_all(out.as_bytes()).await?;
            writer.flush().await?;
        }
    }
    Ok(())
}

pub async fn serve_memory_mcp_stdio(endpoint: String) -> Result<()> {
    let stdin = BufReader::new(tokio::io::stdin());
    let stdout = tokio::io::stdout();
    let forwarder: RpcForwarder<'_> = Box::new(move |method: String, params: Value| {
        let ep = endpoint.clone();
        Box::pin(async move { crate::call_daemon(&ep, &method, params).await })
    });
    serve_memory_mcp_io(stdin, stdout, forwarder).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mcp_memory_lists_and_routes_tools_over_stdio() {
        let input = concat!(
            "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"protocolVersion\":\"2024-11-05\"}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\",\"params\":{}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/call\",\"params\":{\"name\":\"orca_state_get\",\"arguments\":{\"project_name\":\"localLLM\"}}}\n"
        );
        let mut output = Vec::new();
        let forwarder: RpcForwarder<'_> = Box::new(|method, params| {
            Box::pin(async move { Ok(json!({ "method": method, "params": params })) })
        });
        serve_memory_mcp_io(BufReader::new(input.as_bytes()), &mut output, forwarder)
            .await
            .unwrap();
        let lines: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0]["result"]["serverInfo"]["name"], "orca-memory");
        assert_eq!(lines[1]["result"]["tools"].as_array().unwrap().len(), 4);
        assert_eq!(lines[2]["result"]["isError"], false);
        assert!(lines[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("memory.state_get"));
    }
}
