use crate::dispatch::{handle_rpc, DaemonState};
use anyhow::Result;
use orca_protocol::{
    RpcRequest, RpcResponse, SubscribeParams, SubscriptionFilter, UnsubscribeParams,
};
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc, Mutex};
use tracing::{debug, error, info};

const WRITER_CHANNEL_CAPACITY: usize = 512;

pub async fn serve_connection<S>(stream: S, state: Arc<DaemonState>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (read_half, mut write_half) = tokio::io::split(stream);
    let (writer_tx, mut writer_rx) = mpsc::channel::<String>(WRITER_CHANNEL_CAPACITY);

    // Dedicated writer task serializing all RpcResponse and RpcNotification frames.
    let writer_task = tokio::spawn(async move {
        while let Some(mut line) = writer_rx.recv().await {
            if !line.ends_with('\n') {
                line.push('\n');
            }
            if write_half.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            if write_half.flush().await.is_err() {
                break;
            }
        }
    });

    let filter = Arc::new(Mutex::new(SubscriptionFilter::default()));

    // EventBus fan-out task for this connection's subscriptions.
    let mut event_rx = state.event_bus.subscribe();
    let fanout_filter = Arc::clone(&filter);
    let fanout_writer = writer_tx.clone();
    let fanout_task = tokio::spawn(async move {
        loop {
            match event_rx.recv().await {
                Ok(notif) => {
                    let matched = fanout_filter.lock().await.matches(&notif);
                    if !matched {
                        continue;
                    }
                    let rpc_notif = notif.to_rpc_notification();
                    let Ok(line) = serde_json::to_string(&rpc_notif) else {
                        continue;
                    };
                    if notif.is_droppable() {
                        // Drop stale pty.output frames rather than stalling slow subscribers.
                        let _ = fanout_writer.try_send(line);
                    } else if fanout_writer.send(line).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    debug!("rpc subscriber lagged by {skipped} notifications");
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    // Reader loop: handles rpc.subscribe/unsubscribe locally and spawns all other requests
    // concurrently so long-running turns (session.prompt) never block session.reply/cancel.
    let mut lines = BufReader::new(read_half).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        let req = match serde_json::from_str::<RpcRequest>(&line) {
            Ok(req) => req,
            Err(e) => {
                let resp = RpcResponse::err(Value::Null, -32700, format!("parse error: {e}"));
                if let Ok(payload) = serde_json::to_string(&resp) {
                    let _ = writer_tx.send(payload).await;
                }
                continue;
            }
        };

        if req.method == "rpc.subscribe" {
            let resp = match serde_json::from_value::<SubscribeParams>(req.params) {
                Ok(sub) => {
                    let mut guard = filter.lock().await;
                    guard.subscribe(sub.topics, sub.filters);
                    let topics = guard.active_topics();
                    RpcResponse::ok(
                        req.id,
                        json!({
                            "subscribed": true,
                            "topics": topics,
                            "server_seq": state.event_bus.current_seq(),
                        }),
                    )
                }
                Err(e) => RpcResponse::err(req.id, -32602, format!("invalid subscribe params: {e}")),
            };
            if let Ok(payload) = serde_json::to_string(&resp) {
                let _ = writer_tx.send(payload).await;
            }
            continue;
        }

        if req.method == "rpc.unsubscribe" {
            let resp = match serde_json::from_value::<UnsubscribeParams>(req.params) {
                Ok(unsub) => {
                    let mut guard = filter.lock().await;
                    guard.unsubscribe(&unsub.topics);
                    RpcResponse::ok(req.id, json!({ "unsubscribed": true }))
                }
                Err(e) => {
                    RpcResponse::err(req.id, -32602, format!("invalid unsubscribe params: {e}"))
                }
            };
            if let Ok(payload) = serde_json::to_string(&resp) {
                let _ = writer_tx.send(payload).await;
            }
            continue;
        }

        let st = Arc::clone(&state);
        let tx = writer_tx.clone();
        tokio::spawn(async move {
            let resp = handle_rpc(&st, req).await;
            if let Ok(payload) = serde_json::to_string(&resp) {
                let _ = tx.send(payload).await;
            }
        });
    }

    fanout_task.abort();
    drop(writer_tx);
    let _ = writer_task.await;
}

#[cfg(windows)]
pub async fn run_rpc_server(state: Arc<DaemonState>) -> Result<()> {
    use tokio::net::windows::named_pipe::ServerOptions;

    info!(
        "orca-daemon listening on Windows Named Pipe {}",
        state.endpoint
    );
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&state.endpoint)?;

    loop {
        tokio::select! {
            _ = state.shutdown.notified() => {
                info!("orca-daemon shutting down");
                break;
            }
            res = server.connect() => {
                if let Err(e) = res {
                    error!("named pipe accept error: {e}");
                    continue;
                }
                let connected = server;
                server = ServerOptions::new()
                    .reject_remote_clients(true)
                    .create(&state.endpoint)?;
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    serve_connection(connected, st).await;
                });
            }
        }
    }
    Ok(())
}

#[cfg(not(windows))]
pub async fn run_rpc_server(state: Arc<DaemonState>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::UnixListener;

    let _ = std::fs::remove_file(&state.endpoint);
    let listener = UnixListener::bind(&state.endpoint)?;
    std::fs::set_permissions(&state.endpoint, std::fs::Permissions::from_mode(0o600))?;
    info!("orca-daemon listening on Unix socket {}", state.endpoint);

    loop {
        tokio::select! {
            _ = state.shutdown.notified() => {
                info!("orca-daemon shutting down");
                break;
            }
            res = listener.accept() => {
                match res {
                    Ok((stream, _)) => {
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            serve_connection(stream, st).await;
                        });
                    }
                    Err(e) => error!("unix socket accept error: {e}"),
                }
            }
        }
    }
    let _ = std::fs::remove_file(&state.endpoint);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::spawn_acp_event_pump;
    use crate::events::EventBus;
    use crate::watchers::WorktreeWatcherRegistry;
    use orca_acp::{
        AcpLaunchOptions, AcpTransportSession, CompactionConfig, IdleCompactionController,
    };
    use orca_mcp::SharedMcpHost;
    use orca_protocol::{
        AgentKind, AgentSessionRecord, PermissionMode, ProjectConfig, ProjectRecord, WorktreeKind,
        WorktreeRecord,
    };
    use orca_pty::PtyHost;
    use orca_storage::{CoreDb, IndexDb};
    use std::collections::{BTreeMap, HashMap};
    use std::time::Duration;
    use tempfile::tempdir;
    use tokio::sync::Notify;

    #[tokio::test]
    async fn duplex_connection_handles_concurrent_prompt_push_and_reply_without_deadlock() {
        let dir = tempdir().unwrap();
        let script = dir.path().join("mock-acp-approval.mjs");
        std::fs::write(
            &script,
            r#"
import readline from 'node:readline';
const rl = readline.createInterface({ input: process.stdin });
let pendingPromptId = null;
rl.on('line', (line) => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: 1 } }));
  } else if (msg.method === 'session/new') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { sessionId: 'nat-duplex' } }));
  } else if (msg.method === 'session/set_config_option') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { ok: true } }));
  } else if (msg.method === 'session/prompt') {
    pendingPromptId = msg.id;
    // Ask client for permission BEFORE completing session/prompt
    console.log(JSON.stringify({ jsonrpc: '2.0', id: 'perm-1', method: 'session/request_permission', params: { tool: 'run_shell' } }));
  } else if (msg.id === 'perm-1' && msg.result) {
    // Permission received! Now complete the in-flight session/prompt
    console.log(JSON.stringify({ jsonrpc: '2.0', id: pendingPromptId, result: { stopReason: 'end_turn', decision: msg.result.decision } }));
  }
});
"#,
        )
        .unwrap();

        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        core_db
            .upsert_project(&ProjectRecord {
                id: "p1".into(),
                name: "demo".into(),
                root_path: dir.path().to_string_lossy().into_owned(),
                config: ProjectConfig::default(),
                updated_at: 1,
            })
            .unwrap();
        core_db
            .upsert_worktree(&WorktreeRecord {
                id: "wt1".into(),
                project_id: "p1".into(),
                kind: WorktreeKind::Folder,
                path: dir.path().to_string_lossy().into_owned(),
                branch: None,
                members: vec![],
                archived_at: None,
                created_at: 1,
            })
            .unwrap();

        let state = Arc::new(DaemonState {
            endpoint: "duplex-test".into(),
            core_db,
            index_db,
            pty_host: PtyHost::new(dir.path().join("sb")),
            active_sessions: Mutex::new(HashMap::new()),
            compaction: Mutex::new(IdleCompactionController::new(CompactionConfig::default())),
            scheduler: Mutex::new(crate::scheduler_loop::SchedulerRuntime::new(
                crate::scheduler_loop::SchedulerConfig::default(),
            )),
            event_bus: EventBus::new(),
            mcp_host: SharedMcpHost::new(),
            pending_prompts: Mutex::new(HashMap::new()),
            brain_observers: Mutex::new(HashMap::new()),
            watchers: WorktreeWatcherRegistry::new(),
            self_writes: Arc::new(orca_workspace::fs_ops::SelfWriteRegistry::new()),
            ledger_dir: crate::ledger::resolve_ledger_dir(),
            hmac_secret: b"secret".to_vec(),
            consult_semaphores: [
                Arc::new(tokio::sync::Semaphore::new(2)),
                Arc::new(tokio::sync::Semaphore::new(2)),
            ],
            consult_counts: Mutex::new(HashMap::new()),
            acp_pool: Arc::new(orca_acp::WarmAcpPool::default()),
            suspended_sessions: Arc::new(orca_acp::SuspendedSessionRegistry::default()),
            first_mate: Arc::new(crate::first_mate::FirstMateRuntime::disabled()),
            ui_capability_token: None,
            v2: Arc::new(crate::v2_rpc::V2Runtime::init(dir.path(), dir.path(), &dir.path().join("ledger")).unwrap()),
            shutdown: Arc::new(Notify::new()),
        });

        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let acp = AcpTransportSession::start(
            AcpLaunchOptions {
                session_id: "sess-duplex".into(),
                agent: AgentKind::Copilot,
                cwd: dir.path().to_path_buf(),
                additional_dirs: vec![],
                skill_dirs: vec![],
                permission_mode: PermissionMode::Ask,
                model: None,
                effort: None,
                context_window: None,
                instructions_text: None,
                resume_native_id: None,
                project_env: BTreeMap::new(),
                mcp_servers: vec![],
                require_pinned_model: false,
                pool_role: None,
                bot_role: None,
                tool_profile: None,
                available_tools: vec![],
                command_override: Some((
                    "node".into(),
                    vec![script.to_string_lossy().into_owned()],
                )),
            },
            ev_tx,
        )
        .await
        .unwrap();

        state
            .core_db
            .upsert_agent_session(&AgentSessionRecord {
                id: "sess-duplex".into(),
                project_id: "p1".into(),
                worktree_id: "wt1".into(),
                agent_kind: AgentKind::Copilot,
                native_session_id: Some(acp.native_session_id.clone()),
                model: None,
                permission_mode: PermissionMode::Ask,
                context_epoch: 1,
                compaction_deadline_at: None,
                last_usage: None,
                status: "live".into(),
                created_at: 1,
                updated_at: 1,
            })
            .unwrap();
        state
            .active_sessions
            .lock()
            .await
            .insert("sess-duplex".into(), Arc::clone(&acp));
        spawn_acp_event_pump(Arc::clone(&state), "sess-duplex".into(), ev_rx);

        let (client_io, server_io) = tokio::io::duplex(64 * 1024);
        let server_state = Arc::clone(&state);
        tokio::spawn(async move {
            serve_connection(server_io, server_state).await;
        });

        let (cr, mut cw) = tokio::io::split(client_io);
        let mut lines = BufReader::new(cr).lines();

        // 1. Subscribe to acp.prompt_request on this single persistent connection
        let sub_req = RpcRequest::new(
            1,
            "rpc.subscribe",
            json!({ "topics": ["acp.prompt_request"], "filters": { "session_ids": ["sess-duplex"] } }),
        );
        cw.write_all(format!("{}\n", serde_json::to_string(&sub_req).unwrap()).as_bytes())
            .await
            .unwrap();
        let sub_resp_line = lines.next_line().await.unwrap().unwrap();
        let sub_resp: RpcResponse = serde_json::from_str(&sub_resp_line).unwrap();
        assert_eq!(sub_resp.result.unwrap()["subscribed"], json!(true));

        // 2. Send long-running session.prompt (id=2); it will block until we send session.reply!
        let prompt_req = RpcRequest::new(
            2,
            "session.prompt",
            json!({ "session_id": "sess-duplex", "text": "run shell" }),
        );
        cw.write_all(format!("{}\n", serde_json::to_string(&prompt_req).unwrap()).as_bytes())
            .await
            .unwrap();

        // 3. Receive pushed acp.prompt_request notification while session.prompt is still in flight
        let notif_line = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
            .await
            .expect("timed out waiting for acp.prompt_request")
            .unwrap()
            .unwrap();
        let notif_val: Value = serde_json::from_str(&notif_line).unwrap();
        assert_eq!(notif_val["method"], json!("acp.prompt_request"));
        assert_eq!(notif_val["params"]["request_id"], json!("perm-1"));

        // 4. Send session.reply (id=3) on the SAME connection while session.prompt (id=2) is in flight!
        let reply_req = RpcRequest::new(
            3,
            "session.reply",
            json!({
                "session_id": "sess-duplex",
                "request_id": "perm-1",
                "decision": "allow_once",
            }),
        );
        cw.write_all(format!("{}\n", serde_json::to_string(&reply_req).unwrap()).as_bytes())
            .await
            .unwrap();

        // 5. Collect both id=3 (session.reply) and id=2 (session.prompt) responses
        let mut got_reply = false;
        let mut got_prompt = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while !(got_reply && got_prompt) {
            let line = tokio::time::timeout_at(deadline, lines.next_line())
                .await
                .expect("deadlock waiting for concurrent responses")
                .unwrap()
                .unwrap();
            let val: Value = serde_json::from_str(&line).unwrap();
            if val.get("id") == Some(&json!(3)) {
                assert_eq!(val["result"]["replied"], json!(true));
                got_reply = true;
            } else if val.get("id") == Some(&json!(2)) {
                assert_eq!(val["result"]["result"]["decision"], json!("allow_once"));
                got_prompt = true;
            }
        }

        acp.close().await.unwrap();
    }
}
