mod autonomy;
mod circuit_breakers;
mod compaction_loop;
mod consolidator;
mod copilot_brain;
mod dispatch;
mod dispatch_fs;
mod dispatch_git;
mod dispatch_mcp;
mod dispatch_work;
mod dream_court;
mod eval_toolchain;
mod events;
mod ledger;
mod memory_lifecycle;
mod native_sync;
mod scheduler_loop;
mod server;
mod solver;
mod stc;
mod trajectory_harvester;
mod watchers;
mod work_engine;
mod work_executor;
mod working_state;

use anyhow::Result;
use clap::Parser;
use dispatch::DaemonState;
use events::EventBus;
use scheduler_loop::{SchedulerConfig, SchedulerRuntime};
use watchers::WorktreeWatcherRegistry;
use orca_acp::{CompactionConfig, IdleCompactionController};
use orca_mcp::SharedMcpHost;
use orca_protocol::{default_rpc_endpoint, DaemonNotification};
use orca_pty::PtyHost;
use orca_storage::{CoreDb, IndexDb};
use orca_workspace::fs_ops::SelfWriteRegistry;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{broadcast, Mutex, Notify};

#[derive(Debug, Parser)]
#[command(name = "orca-daemon", about = "Orca Slim single native core daemon")]
struct Cli {
    /// Directory for orca-core.db, orca-index.db, and scrollback/*.bin
    #[arg(long)]
    data_dir: Option<PathBuf>,

    /// RPC endpoint (Windows Named Pipe or Unix Domain Socket)
    #[arg(long)]
    endpoint: Option<String>,
}

fn default_data_dir() -> PathBuf {
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        PathBuf::from(home).join(".orca-slim")
    } else {
        PathBuf::from(".orca-slim")
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "orca_daemon=info".into()),
        )
        .init();

    let cli = Cli::parse();
    let data_dir = cli.data_dir.unwrap_or_else(default_data_dir);
    let endpoint = cli.endpoint.unwrap_or_else(default_rpc_endpoint);

    std::fs::create_dir_all(&data_dir)?;
    let core_db_path = data_dir.join("orca-core.db");
    let index_db_path = data_dir.join("orca-index.db");
    let core_db = CoreDb::open(&core_db_path)?;
    let index_db = IndexDb::open(&index_db_path)?;
    let pty_host = PtyHost::new(data_dir.join("scrollback"));

    let hmac_secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
    .into_bytes();
    let ledger_dir = ledger::resolve_ledger_dir();
    if let Err(err) = ledger::ensure_ledger_bootstrapped(&ledger_dir) {
        tracing::warn!("ledger bootstrap skipped for {}: {err}", ledger_dir.display());
    }

    let state = Arc::new(DaemonState {
        endpoint,
        core_db,
        index_db,
        pty_host,
        active_sessions: Mutex::new(HashMap::new()),
        compaction: Mutex::new(IdleCompactionController::new(CompactionConfig::default())),
        scheduler: Mutex::new(SchedulerRuntime::new(SchedulerConfig::default())),
        event_bus: EventBus::new(),
        mcp_host: SharedMcpHost::new(),
        pending_prompts: Mutex::new(HashMap::new()),
        brain_observers: Mutex::new(HashMap::new()),
        watchers: WorktreeWatcherRegistry::new(),
        self_writes: Arc::new(SelfWriteRegistry::new()),
        ledger_dir: ledger_dir.clone(),
        hmac_secret,
        consult_semaphores: [
            Arc::new(tokio::sync::Semaphore::new(2)),
            Arc::new(tokio::sync::Semaphore::new(2)),
        ],
        consult_counts: Mutex::new(HashMap::new()),
        acp_pool: Arc::new(orca_acp::WarmAcpPool::default()),
        shutdown: Arc::new(Notify::new()),
    });

    // Forward coalesced PTY output notifications to the global EventBus.
    let pty_state = Arc::clone(&state);
    tokio::spawn(async move {
        let mut rx = pty_state.pty_host.subscribe_output();
        loop {
            tokio::select! {
                _ = pty_state.shutdown.notified() => break,
                res = rx.recv() => match res {
                    Ok(ev) => {
                        pty_state.event_bus.publish(DaemonNotification::PtyOutput(ev));
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
    });

    // Restore persisted idle-compaction deadlines and start background tickers.
    compaction_loop::restore_persisted_deadlines(&state).await;
    compaction_loop::spawn_compaction_loop(Arc::clone(&state));
    work_engine::spawn_work_engine_loop(Arc::clone(&state));
    work_executor::spawn_work_executor_loop(Arc::clone(&state));
    scheduler_loop::spawn_scheduler_loop(Arc::clone(&state));

    // Start debounced git & external-edit watchers for all active registered worktrees.
    state
        .watchers
        .watch_all_registered(&state.core_db, state.event_bus.clone())
        .await;
    if let Ok(wts) = state.core_db.list_worktrees(None) {
        for wt in wts {
            if wt.archived_at.is_none() {
                state
                    .watchers
                    .watch_worktree_fs(
                        wt.id,
                        PathBuf::from(wt.path),
                        state.event_bus.clone(),
                        Arc::clone(&state.self_writes),
                    )
                    .await;
            }
        }
    }

    // Start watching the human-owned wiki ledger for external Markdown edits.
    ledger::start_ledger_watcher(
        ledger_dir,
        core_db_path,
        index_db_path,
        Arc::clone(&state.self_writes),
    );

    // Start low-priority incremental harvester across ~/.copilot/session-state & journal_events.
    trajectory_harvester::spawn_harvester_loop(Arc::clone(&state));
    // Start daily evidence-gated memory lifecycle GC (stale/falsified/expired auto-retirement).
    memory_lifecycle::spawn_lifecycle_gc_loop(Arc::clone(&state));

    let res = server::run_rpc_server(Arc::clone(&state)).await;
    state.acp_pool.shutdown().await;
    res
}
