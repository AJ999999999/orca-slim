mod eval_cmds;
mod git_cmds;
mod mcp_memory;
mod mcp_serve;
mod phase4_cmds;
mod stream;

use anyhow::{anyhow, Result};
use clap::{Parser, Subcommand};
use eval_cmds::{
    bot_action_to_rpc, eval_action_to_rpc, review_action_to_rpc, work_item_action_to_rpc,
    BotAction, EvalAction, ReviewAction, WorkItemAction,
};
use git_cmds::{
    diff_comment_action_to_rpc, git_action_to_rpc, hooks_action_to_rpc, DiffCommentAction,
    GitAction, HooksAction,
};
use orca_protocol::{default_rpc_endpoint, RpcRequest, RpcResponse, SubscriptionFilters};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

#[derive(Debug, Parser)]
#[command(name = "orca", about = "Orca Slim CLI client")]
struct Cli {
    #[arg(long, global = true)]
    endpoint: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    Health,
    Shutdown,
    Project {
        #[command(subcommand)]
        action: ProjectAction,
    },
    Worktree {
        #[command(subcommand)]
        action: WorktreeAction,
    },
    Pty {
        #[command(subcommand)]
        action: PtyAction,
    },
    Vault {
        #[command(subcommand)]
        action: VaultAction,
    },
    Session {
        #[command(subcommand)]
        action: SessionAction,
    },
    Brief {
        dispatch_id: String,
        #[arg(long)]
        nonce: String,
    },
    Insights {
        #[command(subcommand)]
        action: InsightsAction,
    },
    Stream {
        #[arg(long, default_value = "acp.event")]
        topics: Vec<String>,
        #[arg(long)]
        pty_id: Option<String>,
        #[arg(long)]
        session_id: Option<String>,
        #[arg(long)]
        worktree_id: Option<String>,
        #[arg(long)]
        run_id: Option<String>,
    },
    Git {
        #[command(subcommand)]
        action: GitAction,
    },
    Hooks {
        #[command(subcommand)]
        action: HooksAction,
    },
    DiffComment {
        #[command(subcommand)]
        action: DiffCommentAction,
    },
    Eval {
        #[command(subcommand)]
        action: EvalAction,
    },
    WorkItem {
        #[command(subcommand)]
        action: WorkItemAction,
    },
    Bot {
        #[command(subcommand)]
        action: BotAction,
    },
    Review {
        #[command(subcommand)]
        action: ReviewAction,
    },
    ChaosDrill,
    /// Deterministically rebuild orca-core.db (v2_* tables) from append-only projects/*/events.jsonl.
    RebuildDb {
        #[arg(long)]
        data_dir: Option<std::path::PathBuf>,
    },
    CleanupAudit {
        #[arg(long, default_value = ".")]
        root: std::path::PathBuf,
    },
    /// Run the built-in `orca-memory` stdio MCP server bridge for Copilot CLI & Orca Chat.
    McpMemory,
    /// Manage Orca's Experience Compiler (harvest, consolidate, Copilot MCP sync).
    Memory {
        #[command(subcommand)]
        action: MemoryAction,
    },
    /// Run the built-in `orca-work` stdio MCP server bridge to orca-daemon.
    McpServe {
        #[arg(long)]
        work_item_id: Option<String>,
        #[arg(long)]
        bot_id: Option<String>,
        #[arg(long)]
        turn_token: Option<String>,
        /// Restrict advertised and callable MCP tools to read-only tools (used for Critic turns).
        #[arg(long, default_value_t = false)]
        read_only: bool,
        /// Peer consult hop depth propagated by daemon (max 2).
        #[arg(long, default_value_t = 0)]
        hop_depth: u32,
    },
}

#[derive(Debug, Subcommand)]
enum MemoryAction {
    Harvest,
    Consolidate {
        #[arg(long)]
        project_id: Option<String>,
    },
    SyncCopilotMcp,
    State {
        #[arg(long)]
        project_name: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ProjectAction {
    Register {
        #[arg(long)]
        name: String,
        #[arg(long)]
        root: String,
    },
    List,
}

#[derive(Debug, Subcommand)]
enum WorktreeAction {
    Create {
        #[arg(long)]
        project_id: String,
        #[arg(long)]
        branch: String,
        #[arg(long)]
        path: String,
        #[arg(long)]
        base: Option<String>,
    },
    List {
        #[arg(long)]
        project_id: Option<String>,
    },
    Archive {
        #[arg(long)]
        id: String,
        #[arg(long)]
        wsl_distro: Option<String>,
    },
    Remove {
        #[arg(long)]
        id: String,
        #[arg(long)]
        force: bool,
    },
}

#[derive(Debug, Subcommand)]
enum PtyAction {
    Spawn {
        #[arg(long)]
        cwd: String,
        #[arg(long)]
        shell: Option<String>,
        #[arg(long)]
        worktree_id: Option<String>,
    },
    Write {
        #[arg(long)]
        id: String,
        #[arg(long)]
        data: String,
    },
    Snapshot {
        #[arg(long)]
        id: String,
    },
    List,
    Kill {
        #[arg(long)]
        id: String,
    },
}

#[derive(Debug, Subcommand)]
enum VaultAction {
    Search {
        query: String,
        #[arg(long)]
        project_id: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long)]
        cursor: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum InsightsAction {
    Distill {
        #[arg(long)]
        project_id: String,
        #[arg(long)]
        text: String,
    },
    Query {
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        project_id: Option<String>,
        #[arg(long, default_value_t = 2000)]
        max_tokens: i64,
    },
}

#[derive(Debug, Subcommand)]
enum SessionAction {
    Start {
        #[arg(long)]
        project_id: String,
        #[arg(long)]
        worktree_id: String,
        /// copilot | antigravity
        #[arg(long)]
        agent: String,
        #[arg(long, default_value = "auto")]
        permission_mode: String,
    },
    Prompt {
        #[arg(long)]
        session_id: String,
        #[arg(long)]
        text: String,
    },
    List {
        #[arg(long)]
        worktree_id: Option<String>,
    },
    Events {
        #[arg(long)]
        session_id: String,
        #[arg(long, default_value_t = 0)]
        since_seq: i64,
    },
    Checkpoints {
        #[arg(long)]
        session_id: String,
    },
    Close {
        #[arg(long)]
        session_id: String,
    },
}

async fn send_rpc_on_stream<S>(stream: S, req: &RpcRequest) -> Result<RpcResponse>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (r, mut w) = tokio::io::split(stream);
    let mut line = serde_json::to_string(req)?;
    line.push('\n');
    w.write_all(line.as_bytes()).await?;
    w.flush().await?;

    let mut reader = BufReader::new(r);
    let mut resp_line = String::new();
    reader.read_line(&mut resp_line).await?;
    if resp_line.trim().is_empty() {
        return Err(anyhow!("daemon closed connection without response"));
    }
    Ok(serde_json::from_str(&resp_line)?)
}

async fn call_daemon(endpoint: &str, method: &str, params: Value) -> Result<Value> {
    let cap_token = std::env::var("ORCA_UI_CAPABILITY_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let req = RpcRequest::new(1, method, params).with_cap_token(cap_token);
    let resp = {
        #[cfg(windows)]
        {
            use tokio::net::windows::named_pipe::ClientOptions;
            let mut attempt: u32 = 0;
            let client = loop {
                match ClientOptions::new().open(endpoint) {
                    Ok(c) => break c,
                    Err(e) if e.raw_os_error() == Some(231) && attempt < 10 => {
                        attempt += 1;
                        let delay_ms = (20 * u64::from(attempt)).min(150);
                        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
                    }
                    Err(e) => return Err(e.into()),
                }
            };
            send_rpc_on_stream(client, &req).await?
        }
        #[cfg(not(windows))]
        {
            use tokio::net::UnixStream;
            let stream = UnixStream::connect(endpoint).await?;
            send_rpc_on_stream(stream, &req).await?
        }
    };

    if let Some(err) = resp.error {
        return Err(anyhow!("RPC error {}: {}", err.code, err.message));
    }
    Ok(resp.result.unwrap_or(Value::Null))
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint = cli.endpoint.unwrap_or_else(default_rpc_endpoint);

    if let Commands::Stream {
        topics,
        pty_id,
        session_id,
        worktree_id,
        run_id,
    } = cli.command
    {
        let filters = SubscriptionFilters {
            pty_ids: pty_id.map(|id| vec![id]),
            session_ids: session_id.map(|id| vec![id]),
            worktree_ids: worktree_id.map(|id| vec![id]),
            run_ids: run_id.map(|id| vec![id]),
            work_item_ids: vec![],
        };
        return stream::stream_notifications(&endpoint, topics, filters).await;
    }

    if let Commands::CleanupAudit { root } = cli.command {
        let report = phase4_cmds::run_cleanup_audit(&root)?;
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }

    if let Commands::RebuildDb { data_dir } = cli.command {
        if let Ok(res) = call_daemon(&endpoint, "v2.store.rebuild", json!({})).await {
            println!("{}", serde_json::to_string_pretty(&res)?);
            return Ok(());
        }
        let exe_name = if cfg!(windows) { "orca-daemon.exe" } else { "orca-daemon" };
        let sibling = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(exe_name)))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| std::path::PathBuf::from(exe_name));
        let mut cmd = std::process::Command::new(sibling);
        cmd.arg("--rebuild-db");
        if let Some(dir) = data_dir {
            cmd.arg("--data-dir").arg(dir);
        }
        let out = cmd.output()?;
        if !out.status.success() {
            return Err(anyhow!(
                "orca-daemon --rebuild-db failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        print!("{}", String::from_utf8_lossy(&out.stdout));
        return Ok(());
    }

    if let Commands::McpMemory = cli.command {
        return mcp_memory::serve_memory_mcp_stdio(endpoint).await;
    }

    if let Commands::McpServe {
        work_item_id,
        bot_id,
        turn_token,
        read_only,
        hop_depth,
    } = cli.command
    {
        return mcp_serve::serve_mcp_stdio(
            endpoint,
            mcp_serve::McpServeContext {
                work_item_id,
                bot_id,
                turn_token,
                read_only,
                hop_depth,
            },
        )
        .await;
    }

    let (method, params) = match cli.command {
        Commands::Stream { .. }
        | Commands::CleanupAudit { .. }
        | Commands::RebuildDb { .. }
        | Commands::McpServe { .. }
        | Commands::McpMemory => {
            unreachable!()
        }
        Commands::Memory { action } => match action {
            MemoryAction::Harvest => ("memory.harvest", json!({})),
            MemoryAction::Consolidate { project_id } => (
                "memory.consolidate",
                json!({ "project_id": project_id }),
            ),
            MemoryAction::SyncCopilotMcp => ("memory.sync_copilot_mcp", json!({})),
            MemoryAction::State { project_name } => (
                "memory.state_get",
                json!({ "project_name": project_name }),
            ),
        },
        Commands::ChaosDrill => ("governance.chaos_drill", json!({})),
        Commands::Git { action } => git_action_to_rpc(action),
        Commands::Hooks { action } => hooks_action_to_rpc(action),
        Commands::DiffComment { action } => diff_comment_action_to_rpc(action),
        Commands::Eval { action } => eval_action_to_rpc(action),
        Commands::WorkItem { action } => work_item_action_to_rpc(action),
        Commands::Bot { action } => bot_action_to_rpc(action),
        Commands::Review { action } => review_action_to_rpc(action),
        Commands::Health => ("daemon.health", json!({})),
        Commands::Shutdown => ("daemon.shutdown", json!({})),
        Commands::Project { action } => match action {
            ProjectAction::Register { name, root } => (
                "project.register",
                json!({ "name": name, "root_path": root }),
            ),
            ProjectAction::List => ("project.list", json!({})),
        },
        Commands::Worktree { action } => match action {
            WorktreeAction::Create {
                project_id,
                branch,
                path,
                base,
            } => (
                "worktree.create",
                json!({
                    "project_id": project_id,
                    "branch": branch,
                    "checkout_path": path,
                    "base_ref": base,
                }),
            ),
            WorktreeAction::List { project_id } => {
                ("worktree.list", json!({ "project_id": project_id }))
            }
            WorktreeAction::Archive { id, wsl_distro } => (
                "worktree.archive",
                json!({ "id": id, "wsl_distro": wsl_distro }),
            ),
            WorktreeAction::Remove { id, force } => {
                ("worktree.remove", json!({ "id": id, "force": force }))
            }
        },
        Commands::Pty { action } => match action {
            PtyAction::Spawn {
                cwd,
                shell,
                worktree_id,
            } => (
                "pty.spawn",
                json!({ "cwd": cwd, "shell": shell, "worktree_id": worktree_id }),
            ),
            PtyAction::Write { id, data } => ("pty.write", json!({ "id": id, "data": data })),
            PtyAction::Snapshot { id } => ("pty.snapshot", json!({ "id": id })),
            PtyAction::List => ("pty.list", json!({})),
            PtyAction::Kill { id } => ("pty.kill", json!({ "id": id })),
        },
        Commands::Vault { action } => match action {
            VaultAction::Search {
                query,
                project_id,
                limit,
                cursor,
            } => (
                "vault.search",
                json!({ "query": query, "project_id": project_id, "limit": limit, "cursor": cursor }),
            ),
        },
        Commands::Brief { dispatch_id, nonce } => (
            "dispatch.fetch_brief",
            json!({ "dispatch_id": dispatch_id, "nonce": nonce }),
        ),
        Commands::Insights { action } => match action {
            InsightsAction::Distill { project_id, text } => (
                "insights.distill",
                json!({ "project_id": project_id, "text": text }),
            ),
            InsightsAction::Query {
                query,
                project_id,
                max_tokens,
            } => (
                "insights.query",
                json!({ "query": query, "project_id": project_id, "max_tokens": max_tokens }),
            ),
        },
        Commands::Session { action } => match action {
            SessionAction::Start {
                project_id,
                worktree_id,
                agent,
                permission_mode,
            } => (
                "session.start",
                json!({
                    "project_id": project_id,
                    "worktree_id": worktree_id,
                    "agent": agent,
                    "permission_mode": permission_mode,
                }),
            ),
            SessionAction::Prompt { session_id, text } => (
                "session.prompt",
                json!({ "session_id": session_id, "text": text }),
            ),
            SessionAction::List { worktree_id } => {
                ("session.list", json!({ "worktree_id": worktree_id }))
            }
            SessionAction::Events {
                session_id,
                since_seq,
            } => (
                "session.events",
                json!({ "session_id": session_id, "since_seq": since_seq }),
            ),
            SessionAction::Checkpoints { session_id } => {
                ("session.checkpoints", json!({ "session_id": session_id }))
            }
            SessionAction::Close { session_id } => {
                ("session.close", json!({ "session_id": session_id }))
            }
        },
    };

    let result = call_daemon(&endpoint, method, params).await?;
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
