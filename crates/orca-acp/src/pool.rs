use crate::transport::{
    cleanup_copilot_session_state, client_capabilities_for, resolve_spawn_plan, AcpEvent,
    AcpLaunchOptions, AcpTransportSession, InitializedAcpProcess,
};
use crate::AcpResult;
use orca_protocol::{AgentKind, PermissionMode};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex};

pub const DEFAULT_WARM_POOL_MAX_IDLE: usize = 2;
pub const DEFAULT_WARM_POOL_IDLE_TTL: Duration = Duration::from_secs(120);

/// Cryptographic seal key for pooling initialized ACP stdio processes.
/// Covers provider, permission ceiling, canonical cwd, exact sealed env (without per-turn
/// `ORCA_AGENT_SESSION_ID`), and exact executable + argv.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarmPoolKey {
    pub agent: AgentKind,
    pub permission_mode: PermissionMode,
    pub pool_role: Option<String>,
    pub canonical_cwd: PathBuf,
    pub env_sha256: String,
    pub cmd_sha256: String,
}

impl WarmPoolKey {
    pub fn compute(
        agent: AgentKind,
        permission_mode: PermissionMode,
        pool_role: Option<&str>,
        cwd: &std::path::Path,
        sealed_env: &BTreeMap<String, String>,
        bin: &str,
        args: &[String],
    ) -> Self {
        let canonical_cwd = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
        let mut env_hasher = Sha256::new();
        for (k, v) in sealed_env {
            env_hasher.update(k.as_bytes());
            env_hasher.update(b"=");
            env_hasher.update(v.as_bytes());
            env_hasher.update(b"\0");
        }
        let env_sha256 = hex::encode(env_hasher.finalize());

        let mut cmd_hasher = Sha256::new();
        cmd_hasher.update(bin.as_bytes());
        for a in args {
            cmd_hasher.update(b"\0");
            cmd_hasher.update(a.as_bytes());
        }
        let cmd_sha256 = hex::encode(cmd_hasher.finalize());

        Self {
            agent,
            permission_mode,
            pool_role: pool_role.map(ToOwned::to_owned),
            canonical_cwd,
            env_sha256,
            cmd_sha256,
        }
    }
}

struct IdleEntry {
    key: WarmPoolKey,
    proc: Arc<InitializedAcpProcess>,
    returned_at: Instant,
}

/// Seal-keyed warm pool of initialized ACP stdio child processes.
///
/// Pools ONLY the OS stdio child process (post-`initialize`), NEVER a `native_session_id`.
/// Every checkout creates a fresh `session/new` (fresh `mcpServers`, `instructions_text`,
/// `model`, and `permission_mode`) and every checkin calls `session/delete` + Copilot
/// `session-state` cleanup, guaranteeing Writer/Critic session isolation.
pub struct WarmAcpPool {
    max_idle: usize,
    idle_ttl: Duration,
    idle: Mutex<Vec<IdleEntry>>,
}

impl Default for WarmAcpPool {
    fn default() -> Self {
        Self::new(DEFAULT_WARM_POOL_MAX_IDLE, DEFAULT_WARM_POOL_IDLE_TTL)
    }
}

impl WarmAcpPool {
    pub fn new(max_idle: usize, idle_ttl: Duration) -> Self {
        Self {
            max_idle,
            idle_ttl,
            idle: Mutex::new(Vec::new()),
        }
    }

    /// Checks out a fresh ACP session on a pooled (or newly spawned) initialized process.
    /// Callers MUST call `PooledAcpTurn::finish(healthy)` when the turn completes.
    pub async fn checkout(
        self: &Arc<Self>,
        opts: AcpLaunchOptions,
        events_tx: mpsc::UnboundedSender<AcpEvent>,
    ) -> AcpResult<PooledAcpTurn> {
        let (profile, bin, args, sealed_env) = resolve_spawn_plan(&opts, false);
        let key = WarmPoolKey::compute(
            opts.agent,
            opts.permission_mode,
            opts.pool_role.as_deref(),
            &opts.cwd,
            &sealed_env,
            &bin,
            &args,
        );

        let existing = if opts.resume_native_id.is_none() {
            self.take_matching(&key).await
        } else {
            None
        };

        if let Some(proc) = existing {
            match AcpTransportSession::start_on_process(Arc::clone(&proc), &opts, &events_tx).await
            {
                Ok(session) => {
                    return Ok(PooledAcpTurn {
                        session,
                        agent: opts.agent,
                        key,
                        pool: Arc::clone(self),
                        reused: true,
                        finished: false,
                    });
                }
                Err(err) => {
                    proc.kill().await;
                    // Never silently bypass a fail-closed pinned-model rejection.
                    let msg = err.to_string();
                    if msg.contains("pinned model") {
                        return Err(err);
                    }
                    // Otherwise, the idle process likely disconnected server-side; fall through to cold spawn.
                }
            }
        }

        let client_caps = client_capabilities_for(&opts);
        let proc = InitializedAcpProcess::spawn_and_initialize(
            profile,
            &bin,
            &args,
            &opts.cwd,
            &sealed_env,
            client_caps,
            None,
        )
        .await?;

        let session = match AcpTransportSession::start_on_process(Arc::clone(&proc), &opts, &events_tx).await {
            Ok(sess) => sess,
            Err(err) => {
                proc.kill().await;
                return Err(err);
            }
        };

        Ok(PooledAcpTurn {
            session,
            agent: opts.agent,
            key,
            pool: Arc::clone(self),
            reused: false,
            finished: false,
        })
    }

    pub async fn idle_count(&self) -> usize {
        self.evict_stale().await;
        self.idle.lock().await.len()
    }

    pub async fn shutdown(&self) {
        let entries: Vec<IdleEntry> = {
            let mut guard = self.idle.lock().await;
            std::mem::take(&mut *guard)
        };
        for entry in entries {
            entry.proc.kill().await;
        }
    }

    async fn evict_stale(&self) {
        let now = Instant::now();
        let expired: Vec<IdleEntry> = {
            let mut guard = self.idle.lock().await;
            let mut stale = Vec::new();
            let mut i = 0;
            while i < guard.len() {
                let alive = guard[i].proc.is_alive();
                let fresh = now.duration_since(guard[i].returned_at) <= self.idle_ttl;
                if !alive || !fresh {
                    stale.push(guard.remove(i));
                } else {
                    i += 1;
                }
            }
            stale
        };
        for entry in expired {
            entry.proc.kill().await;
        }
    }

    async fn take_matching(&self, key: &WarmPoolKey) -> Option<Arc<InitializedAcpProcess>> {
        self.evict_stale().await;
        let mut guard = self.idle.lock().await;
        if let Some(idx) = guard
            .iter()
            .position(|e| &e.key == key && e.proc.is_alive())
        {
            return Some(guard.remove(idx).proc);
        }
        None
    }

    async fn return_proc(&self, key: WarmPoolKey, proc: Arc<InitializedAcpProcess>) {
        self.evict_stale().await;
        if self.max_idle == 0 || !proc.is_alive() {
            proc.kill().await;
            return;
        }
        let evicted = {
            let mut guard = self.idle.lock().await;
            let evicted = if guard.len() >= self.max_idle {
                Some(guard.remove(0))
            } else {
                None
            };
            guard.push(IdleEntry {
                key,
                proc,
                returned_at: Instant::now(),
            });
            evicted
        };
        if let Some(old) = evicted {
            old.proc.kill().await;
        }
    }
}

/// Active turn lease checked out from `WarmAcpPool`.
pub struct PooledAcpTurn {
    pub session: Arc<AcpTransportSession>,
    pub reused: bool,
    agent: AgentKind,
    key: WarmPoolKey,
    pool: Arc<WarmAcpPool>,
    finished: bool,
}

impl PooledAcpTurn {
    pub fn pid(&self) -> Option<u32> {
        self.session.proc.pid()
    }

    /// Ends the turn's ACP session (`session/delete` + Copilot session-state cleanup),
    /// detaches the turn's event sink so event readers exit cleanly, and returns the
    /// underlying stdio process to the pool when `healthy` and still alive.
    pub async fn finish(mut self, healthy: bool) {
        self.finished = true;
        // Clear sink before session/delete so the turn's ev_rx closes immediately with all
        // prompt deltas already queued and never sees stray teardown notifications.
        self.session.proc.set_event_sink(None);
        let native_id = self.session.native_session_id.clone();
        if healthy && self.session.proc.is_alive() {
            let deleted_cleanly = self.session.delete_session().await.is_ok();
            cleanup_copilot_session_state(self.agent, &native_id);
            if deleted_cleanly && self.session.proc.is_alive() {
                let proc = Arc::clone(&self.session.proc);
                let key = self.key.clone();
                let pool = Arc::clone(&self.pool);
                pool.return_proc(key, proc).await;
            } else {
                self.session.proc.kill().await;
            }
        } else {
            self.session.proc.kill().await;
            cleanup_copilot_session_state(self.agent, &native_id);
        }
    }
}

impl Drop for PooledAcpTurn {
    fn drop(&mut self) {
        if !self.finished {
            // Never return an un-finished/cancelled process to the pool; kill it cleanly.
            self.session.proc.set_event_sink(None);
            let proc = Arc::clone(&self.session.proc);
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    proc.kill().await;
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    fn write_mock_pool_acp_script(dir: &std::path::Path) -> PathBuf {
        let script = dir.path_or_self().join("mock-pool-acp.mjs");
        std::fs::write(
            &script,
            r#"
import readline from 'node:readline';
const rl = readline.createInterface({ input: process.stdin });
let seq = 0;
const deleted = [];
rl.on('line', (line) => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: 1 } }));
  } else if (msg.method === 'session/new') {
    seq += 1;
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { sessionId: `sess-${process.pid}-${seq}` } }));
  } else if (msg.method === 'session/set_config_option') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { ok: true } }));
  } else if (msg.method === 'session/delete') {
    deleted.push(msg.params.sessionId);
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { ok: true } }));
  } else if (msg.method === 'session/prompt') {
    const promptText = msg.params.prompt?.[0]?.text || '';
    if (promptText.includes('CRASH_NOW')) {
      process.exit(1);
    }
    console.log(JSON.stringify({
      jsonrpc: '2.0',
      method: 'session/update',
      params: { update: { content: { text: `pid=${process.pid};sid=${msg.params.sessionId};deleted=${deleted.length};env=${process.env.TEST_TAG || ''}` } } }
    }));
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { stopReason: 'end_turn' } }));
  }
});
"#,
        )
        .unwrap();
        script
    }

    trait PathSelf {
        fn path_or_self(&self) -> &std::path::Path;
    }
    impl PathSelf for std::path::Path {
        fn path_or_self(&self) -> &std::path::Path {
            self
        }
    }

    fn make_opts(
        cwd: PathBuf,
        script: &std::path::Path,
        perm: PermissionMode,
        role: Option<&str>,
        tag: &str,
    ) -> AcpLaunchOptions {
        let mut env = BTreeMap::new();
        env.insert("TEST_TAG".into(), tag.into());
        AcpLaunchOptions {
            session_id: format!("turn-{tag}"),
            agent: AgentKind::Antigravity,
            cwd,
            additional_dirs: vec![],
            skill_dirs: vec![],
            permission_mode: perm,
            model: None,
            effort: None,
            context_window: None,
            instructions_text: None,
            resume_native_id: None,
            project_env: env,
            mcp_servers: vec![json!({ "name": "orca-work", "command": "orca-cli", "args": [], "env": [] })],
            require_pinned_model: false,
            pool_role: role.map(ToOwned::to_owned),
            bot_role: role.map(ToOwned::to_owned),
            command_override: Some((
                "node".into(),
                vec![script.to_string_lossy().into_owned()],
            )),
        }
    }

    async fn collect_text(mut rx: mpsc::UnboundedReceiver<AcpEvent>) -> String {
        let mut out = String::new();
        while let Some(ev) = rx.recv().await {
            if let AcpEvent::TextDelta { text } = ev {
                out.push_str(&text);
            }
        }
        out
    }

    #[tokio::test]
    async fn warm_pool_reuses_process_with_fresh_sessions_and_isolates_seal_keys() {
        let dir = tempdir().unwrap();
        let script = write_mock_pool_acp_script(dir.path());
        let pool = Arc::new(WarmAcpPool::new(2, Duration::from_secs(60)));

        // Turn 1: cold spawn (writer)
        let (tx1, rx1) = mpsc::unbounded_channel();
        let t1 = pool
            .checkout(
                make_opts(dir.path().to_path_buf(), &script, PermissionMode::Ask, Some("writer"), "envA"),
                tx1,
            )
            .await
            .unwrap();
        assert!(!t1.reused);
        let pid1 = t1.pid().unwrap();
        let sid1 = t1.session.native_session_id.clone();
        t1.session.prompt("turn 1").await.unwrap();
        t1.finish(true).await;
        let out1 = collect_text(rx1).await;
        assert!(out1.contains(&format!("pid={pid1};sid={sid1};deleted=0;env=envA")));
        assert_eq!(pool.idle_count().await, 1);

        // Turn 2: exact same seal key -> reuses PID, brand-new native_session_id, previous session deleted!
        let (tx2, rx2) = mpsc::unbounded_channel();
        let t2 = pool
            .checkout(
                make_opts(dir.path().to_path_buf(), &script, PermissionMode::Ask, Some("writer"), "envA"),
                tx2,
            )
            .await
            .unwrap();
        assert!(t2.reused, "identical seal key must reuse warm stdio process");
        assert_eq!(t2.pid().unwrap(), pid1);
        assert_ne!(t2.session.native_session_id, sid1, "must create a fresh session/new");
        t2.session.prompt("turn 2").await.unwrap();
        t2.finish(true).await;
        let out2 = collect_text(rx2).await;
        assert!(out2.contains("deleted=1"), "previous session must be deleted: {out2}");

        // Turn 2b: critic with IDENTICAL cwd/env/perm MUST NOT share writer OS process!
        let (tx2b, _rx2b) = mpsc::unbounded_channel();
        let t2b = pool
            .checkout(
                make_opts(dir.path().to_path_buf(), &script, PermissionMode::Ask, Some("critic"), "envA"),
                tx2b,
            )
            .await
            .unwrap();
        assert!(!t2b.reused, "critic must never share an OS process with writer");
        assert_ne!(t2b.pid().unwrap(), pid1);
        t2b.session.prompt("critic turn").await.unwrap();
        t2b.finish(true).await;

        // Turn 3: different project env -> MUST NOT reuse pid1!
        let (tx3, rx3) = mpsc::unbounded_channel();
        let t3 = pool
            .checkout(
                make_opts(dir.path().to_path_buf(), &script, PermissionMode::Ask, Some("writer"), "envB"),
                tx3,
            )
            .await
            .unwrap();
        assert!(!t3.reused, "different env must never share a pooled process");
        assert_ne!(t3.pid().unwrap(), pid1);
        t3.session.prompt("turn 3").await.unwrap();
        t3.finish(true).await;
        let out3 = collect_text(rx3).await;
        assert!(out3.contains("env=envB"));

        // Turn 4: crashed process is evicted and never returned to pool
        let (tx4, _rx4) = mpsc::unbounded_channel();
        let t4 = pool
            .checkout(
                make_opts(dir.path().to_path_buf(), &script, PermissionMode::Ask, Some("writer"), "envB"),
                tx4,
            )
            .await
            .unwrap();
        assert!(t4.reused);
        let crash_res = t4.session.prompt("CRASH_NOW").await;
        assert!(crash_res.is_err());
        t4.finish(false).await;
        // Only the remaining non-crashed process should remain idle
        assert_eq!(pool.idle_count().await, 1);

        pool.shutdown().await;
        assert_eq!(pool.idle_count().await, 0);
    }
}
