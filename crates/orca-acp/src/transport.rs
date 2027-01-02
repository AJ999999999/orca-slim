use crate::profiles::{profile_for, AcpProviderProfile, InstructionsDelivery};
use crate::{AcpError, AcpResult};
use orca_context::{build_sealed_child_env, ChildEnvRole, SealedEnvRequest};
use orca_protocol::{AgentKind, ContextUsage, PermissionMode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, oneshot, Mutex};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcpImageAttachment {
    pub mime_type: String,
    pub data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcpModelOption {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcpConfigChoice {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AcpSessionCapabilities {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_model: Option<String>,
    #[serde(default)]
    pub models: Vec<AcpModelOption>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_effort: Option<String>,
    #[serde(default)]
    pub effort_options: Vec<AcpConfigChoice>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort_config_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_context_window: Option<u64>,
    #[serde(default)]
    pub context_window_options: Vec<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_window_config_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcpToolLocation {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcpPlanEntry {
    pub content: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AcpEvent {
    SessionReady {
        native_session_id: String,
        #[serde(default)]
        capabilities: AcpSessionCapabilities,
    },
    TextDelta {
        text: String,
    },
    ThinkingDelta {
        text: String,
    },
    ToolUpdate {
        call_id: String,
        name: String,
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        child_agent_id: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        locations: Vec<AcpToolLocation>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        output: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diff: Option<String>,
    },
    PlanUpdate {
        entries: Vec<AcpPlanEntry>,
    },
    UsageUpdate {
        usage: ContextUsage,
    },
    ForegroundActivity {
        /// `"turn_start"` | `"assistant_idle"` | `"session_idle"`
        phase: String,
        #[serde(default)]
        aborted: bool,
    },
    CompactionState {
        /// `"scheduled"` | `"running"` | `"completed"` | `"released"`
        phase: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        deadline_at_ms: Option<i64>,
        context_epoch: i64,
    },
    ChildSessionEvent {
        child_id: String,
        /// `"artifact"` | `"status"` | `"step"`
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        summary: String,
    },
    RequestPrompt {
        request_id: Value,
        method: String,
        params: Value,
    },
    SessionExit {
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub struct AcpLaunchOptions {
    pub session_id: String,
    pub agent: AgentKind,
    pub cwd: PathBuf,
    pub additional_dirs: Vec<PathBuf>,
    pub skill_dirs: Vec<PathBuf>,
    pub permission_mode: PermissionMode,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub context_window: Option<u64>,
    pub instructions_text: Option<String>,
    pub resume_native_id: Option<String>,
    pub project_env: BTreeMap<String, String>,
    /// Resolved ACP `mcpServers` entries passed into `session/new` and `session/resume`.
    pub mcp_servers: Vec<Value>,
    /// When true, fail startup if the requested model is absent from the reported catalog
    /// or if `session/set_config_option("model")` returns an error.
    pub require_pinned_model: bool,
    /// Optional role partition tag (`"writer"`, `"critic"`, `"consult"`) included in
    /// `WarmPoolKey` so Critic turns never share an OS process with Writer turns.
    pub pool_role: Option<String>,
    /// Optional headless Orca bot role (`"lead"`, `"worker"`, `"ea"`, `"critic"`, `"probe"`).
    /// `None` marks an interactive human-driven Workbench chat session.
    pub bot_role: Option<String>,
    /// Optional tool-profile partition tag included in `WarmPoolKey`.
    pub tool_profile: Option<String>,
    /// Optional Copilot CLI `--available-tools` allowlist for profile-scoped workers.
    pub available_tools: Vec<String>,
    /// Optional binary/args override for deterministic tests.
    pub command_override: Option<(String, Vec<String>)>,
}

/// Low-level initialized ACP JSON-RPC stdio child process (pre-`session/new`).
/// May be pooled across turns by `WarmAcpPool` under an exact seal key; never carries
/// any `native_session_id` or per-turn `ORCA_AGENT_SESSION_ID`.
pub(crate) struct InitializedAcpProcess {
    pub(crate) profile: AcpProviderProfile,
    next_id: AtomicU64,
    stdin: Arc<Mutex<ChildStdin>>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>>,
    child: Mutex<Child>,
    event_sink: Arc<StdMutex<Option<mpsc::UnboundedSender<AcpEvent>>>>,
    alive: Arc<AtomicBool>,
    steering_supported: AtomicBool,
    pid: Option<u32>,
}

impl InitializedAcpProcess {
    pub(crate) async fn spawn_and_initialize(
        profile: AcpProviderProfile,
        bin: &str,
        args: &[String],
        cwd: &std::path::Path,
        sealed_env: &BTreeMap<String, String>,
        client_capabilities: Value,
        initial_sink: Option<mpsc::UnboundedSender<AcpEvent>>,
    ) -> AcpResult<Arc<Self>> {
        let effective_cwd = normalize_spawn_cwd(cwd);
        if !effective_cwd.is_dir() {
            return Err(AcpError::Protocol(format!(
                "working directory does not exist or is not a folder: {}",
                effective_cwd.display()
            )));
        }
        let mut cmd = build_acp_command(bin, args, sealed_env);
        cmd.current_dir(&effective_cwd)
            .env_clear()
            .envs(sealed_env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let mut child = cmd.spawn()?;
        let pid = child.id();
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AcpError::Protocol("failed to open child stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AcpError::Protocol("failed to open child stdout".into()))?;

        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, String>>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let event_sink: Arc<StdMutex<Option<mpsc::UnboundedSender<AcpEvent>>>> =
            Arc::new(StdMutex::new(initial_sink));
        let alive = Arc::new(AtomicBool::new(true));

        let pending_reader = Arc::clone(&pending);
        let sink_reader = Arc::clone(&event_sink);
        let alive_reader = Arc::clone(&alive);
        let reader_profile = profile.clone();

        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.trim().is_empty() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };

                // Response to one of our outgoing requests
                if msg.get("method").is_none() {
                    if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                        if let Some(tx) = pending_reader.lock().await.remove(&id) {
                            if let Some(err) = msg.get("error") {
                                let _ = tx.send(Err(err.to_string()));
                            } else {
                                let _ =
                                    tx.send(Ok(msg.get("result").cloned().unwrap_or(Value::Null)));
                            }
                        }
                    }
                    continue;
                }

                let method = msg
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let params = msg.get("params").cloned().unwrap_or(Value::Null);

                let maybe_tx = sink_reader.lock().ok().and_then(|g| g.clone());
                let Some(ev_tx) = maybe_tx else {
                    continue;
                };

                // Incoming request from agent (permission approval or elicitation form)
                if let Some(req_id) = msg.get("id") {
                    let _ = ev_tx.send(AcpEvent::RequestPrompt {
                        request_id: req_id.clone(),
                        method: method.to_string(),
                        params,
                    });
                    continue;
                }

                // Incoming notification (`session/update`, `session/usage`, or Copilot runtime event)
                if method == "session/update" {
                    parse_session_update(&params, &reader_profile, &ev_tx);
                } else if method == "session/usage" {
                    if let Some(usage) = parse_context_usage(&params) {
                        let _ = ev_tx.send(AcpEvent::UsageUpdate { usage });
                    }
                } else if method == "github.com/copilot/sessionEvent" {
                    // Ignore subagent runtime events carrying `params.agentId`.
                    if params.get("agentId").is_none() {
                        match params.get("type").and_then(Value::as_str) {
                            Some("assistant.turn_start") => {
                                let _ = ev_tx.send(AcpEvent::ForegroundActivity {
                                    phase: "turn_start".into(),
                                    aborted: false,
                                });
                            }
                            Some("assistant.idle") => {
                                let aborted = params
                                    .pointer("/data/aborted")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let _ = ev_tx.send(AcpEvent::ForegroundActivity {
                                    phase: "assistant_idle".into(),
                                    aborted,
                                });
                            }
                            Some("session.idle") => {
                                let _ = ev_tx.send(AcpEvent::ForegroundActivity {
                                    phase: "session_idle".into(),
                                    aborted: false,
                                });
                            }
                            _ => {}
                        }
                    }
                }
            }
            alive_reader.store(false, Ordering::SeqCst);
            for (_, tx) in pending_reader.lock().await.drain() {
                let _ = tx.send(Err("acp stdout closed before response".into()));
            }
            if let Some(ev_tx) = sink_reader.lock().ok().and_then(|mut g| g.take()) {
                let _ = ev_tx.send(AcpEvent::SessionExit {
                    reason: "stdout closed".into(),
                });
            }
        });

        let proc = Arc::new(Self {
            profile,
            next_id: AtomicU64::new(1),
            stdin: Arc::new(Mutex::new(stdin)),
            pending,
            child: Mutex::new(child),
            event_sink,
            alive,
            steering_supported: AtomicBool::new(false),
            pid,
        });

        // ACP `initialize` handshake
        let init_res = match proc
            .request(
                "initialize",
                json!({
                    "protocolVersion": 1,
                    "clientCapabilities": client_capabilities
                }),
            )
            .await
        {
            Ok(res) => res,
            Err(err) => {
                let _ = proc.kill().await;
                return Err(err);
            }
        };
        let steering_supported = init_res
            .pointer("/_meta/steering/supported")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        proc.steering_supported
            .store(steering_supported, Ordering::SeqCst);

        Ok(proc)
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub(crate) fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub(crate) fn set_event_sink(&self, sink: Option<mpsc::UnboundedSender<AcpEvent>>) {
        if let Ok(mut guard) = self.event_sink.lock() {
            *guard = sink;
        }
    }

    pub(crate) async fn kill(&self) {
        self.alive.store(false, Ordering::SeqCst);
        self.set_event_sink(None);
        let mut child = self.child.lock().await;
        let _ = child.kill().await;
    }

    pub(crate) async fn request(&self, method: &str, params: Value) -> AcpResult<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);

        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(err) = self.write_json(&req).await {
            self.pending.lock().await.remove(&id);
            return Err(err);
        }

        let timeout_dur = match method {
            "session/prompt" => std::time::Duration::from_secs(900),
            "session/compact" => std::time::Duration::from_secs(120),
            "session/delete" => std::time::Duration::from_secs(5),
            _ => std::time::Duration::from_secs(60),
        };
        match tokio::time::timeout(timeout_dur, rx).await {
            Ok(Ok(Ok(val))) => Ok(val),
            Ok(Ok(Err(e))) => Err(AcpError::Protocol(e)),
            Ok(Err(_)) => Err(AcpError::Protocol("acp response channel closed".into())),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(AcpError::Protocol(format!(
                    "acp request '{method}' timed out after {}s",
                    timeout_dur.as_secs()
                )))
            }
        }
    }

    pub(crate) async fn notify(&self, method: &str, params: Value) -> AcpResult<()> {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.write_json(&msg).await
    }

    pub(crate) async fn write_json(&self, val: &Value) -> AcpResult<()> {
        let mut line = serde_json::to_string(val)?;
        line.push('\n');
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }
}

pub(crate) fn client_capabilities_for(opts: &AcpLaunchOptions) -> Value {
    let mut copilot_meta = serde_json::Map::new();
    if opts.bot_role.is_none() {
        copilot_meta.insert("interactive".into(), json!(true));
        if opts.agent == AgentKind::Copilot {
            copilot_meta.insert(
                "events".into(),
                json!(["assistant.turn_start", "assistant.idle", "session.idle"]),
            );
        }
        json!({
            "elicitation": { "form": {} },
            "_meta": {
                "github.com/copilot": Value::Object(copilot_meta)
            }
        })
    } else {
        // Headless Orca bot turns omit `elicitation.form` so Copilot uses `orca_question_ask`
        // instead of hitting `-32001` on `ask_user`, and auto-approve read-only shell probes
        // on Ask-mode roles (`lead`, `ea`, `critic`, `readonly-diag`).
        let approve_ro_shell = opts.permission_mode == PermissionMode::Ask;
        copilot_meta.insert("interactive".into(), json!(false));
        copilot_meta.insert("approveReadOnlyShellCommands".into(), json!(approve_ro_shell));
        if opts.agent == AgentKind::Copilot {
            copilot_meta.insert(
                "events".into(),
                json!(["assistant.turn_start", "assistant.idle", "session.idle"]),
            );
        }
        json!({
            "_meta": {
                "github.com/copilot": Value::Object(copilot_meta)
            }
        })
    }
}

pub(crate) fn resolve_spawn_plan(
    opts: &AcpLaunchOptions,
    include_session_id_in_env: bool,
) -> (AcpProviderProfile, String, Vec<String>, BTreeMap<String, String>) {
    let profile = profile_for(opts.agent);
    let isolate_first_mate = opts.pool_role.as_deref() == Some("first_mate")
        || opts.bot_role.as_deref() == Some("first_mate");
    let isolate_critic = opts.bot_role.as_deref() == Some("critic") || isolate_first_mate;
    let (bin, args) = match &opts.command_override {
        Some((b, a)) => (b.clone(), a.clone()),
        None => (
            profile.binary.to_string(),
            profile.build_spawn_args_for_options_isolated(
                opts.permission_mode,
                &opts.additional_dirs,
                isolate_critic,
                isolate_first_mate,
                &opts.available_tools,
            ),
        ),
    };

    let base_env: BTreeMap<String, String> = std::env::vars().collect();
    // Map `first_mate` to `clerk` in ORCA_BOT_ROLE so existing deployed copilot_hook_guard.py
    // short-circuits SessionStart prose injection without requiring a base-copilot redeploy.
    let hook_bot_role = if isolate_first_mate {
        Some("clerk".to_string())
    } else {
        opts.bot_role.clone()
    };
    let mut sealed_env = build_sealed_child_env(&SealedEnvRequest {
        base_env,
        project_env: opts.project_env.clone(),
        extra_scrub_keys: profile
            .extra_scrub_keys
            .iter()
            .map(|s| (*s).to_string())
            .collect(),
        session_id: if include_session_id_in_env {
            Some(opts.session_id.clone())
        } else {
            None
        },
        bot_role: hook_bot_role,
        role: ChildEnvRole::StructuredAgent,
        case_insensitive_keys: cfg!(windows),
    });
    // Stamp provider-managed env keys AFTER sealing so project_env/base_env can never
    // leak or case-fold-overwrite `COPILOT_SKILLS_DIRS` / `COPILOT_PLUGIN_DIR_ONLY`.
    for (k, v) in profile.extra_spawn_env_for_role(&opts.skill_dirs, isolate_critic) {
        sealed_env.insert(k, v);
    }

    (profile, bin, args, sealed_env)
}

/// Maps a requested reasoning effort tier onto the active model's advertised choices.
/// Preserves exact matches (e.g. full 5-tier `low/medium/high/xhigh/max` on Copilot),
/// and clamps cleanly by monotonic rank (`none < minimal < low < medium < high < xhigh < max`)
/// when a model only supports a 3-tier subset (`low/medium/high`).
pub fn map_effort_to_supported(requested: &str, supported: &[AcpConfigChoice]) -> String {
    let req = requested.trim();
    if supported.is_empty() {
        return req.to_string();
    }
    if let Some(exact) = supported.iter().find(|c| c.value.eq_ignore_ascii_case(req)) {
        return exact.value.clone();
    }
    fn rank(level: &str) -> Option<i32> {
        match level.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Some(0),
            "minimal" | "min" => Some(1),
            "low" => Some(2),
            "medium" | "med" | "normal" | "balanced" => Some(3),
            "high" => Some(4),
            "xhigh" | "extra_high" | "very_high" => Some(5),
            "max" | "maximum" => Some(6),
            _ => None,
        }
    }
    let Some(req_rank) = rank(req) else {
        return req.to_string();
    };
    let mut best: Option<(i32, i32, &str)> = None;
    for choice in supported {
        if let Some(r) = rank(&choice.value) {
            let dist = (r - req_rank).abs();
            // On equal distance, prefer the lower/safer tier (e.g. `minimal` -> `low`).
            let cand = (dist, r, choice.value.as_str());
            if best.is_none_or(|b| (cand.0, cand.1) < (b.0, b.1)) {
                best = Some(cand);
            }
        }
    }
    best.map(|(_, _, v)| v.to_string())
        .unwrap_or_else(|| req.to_string())
}

/// Collision-free boundary inserted between Orca workspace instructions and the user's
/// first prompt so `native_sync` never splits early on horizontal rules (`---`) inside `AGENTS.md`.
pub const ORCA_PROMPT_BOUNDARY: &str = "\n\n<!-- orca-prompt-boundary -->\n\n";

/// Single-protocol ACP JSON-RPC stdio transport supporting `copilot --acp` and `agy acp`.
pub struct AcpTransportSession {
    pub session_id: String,
    pub native_session_id: String,
    pub profile: AcpProviderProfile,
    capabilities: StdMutex<AcpSessionCapabilities>,
    instructions_text: Option<String>,
    sent_instructions: AtomicBool,
    pub(crate) proc: Arc<InitializedAcpProcess>,
}

impl AcpTransportSession {
    pub async fn start(
        opts: AcpLaunchOptions,
        events_tx: mpsc::UnboundedSender<AcpEvent>,
    ) -> AcpResult<Arc<Self>> {
        let (profile, bin, args, sealed_env) = resolve_spawn_plan(&opts, true);
        let client_caps = client_capabilities_for(&opts);
        let proc = InitializedAcpProcess::spawn_and_initialize(
            profile,
            &bin,
            &args,
            &opts.cwd,
            &sealed_env,
            client_caps,
            Some(events_tx.clone()),
        )
        .await?;

        match Self::start_on_process(proc.clone(), &opts, &events_tx).await {
            Ok(sess) => Ok(sess),
            Err(err) => {
                proc.kill().await;
                Err(err)
            }
        }
    }

    pub(crate) async fn start_on_process(
        proc: Arc<InitializedAcpProcess>,
        opts: &AcpLaunchOptions,
        events_tx: &mpsc::UnboundedSender<AcpEvent>,
    ) -> AcpResult<Arc<Self>> {
        proc.set_event_sink(Some(events_tx.clone()));
        let profile = proc.profile.clone();

        // ACP `session/new` (or `session/resume`)
        let mut session_params = json!({
            "cwd": opts.cwd.to_string_lossy(),
            "mcpServers": opts.mcp_servers,
        });
        if profile.instructions_delivery == InstructionsDelivery::SessionInit {
            if let Some(ref instr) = opts.instructions_text {
                session_params["_meta"] = json!({
                    "antigravity": { "systemPrompt": { "append": instr } }
                });
            }
        }
        let create_method = if let Some(ref resume_id) = opts.resume_native_id {
            session_params["sessionId"] = json!(resume_id);
            "session/resume"
        } else {
            "session/new"
        };

        let created = proc.request(create_method, session_params).await?;
        let raw_native_id = created
            .get("sessionId")
            .and_then(Value::as_str)
            .unwrap_or("acp-session");
        let native_id = if is_safe_probe_session_id(raw_native_id) {
            raw_native_id.to_string()
        } else {
            return Err(AcpError::Protocol(format!(
                "provider returned unsafe sessionId: {raw_native_id:?}"
            )));
        };
        let mut capabilities = parse_session_capabilities(&created);

        // Apply permission, model, effort, and context_window options if requested
        if let Some((cfg_id, cfg_val)) = profile.permission_config_option(opts.permission_mode) {
            let _ = proc
                .request(
                    "session/set_config_option",
                    json!({ "sessionId": native_id, "configId": cfg_id, "value": cfg_val }),
                )
                .await;
        }
        if let Some(ref model) = opts.model.as_deref().filter(|s| !s.trim().is_empty()) {
            let requested = model.trim();
            if opts.require_pinned_model
                && !capabilities.models.is_empty()
                && !capabilities.models.iter().any(|m| m.id == requested)
            {
                let _ = proc
                    .request("session/delete", json!({ "sessionId": native_id }))
                    .await;
                cleanup_copilot_session_state(opts.agent, &native_id);
                return Err(AcpError::Protocol(format!(
                    "pinned model '{requested}' is not available in provider catalog"
                )));
            }
            match proc
                .request(
                    "session/set_config_option",
                    json!({ "sessionId": native_id, "configId": "model", "value": requested }),
                )
                .await
            {
                Ok(resp) => {
                    if resp.get("configOptions").is_some() || resp.get("models").is_some() {
                        let refreshed = parse_session_capabilities(&resp);
                        let prev_models = std::mem::take(&mut capabilities.models);
                        capabilities = refreshed;
                        if capabilities.models.is_empty() {
                            capabilities.models = prev_models;
                        }
                    }
                    capabilities.current_model = Some(requested.to_string());
                }
                Err(err) if opts.require_pinned_model => {
                    let _ = proc
                        .request("session/delete", json!({ "sessionId": native_id }))
                        .await;
                    cleanup_copilot_session_state(opts.agent, &native_id);
                    return Err(AcpError::Protocol(format!(
                        "failed to set pinned model '{requested}': {err}"
                    )));
                }
                Err(_) => {
                    // Leave capabilities.current_model unchanged so drift is visible to callers.
                }
            }
        }
        if let Some(ref effort) = opts.effort.as_deref().filter(|s| !s.trim().is_empty()) {
            let mapped = map_effort_to_supported(effort, &capabilities.effort_options);
            let default_cfg_id = match profile.agent {
                AgentKind::Copilot => "reasoning_effort",
                AgentKind::Antigravity => "thought_level",
            };
            let cfg_id = capabilities
                .effort_config_id
                .as_deref()
                .unwrap_or(default_cfg_id);
            let _ = proc
                .request(
                    "session/set_config_option",
                    json!({ "sessionId": native_id, "configId": cfg_id, "value": mapped }),
                )
                .await;
            capabilities.current_effort = Some(mapped);
        }
        if let Some(cw) = opts.context_window {
            let cfg_id = capabilities
                .context_window_config_id
                .as_deref()
                .unwrap_or("context_window");
            let _ = proc
                .request(
                    "session/set_config_option",
                    json!({ "sessionId": native_id, "configId": cfg_id, "value": cw }),
                )
                .await;
            capabilities.current_context_window = Some(cw);
        }

        let _ = events_tx.send(AcpEvent::SessionReady {
            native_session_id: native_id.clone(),
            capabilities: capabilities.clone(),
        });

        Ok(Arc::new(Self {
            session_id: opts.session_id.clone(),
            native_session_id: native_id,
            profile,
            capabilities: StdMutex::new(capabilities),
            instructions_text: opts
                .instructions_text
                .clone()
                .filter(|s| !s.trim().is_empty()),
            // Resumed sessions already received workspace instructions on turn 1; never re-inject on CLI <-> Chat switch.
            sent_instructions: AtomicBool::new(opts.resume_native_id.is_some()),
            proc,
        }))
    }

    pub fn capabilities(&self) -> AcpSessionCapabilities {
        self.capabilities
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn is_alive(&self) -> bool {
        self.proc.is_alive()
    }

    pub fn supports_steering(&self) -> bool {
        self.proc.steering_supported.load(Ordering::SeqCst)
    }

    pub async fn steer(&self, text: &str) -> AcpResult<Value> {
        if !self.supports_steering() {
            return Err(AcpError::Protocol(
                "provider does not support _session/steering".into(),
            ));
        }
        self.proc
            .request(
                "_session/steering",
                json!({
                    "sessionId": self.native_session_id,
                    "prompt": [{ "type": "text", "text": text }]
                }),
            )
            .await
    }

    pub fn update_capabilities(&self, mut next: AcpSessionCapabilities) {
        if let Ok(mut guard) = self.capabilities.lock() {
            if next.models.is_empty() && !guard.models.is_empty() {
                next.models = guard.models.clone();
            }
            *guard = next;
        }
    }

    pub async fn prompt(&self, text: &str) -> AcpResult<Value> {
        self.prompt_with_images(text, &[]).await
    }

    pub async fn prompt_with_images(
        &self,
        text: &str,
        images: &[AcpImageAttachment],
    ) -> AcpResult<Value> {
        let final_text = if self.profile.instructions_delivery == InstructionsDelivery::EachStart
            && !self.sent_instructions.swap(true, Ordering::SeqCst)
        {
            if let Some(ref instr) = self.instructions_text {
                format!("{instr}{ORCA_PROMPT_BOUNDARY}{text}")
            } else {
                text.to_string()
            }
        } else {
            text.to_string()
        };
        let mut blocks = Vec::with_capacity(1 + images.len());
        if !final_text.is_empty() || images.is_empty() {
            blocks.push(json!({ "type": "text", "text": final_text }));
        }
        for img in images {
            blocks.push(json!({
                "type": "image",
                "data": img.data,
                "mimeType": img.mime_type,
            }));
        }
        self.proc
            .request(
                "session/prompt",
                json!({
                    "sessionId": self.native_session_id,
                    "prompt": blocks
                }),
            )
            .await
    }

    pub async fn cancel(&self) -> AcpResult<()> {
        self.proc
            .notify(
                "session/cancel",
                json!({ "sessionId": self.native_session_id }),
            )
            .await
    }

    pub async fn set_config_option(&self, config_id: &str, value: Value) -> AcpResult<Value> {
        let res = self
            .proc
            .request(
                "session/set_config_option",
                json!({
                    "sessionId": self.native_session_id,
                    "configId": config_id,
                    "value": value,
                }),
            )
            .await?;
        if res.get("configOptions").is_some() || res.get("models").is_some() {
            self.update_capabilities(parse_session_capabilities(&res));
        }
        Ok(res)
    }

    /// Profile-aware ACP compaction respecting `compaction_custom_instructions`
    /// and `compaction_usage_is_stale`.
    pub async fn compact(&self, instructions: Option<&str>) -> AcpResult<Value> {
        let mut params = json!({
            "sessionId": self.native_session_id,
        });
        if self.profile.compaction_custom_instructions {
            if let Some(instr) = instructions.filter(|s| !s.trim().is_empty()) {
                params["instructions"] = json!(instr);
            }
        }
        let mut result = self.proc.request("session/compact", params).await?;
        if self.profile.compaction_usage_is_stale {
            if let Some(obj) = result.as_object_mut() {
                obj.insert("usageIsStale".into(), json!(true));
            }
        }
        Ok(result)
    }

    pub async fn delete_session(&self) -> AcpResult<()> {
        self.proc
            .request("session/delete", json!({ "sessionId": self.native_session_id }))
            .await?;
        Ok(())
    }

    pub async fn reply_prompt(&self, request_id: Value, result: Value) -> AcpResult<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "result": result,
        });
        self.proc.write_json(&payload).await
    }

    pub async fn reply_prompt_error(
        &self,
        request_id: Value,
        code: i32,
        message: &str,
    ) -> AcpResult<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": request_id,
            "error": {
                "code": code,
                "message": message,
            },
        });
        self.proc.write_json(&payload).await
    }

    pub async fn close(&self) -> AcpResult<()> {
        self.proc.kill().await;
        Ok(())
    }
}

/// Best-effort cleanup of Copilot's disposable `~/.copilot/session-state/<native_id>` dir.
/// Enforces slug containment and rejects symlinks.
pub(crate) fn cleanup_copilot_session_state(agent: AgentKind, native_id: &str) {
    if agent != AgentKind::Copilot || !is_safe_probe_session_id(native_id) {
        return;
    }
    if let Ok(home) = std::env::var("COPILOT_HOME").or_else(|_| {
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .map(|h| format!("{h}/.copilot"))
    }) {
        let state_root = PathBuf::from(home).join("session-state");
        let state_dir = state_root.join(native_id);
        if let (Ok(canon_root), Ok(meta)) = (
            std::fs::canonicalize(&state_root),
            std::fs::symlink_metadata(&state_dir),
        ) {
            if !meta.file_type().is_symlink() && meta.is_dir() {
                if let Ok(canon_dir) = std::fs::canonicalize(&state_dir) {
                    if canon_dir.starts_with(&canon_root) && canon_dir != canon_root {
                        let _ = std::fs::remove_dir_all(canon_dir);
                    }
                }
            }
        }
    }
}

/// Probes a live `copilot --acp` or `agy acp` process in a disposable temp folder to
/// discover the exact models, reasoning efforts, and context windows available on the
/// user's account, then cleanly deletes/closes the probe session and temp folder.
pub async fn discover_agent_capabilities(
    agent: AgentKind,
    command_override: Option<(String, Vec<String>)>,
) -> AcpResult<AcpSessionCapabilities> {
    let probe_id = uuid::Uuid::new_v4().to_string();
    let probe_dir = std::env::temp_dir().join(format!("orca-slim-probe-{probe_id}"));
    let _ = std::fs::create_dir_all(&probe_dir);

    let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
    let start_res = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        AcpTransportSession::start(
            AcpLaunchOptions {
                session_id: format!("probe-{probe_id}"),
                agent,
                cwd: probe_dir.clone(),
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
                bot_role: Some("probe".into()),
                tool_profile: None,
                available_tools: vec![],
                command_override,
            },
            ev_tx,
        ),
    )
    .await;

    let res = match start_res {
        Ok(Ok(sess)) => {
            let caps = sess.capabilities();
            let native_id = sess.native_session_id.clone();
            let _ = sess.delete_session().await;
            let _ = sess.close().await;
            cleanup_copilot_session_state(agent, &native_id);
            Ok(caps)
        }
        Ok(Err(e)) => Err(e),
        Err(_) => Err(AcpError::Protocol(format!(
            "timed out discovering models for {}",
            agent.as_str()
        ))),
    };

    let _ = std::fs::remove_dir_all(&probe_dir);
    res
}

fn is_safe_probe_session_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id != ".."
        && !id.contains("..")
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn flatten_config_option_choices(options_val: Option<&Value>) -> Vec<AcpConfigChoice> {
    let mut out = Vec::new();
    let Some(arr) = options_val.and_then(Value::as_array) else {
        return out;
    };
    for item in arr {
        // Grouped ACP config options: `{ group: "...", options: [ { value, name } ] }`
        if let Some(sub) = item.get("options").and_then(Value::as_array) {
            for c in sub {
                if let Some(choice) = parse_single_choice(c) {
                    out.push(choice);
                }
            }
        } else if let Some(choice) = parse_single_choice(item) {
            out.push(choice);
        }
    }
    out
}

fn parse_single_choice(c: &Value) -> Option<AcpConfigChoice> {
    let val = c
        .get("value")
        .or_else(|| c.get("id"))
        .and_then(Value::as_str)
        .or_else(|| c.as_str())?;
    let label = c
        .get("name")
        .or_else(|| c.get("label"))
        .and_then(Value::as_str)
        .unwrap_or(val);
    Some(AcpConfigChoice {
        value: val.to_string(),
        label: label.to_string(),
    })
}

pub fn parse_session_capabilities(created: &Value) -> AcpSessionCapabilities {
    let mut caps = AcpSessionCapabilities::default();
    let mut context_windows_by_id: HashMap<String, u64> = HashMap::new();

    // 1. Parse `models: { currentModelId, availableModels: [...] }` as baseline/fallback
    let mut fallback_current_model: Option<String> = None;
    let mut fallback_models: Vec<AcpModelOption> = Vec::new();
    if let Some(models_obj) = created.get("models") {
        fallback_current_model = models_obj
            .get("currentModelId")
            .or_else(|| models_obj.get("currentModel"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        if let Some(arr) = models_obj
            .get("availableModels")
            .or_else(|| models_obj.get("models"))
            .and_then(Value::as_array)
        {
            for item in arr {
                let id = item
                    .get("modelId")
                    .or_else(|| item.get("id"))
                    .or_else(|| item.get("value"))
                    .and_then(Value::as_str);
                if let Some(id) = id {
                    let name = item
                        .get("name")
                        .or_else(|| item.get("label"))
                        .and_then(Value::as_str)
                        .unwrap_or(id)
                        .to_string();
                    let context_window = item
                        .get("contextWindow")
                        .or_else(|| item.get("context_window"))
                        .and_then(Value::as_u64);
                    if let Some(cw) = context_window {
                        context_windows_by_id.insert(id.to_string(), cw);
                    }
                    if !fallback_models.iter().any(|m| m.id == id) {
                        fallback_models.push(AcpModelOption {
                            id: id.to_string(),
                            name,
                            context_window,
                        });
                    }
                }
            }
        }
    }

    // 2. Parse `configOptions: [{ id, category, currentValue, options }]` (flat or grouped).
    // Prefer `configOptions[category="model"]` over `models.availableModels` when present,
    // because providers like `agy acp` keep clean base models in `configOptions` while
    // `models.availableModels` explodes every model x thought_level combination.
    if let Some(cfg_arr) = created.get("configOptions").and_then(Value::as_array) {
        for opt in cfg_arr {
            let id = opt.get("id").and_then(Value::as_str).unwrap_or_default();
            let category = opt
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let id_lower = id.to_ascii_lowercase();
            let cat_lower = category.to_ascii_lowercase();
            let choices = flatten_config_option_choices(opt.get("options"));

            if id_lower == "model" || cat_lower == "model" {
                if let Some(cur) = opt.get("currentValue").and_then(Value::as_str) {
                    caps.current_model = Some(cur.to_string());
                }
                if !choices.is_empty() {
                    let mut deduped = Vec::new();
                    for c in choices {
                        if !deduped.iter().any(|m: &AcpModelOption| m.id == c.value) {
                            let cw = context_windows_by_id.get(&c.value).copied();
                            deduped.push(AcpModelOption {
                                id: c.value,
                                name: c.label,
                                context_window: cw,
                            });
                        }
                    }
                    caps.models = deduped;
                }
            } else if id_lower.contains("effort")
                || id_lower.contains("thought")
                || id_lower.contains("reasoning")
                || cat_lower == "thought_level"
            {
                caps.effort_config_id = Some(id.to_string());
                caps.current_effort = opt
                    .get("currentValue")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned);
                let mut deduped = Vec::new();
                for c in choices {
                    if !deduped.iter().any(|e: &AcpConfigChoice| e.value == c.value) {
                        deduped.push(c);
                    }
                }
                caps.effort_options = deduped;
            } else if id_lower.contains("context") || id_lower.contains("window") {
                caps.context_window_config_id = Some(id.to_string());
                caps.current_context_window = opt
                    .get("currentValue")
                    .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
                caps.context_window_options = choices
                    .iter()
                    .filter_map(|c| c.value.parse::<u64>().ok())
                    .collect();
            }
        }
    }

    if caps.models.is_empty() {
        caps.models = fallback_models;
    }
    if caps.current_model.is_none() {
        caps.current_model = fallback_current_model;
    }

    if caps.current_context_window.is_none() {
        if let Some(ref cur) = caps.current_model {
            caps.current_context_window = caps
                .models
                .iter()
                .find(|m| &m.id == cur)
                .and_then(|m| m.context_window);
        }
    }

    caps
}

/// Strips Windows `\\?\` verbatim prefixes (which cause `cmd.exe` / child tools to fail with
/// `ERROR_DIRECTORY (267)` when passed as `current_dir`).
fn normalize_spawn_cwd(cwd: &std::path::Path) -> PathBuf {
    #[cfg(windows)]
    {
        let raw = cwd.to_string_lossy();
        if let Some(stripped) = raw.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{stripped}"));
        }
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            return PathBuf::from(stripped);
        }
    }
    cwd.to_path_buf()
}

fn build_acp_command(bin: &str, args: &[String], env: &BTreeMap<String, String>) -> Command {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let resolved = resolve_windows_executable(bin, env);
        let lower = resolved.to_ascii_lowercase();
        let mut cmd = if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            let mut c = Command::new("cmd.exe");
            c.arg("/d").arg("/s").arg("/c").arg(&resolved).args(args);
            c
        } else {
            let mut c = Command::new(&resolved);
            c.args(args);
            c
        };
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        let _ = env;
        let mut cmd = Command::new(bin);
        cmd.args(args);
        cmd
    }
}

#[cfg(windows)]
fn resolve_windows_executable(bin: &str, env: &BTreeMap<String, String>) -> String {
    let p = std::path::Path::new(bin);
    if p.components().count() > 1 || p.extension().is_some() {
        return bin.to_string();
    }
    let path_val = env
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| v.clone())
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default();

    for dir in std::env::split_paths(&path_val) {
        for ext in [".exe", ".cmd", ".bat"] {
            let candidate = dir.join(format!("{bin}{ext}"));
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    bin.to_string()
}

fn parse_session_update(
    params: &Value,
    profile: &AcpProviderProfile,
    ev_tx: &mpsc::UnboundedSender<AcpEvent>,
) {
    let update = params.get("update").unwrap_or(params);
    let update_kind = update
        .get("sessionUpdate")
        .and_then(Value::as_str)
        .unwrap_or_default();

    if update_kind == "agent_thought_chunk" {
        if let Some(text) = update
            .pointer("/content/text")
            .or_else(|| update.get("text"))
            .and_then(Value::as_str)
        {
            let _ = ev_tx.send(AcpEvent::ThinkingDelta {
                text: text.to_string(),
            });
            return;
        }
    }

    if let Some(thought) = update.pointer("/thought/text").and_then(Value::as_str) {
        let _ = ev_tx.send(AcpEvent::ThinkingDelta {
            text: thought.to_string(),
        });
        return;
    }

    if let Some(usage_val) = update.get("usage") {
        if let Some(usage) = parse_context_usage(usage_val) {
            let _ = ev_tx.send(AcpEvent::UsageUpdate { usage });
            return;
        }
    }

    if update_kind == "plan" {
        if let Some(entries_arr) = update.get("entries").and_then(Value::as_array) {
            let entries: Vec<AcpPlanEntry> = entries_arr
                .iter()
                .filter_map(|item| {
                    let content = item
                        .get("content")
                        .or_else(|| item.get("text"))
                        .or_else(|| item.get("title"))
                        .and_then(Value::as_str)?
                        .trim();
                    if content.is_empty() {
                        return None;
                    }
                    let status = item
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("pending")
                        .to_string();
                    let priority = item
                        .get("priority")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned);
                    Some(AcpPlanEntry {
                        content: content.to_string(),
                        status,
                        priority,
                    })
                })
                .collect();
            let _ = ev_tx.send(AcpEvent::PlanUpdate { entries });
            return;
        }
    }

    if let Some(call_id) = update.get("toolCallId").and_then(Value::as_str) {
        // Leave `name` empty on title-less `tool_call_update` deltas so the UI preserves
        // the original descriptive title from the initial `tool_call` event.
        let name = update
            .get("title")
            .or_else(|| update.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let status = update
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or(if update_kind == "tool_call_update" {
                ""
            } else {
                "running"
            })
            .to_string();
        let kind = update
            .get("kind")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let child_agent_id = profile.extract_child_agent_id(call_id);
        let locations = parse_tool_locations(update.get("locations"));
        let input = update
            .get("rawInput")
            .or_else(|| update.get("input"))
            .cloned();
        let (content_text, content_diff) = extract_tool_content(update.get("content"));
        let output = update
            .get("rawOutput")
            .or_else(|| update.get("output"))
            .cloned()
            .or_else(|| content_text.map(Value::String));
        let diff = update
            .get("diff")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .or(content_diff);
        let _ = ev_tx.send(AcpEvent::ToolUpdate {
            call_id: call_id.to_string(),
            name,
            status,
            kind,
            child_agent_id,
            locations,
            input,
            output,
            diff,
        });
        return;
    }

    if let Some(text) = update.pointer("/content/text").and_then(Value::as_str) {
        let _ = ev_tx.send(AcpEvent::TextDelta {
            text: text.to_string(),
        });
    }
}

fn parse_tool_locations(val: Option<&Value>) -> Vec<AcpToolLocation> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let path = item.get("path").and_then(Value::as_str)?.trim();
            if path.is_empty() {
                return None;
            }
            let line = item
                .get("line")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok());
            Some(AcpToolLocation {
                path: path.to_string(),
                line,
            })
        })
        .collect()
}

fn extract_tool_content(val: Option<&Value>) -> (Option<String>, Option<String>) {
    let Some(arr) = val.and_then(Value::as_array) else {
        return (None, None);
    };
    let mut texts: Vec<String> = Vec::new();
    let mut diffs: Vec<String> = Vec::new();
    for item in arr {
        let item_type = item.get("type").and_then(Value::as_str).unwrap_or_default();
        if item_type == "diff" {
            let path = item.get("path").and_then(Value::as_str).unwrap_or("file");
            let old_text = item.get("oldText").and_then(Value::as_str).unwrap_or("");
            let new_text = item.get("newText").and_then(Value::as_str).unwrap_or("");
            let mut buf = format!("--- {path}\n+++ {path}\n");
            for line in old_text.lines().take(60) {
                buf.push('-');
                buf.push_str(line);
                buf.push('\n');
            }
            for line in new_text.lines().take(60) {
                buf.push('+');
                buf.push_str(line);
                buf.push('\n');
            }
            diffs.push(buf.trim_end().to_string());
        } else if let Some(text) = item
            .pointer("/content/text")
            .or_else(|| item.get("text"))
            .and_then(Value::as_str)
        {
            if !text.is_empty() {
                texts.push(text.to_string());
            }
        }
    }
    let joined_text = if texts.is_empty() {
        None
    } else {
        Some(texts.join("\n"))
    };
    let joined_diff = if diffs.is_empty() {
        None
    } else {
        Some(diffs.join("\n\n"))
    };
    (joined_text, joined_diff)
}

fn parse_context_usage(val: &Value) -> Option<ContextUsage> {
    if let Ok(usage) = serde_json::from_value::<ContextUsage>(val.clone()) {
        if usage.used_tokens > 0 || usage.context_window.is_some() {
            return Some(usage);
        }
    }
    let used_tokens = val
        .get("usedTokens")
        .or_else(|| val.get("used_tokens"))
        .or_else(|| val.get("inputTokens"))
        .and_then(Value::as_u64)?;
    Some(ContextUsage {
        used_tokens,
        context_window: val
            .get("contextWindow")
            .or_else(|| val.get("context_window"))
            .and_then(Value::as_u64),
        cache_read_tokens: val
            .get("cacheReadTokens")
            .or_else(|| val.get("cache_read_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        cache_write_tokens: val
            .get("cacheWriteTokens")
            .or_else(|| val.get("cache_write_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        auto_compact_at_tokens: val
            .get("autoCompactAtTokens")
            .or_else(|| val.get("auto_compact_at_tokens"))
            .and_then(Value::as_u64),
        cache_ttl_ms: val
            .get("cacheTtlMs")
            .or_else(|| val.get("cache_ttl_ms"))
            .and_then(Value::as_u64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn acp_transport_handshake_mcp_servers_streaming_and_controls_e2e() {
        let dir = tempdir().unwrap();
        let script = dir.path().join("mock-acp.mjs");
        std::fs::write(
            &script,
            r#"
import readline from 'node:readline';
const rl = readline.createInterface({ input: process.stdin });
let capturedMcpServers = [];
rl.on('line', (line) => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: 1 } }));
  } else if (msg.method === 'session/new') {
    capturedMcpServers = msg.params.mcpServers || [];
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { sessionId: 'agy-native-1' } }));
  } else if (msg.method === 'session/set_config_option') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { ok: true, configId: msg.params.configId, value: msg.params.value } }));
  } else if (msg.method === 'session/compact') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { compacted: true, instructions: msg.params.instructions || null } }));
  } else if (msg.method === 'session/prompt') {
    console.log(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: { update: { sessionUpdate: 'agent_thought_chunk', content: { text: 'Planning...' } } } }));
    console.log(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: { update: { content: { text: 'Hello from mock ACP' } } } }));
    console.log(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: { update: { toolCallId: 'child1234:call-9', title: 'edit_file', status: 'completed', rawInput: { path: 'a.rs' }, rawOutput: { ok: true }, diff: '+line' } } }));
    console.log(JSON.stringify({ jsonrpc: '2.0', method: 'session/update', params: { update: { usage: { usedTokens: 4200, contextWindow: 200000, cacheReadTokens: 3000 } } } }));
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { stopReason: 'end_turn', mcpCount: capturedMcpServers.length } }));
  }
});
"#,
        )
        .unwrap();

        let (tx, mut rx) = mpsc::unbounded_channel();
        let session = AcpTransportSession::start(
            AcpLaunchOptions {
                session_id: "sess-e2e".into(),
                agent: AgentKind::Antigravity,
                cwd: dir.path().to_path_buf(),
                additional_dirs: vec![],
                skill_dirs: vec![],
                permission_mode: PermissionMode::Auto,
                model: None,
                effort: None,
                context_window: None,
                instructions_text: Some("Kernel instructions".into()),
                resume_native_id: None,
                project_env: BTreeMap::new(),
                mcp_servers: vec![json!({
                    "name": "fs",
                    "command": "mcp-fs",
                    "args": ["--stdio"],
                    "env": []
                })],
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
            tx,
        )
        .await
        .unwrap();

        assert_eq!(session.native_session_id, "agy-native-1");
        let res = session.prompt("hi").await.unwrap();
        assert_eq!(res.get("stopReason").and_then(Value::as_str), Some("end_turn"));
        assert_eq!(res.get("mcpCount").and_then(Value::as_u64), Some(1));

        let opt_res = session
            .set_config_option("model", json!("claude-sonnet-4"))
            .await
            .unwrap();
        assert_eq!(opt_res["value"], json!("claude-sonnet-4"));

        // Antigravity profile has compaction_custom_instructions=false & compaction_usage_is_stale=true
        let cmp_res = session.compact(Some("keep brief")).await.unwrap();
        assert_eq!(cmp_res["compacted"], json!(true));
        assert!(cmp_res["instructions"].is_null());
        assert_eq!(cmp_res["usageIsStale"], json!(true));

        let mut saw_thinking = false;
        let mut saw_text = false;
        let mut saw_rich_tool = false;
        let mut saw_usage = false;
        while let Ok(ev) = rx.try_recv() {
            match ev {
                AcpEvent::ThinkingDelta { text } if text == "Planning..." => saw_thinking = true,
                AcpEvent::TextDelta { text } if text == "Hello from mock ACP" => saw_text = true,
                AcpEvent::ToolUpdate {
                    child_agent_id,
                    input,
                    output,
                    diff,
                    ..
                } if child_agent_id.as_deref() == Some("child1234")
                    && input.is_some()
                    && output.is_some()
                    && diff.as_deref() == Some("+line") =>
                {
                    saw_rich_tool = true;
                }
                AcpEvent::UsageUpdate { usage } if usage.used_tokens == 4200 => saw_usage = true,
                _ => {}
            }
        }
        assert!(saw_thinking, "expected ThinkingDelta");
        assert!(saw_text, "expected TextDelta");
        assert!(saw_rich_tool, "expected enriched ToolUpdate");
        assert!(saw_usage, "expected UsageUpdate");

        session.close().await.unwrap();
    }

    #[test]
    fn parse_session_update_preserves_empty_title_on_tool_delta_and_parses_plan_and_content() {
        let profile = profile_for(AgentKind::Copilot);
        let (tx, mut rx) = mpsc::unbounded_channel();

        // 1. Initial tool_call with full title, kind, and locations
        parse_session_update(
            &json!({
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc-42",
                    "title": "python prepare_sources.py",
                    "kind": "execute",
                    "status": "in_progress",
                    "locations": [{ "path": "world_models/prepare_sources.py", "line": 18 }]
                }
            }),
            &profile,
            &tx,
        );

        // 2. Follow-up tool_call_update WITHOUT title, carrying ACP content text & diff
        parse_session_update(
            &json!({
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc-42",
                    "status": "failed",
                    "content": [
                        { "type": "content", "content": { "type": "text", "text": "AssertionError: mismatch at line 18" } },
                        { "type": "diff", "path": "prepare_sources.py", "oldText": "assert a == b", "newText": "assert a.strip() == b.strip()" }
                    ]
                }
            }),
            &profile,
            &tx,
        );

        // 3. ACP plan update
        parse_session_update(
            &json!({
                "update": {
                    "sessionUpdate": "plan",
                    "entries": [
                        { "content": "Clean source texts", "status": "completed", "priority": "high" },
                        { "content": "Generate bibles/", "status": "in_progress" }
                    ]
                }
            }),
            &profile,
            &tx,
        );

        let ev1 = rx.try_recv().unwrap();
        match ev1 {
            AcpEvent::ToolUpdate {
                call_id,
                name,
                status,
                kind,
                locations,
                ..
            } => {
                assert_eq!(call_id, "tc-42");
                assert_eq!(name, "python prepare_sources.py");
                assert_eq!(status, "in_progress");
                assert_eq!(kind.as_deref(), Some("execute"));
                assert_eq!(locations.len(), 1);
                assert_eq!(locations[0].path, "world_models/prepare_sources.py");
                assert_eq!(locations[0].line, Some(18));
            }
            other => panic!("unexpected ev1: {other:?}"),
        }

        let ev2 = rx.try_recv().unwrap();
        match ev2 {
            AcpEvent::ToolUpdate {
                call_id,
                name,
                status,
                output,
                diff,
                ..
            } => {
                assert_eq!(call_id, "tc-42");
                assert_eq!(name, "", "titleless delta must NOT clobber with 'tool'");
                assert_eq!(status, "failed");
                assert_eq!(
                    output.as_ref().and_then(Value::as_str),
                    Some("AssertionError: mismatch at line 18")
                );
                assert!(diff.as_deref().unwrap_or("").contains("+assert a.strip()"));
            }
            other => panic!("unexpected ev2: {other:?}"),
        }

        let ev3 = rx.try_recv().unwrap();
        match ev3 {
            AcpEvent::PlanUpdate { entries } => {
                assert_eq!(entries.len(), 2);
                assert_eq!(entries[0].content, "Clean source texts");
                assert_eq!(entries[0].status, "completed");
                assert_eq!(entries[1].status, "in_progress");
            }
            other => panic!("unexpected ev3: {other:?}"),
        }
    }

    #[test]
    fn spawn_plan_and_capabilities_keep_copilot_craft_for_workers_and_isolate_only_critic() {
        let base_opts = |bot_role: Option<&str>, perm: PermissionMode| AcpLaunchOptions {
            session_id: "s-role".into(),
            agent: AgentKind::Copilot,
            cwd: PathBuf::from("."),
            additional_dirs: vec![],
            skill_dirs: vec![PathBuf::from("d:/Workspace/orca-slim/skills")],
            permission_mode: perm,
            model: None,
            effort: None,
            context_window: None,
            instructions_text: None,
            resume_native_id: None,
            project_env: BTreeMap::new(),
            mcp_servers: vec![],
            require_pinned_model: false,
            pool_role: bot_role.map(ToOwned::to_owned),
            bot_role: bot_role.map(ToOwned::to_owned),
            tool_profile: None,
            available_tools: vec![],
            command_override: None,
        };

        // Interactive Workbench chat: keeps custom instructions, interactive=true, elicitation form ON.
        let inter = base_opts(None, PermissionMode::Ask);
        let (_, _, inter_args, inter_env) = resolve_spawn_plan(&inter, true);
        assert!(!inter_args.iter().any(|a| a == "--no-custom-instructions"));
        assert!(!inter_env.contains_key("ORCA_BOT_ROLE"));
        assert!(!inter_env.contains_key("COPILOT_PLUGIN_DIR_ONLY"));
        let inter_caps = client_capabilities_for(&inter);
        assert_eq!(inter_caps["_meta"]["github.com/copilot"]["interactive"], json!(true));
        assert!(inter_caps.get("elicitation").is_some());

        // Headless worker: keeps custom instructions + Skill Map, sets ORCA_BOT_ROLE=worker, interactive=false, no elicitation.
        let worker = base_opts(Some("worker"), PermissionMode::Auto);
        let (_, _, worker_args, worker_env) = resolve_spawn_plan(&worker, false);
        assert!(!worker_args.iter().any(|a| a == "--no-custom-instructions"));
        assert_eq!(worker_env.get("ORCA_BOT_ROLE").map(String::as_str), Some("worker"));
        assert!(worker_env.contains_key("COPILOT_SKILLS_DIRS"));
        assert!(!worker_env.contains_key("COPILOT_PLUGIN_DIR_ONLY"));
        let worker_caps = client_capabilities_for(&worker);
        assert_eq!(worker_caps["_meta"]["github.com/copilot"]["interactive"], json!(false));
        assert!(worker_caps.get("elicitation").is_none());

        // Stateless adversarial Critic: isolated with --no-custom-instructions + COPILOT_PLUGIN_DIR_ONLY=true + approveReadOnlyShellCommands=true.
        let critic = base_opts(Some("critic"), PermissionMode::Ask);
        let (_, _, critic_args, critic_env) = resolve_spawn_plan(&critic, false);
        assert!(critic_args.iter().any(|a| a == "--no-custom-instructions"));
        assert_eq!(critic_env.get("ORCA_BOT_ROLE").map(String::as_str), Some("critic"));
        assert_eq!(critic_env.get("COPILOT_PLUGIN_DIR_ONLY").map(String::as_str), Some("true"));
        assert!(!critic_env.contains_key("COPILOT_SKILLS_DIRS"));
        let critic_caps = client_capabilities_for(&critic);
        assert_eq!(critic_caps["_meta"]["github.com/copilot"]["interactive"], json!(false));
        assert_eq!(critic_caps["_meta"]["github.com/copilot"]["approveReadOnlyShellCommands"], json!(true));
    }

    #[test]
    fn parse_session_capabilities_prefers_config_options_and_deduplicates_models() {
        // Antigravity shape: `models.availableModels` explodes model x effort,
        // while `configOptions[category="model"]` + `thought_level` are clean.
        let agy_payload = json!({
            "models": {
                "currentModelId": "gemini-4-neon-high",
                "availableModels": [
                    { "modelId": "claude-opus-5-5-low", "name": "Claude Opus 5.5 (Low)" },
                    { "modelId": "claude-opus-5-5-high", "name": "Claude Opus 5.5 (High)" }
                ]
            },
            "configOptions": [
                {
                    "id": "model",
                    "category": "model",
                    "currentValue": "gemini-4-neon",
                    "options": [
                        { "value": "gemini-4-neon", "name": "Gemini 4 Neon" },
                        { "value": "claude-opus-5-5", "name": "Claude Opus 5.5" },
                        { "value": "claude-sonnet-5-5", "name": "Claude Sonnet 5.5" }
                    ]
                },
                {
                    "id": "thought_level",
                    "category": "thought_level",
                    "currentValue": "high",
                    "options": [
                        { "value": "low", "name": "Low" },
                        { "value": "high", "name": "High" },
                        { "value": "xhigh", "name": "Extra" }
                    ]
                }
            ]
        });
        let agy_caps = parse_session_capabilities(&agy_payload);
        assert_eq!(agy_caps.current_model.as_deref(), Some("gemini-4-neon"));
        assert_eq!(agy_caps.models.len(), 3);
        assert_eq!(agy_caps.models[1].id, "claude-opus-5-5");
        assert_eq!(agy_caps.effort_config_id.as_deref(), Some("thought_level"));
        assert_eq!(agy_caps.current_effort.as_deref(), Some("high"));
        assert_eq!(agy_caps.effort_options.len(), 3);

        // Copilot shape: duplicate `auto` entries + grouped options support
        let copilot_payload = json!({
            "configOptions": [
                {
                    "id": "model",
                    "category": "model",
                    "currentValue": "magpie/workbuddy-ai/hy4flash",
                    "options": [
                        {
                            "group": "Default",
                            "options": [
                                { "value": "auto", "name": "Auto" },
                                { "value": "auto", "name": "Auto" },
                                { "value": "magpie/workbuddy-ai/hy4flash", "name": "Hy4 flash · WorkBuddy AI" }
                            ]
                        }
                    ]
                },
                {
                    "id": "reasoning_effort",
                    "category": "thought_level",
                    "currentValue": "high",
                    "options": [{ "value": "high", "name": "high" }]
                }
            ]
        });
        let copilot_caps = parse_session_capabilities(&copilot_payload);
        assert_eq!(
            copilot_caps.current_model.as_deref(),
            Some("magpie/workbuddy-ai/hy4flash")
        );
        assert_eq!(copilot_caps.models.len(), 2);
        assert_eq!(copilot_caps.models[0].id, "auto");
        assert_eq!(
            copilot_caps.effort_config_id.as_deref(),
            Some("reasoning_effort")
        );
    }

    #[test]
    fn effort_tier_mapping_preserves_5_tiers_and_clamps_to_3_tier_models() {
        let choice = |v: &str| AcpConfigChoice {
            value: v.into(),
            label: v.into(),
        };
        let five_tier = vec![
            choice("low"),
            choice("medium"),
            choice("high"),
            choice("xhigh"),
            choice("max"),
        ];
        // 5-tier model: every native tier passes through verbatim.
        for tier in ["low", "medium", "high", "xhigh", "max"] {
            assert_eq!(map_effort_to_supported(tier, &five_tier), tier);
        }
        assert_eq!(map_effort_to_supported("none", &five_tier), "low");
        assert_eq!(map_effort_to_supported("minimal", &five_tier), "low");

        // 3-tier model: 5-tier requests clamp cleanly to nearest supported tier.
        let three_tier = vec![choice("low"), choice("medium"), choice("high")];
        assert_eq!(map_effort_to_supported("none", &three_tier), "low");
        assert_eq!(map_effort_to_supported("minimal", &three_tier), "low");
        assert_eq!(map_effort_to_supported("low", &three_tier), "low");
        assert_eq!(map_effort_to_supported("medium", &three_tier), "medium");
        assert_eq!(map_effort_to_supported("high", &three_tier), "high");
        assert_eq!(map_effort_to_supported("xhigh", &three_tier), "high");
        assert_eq!(map_effort_to_supported("max", &three_tier), "high");
    }

    #[test]
    fn probe_session_id_validator_rejects_traversal_and_accepts_slugs() {
        assert!(!is_safe_probe_session_id(""));
        assert!(!is_safe_probe_session_id("."));
        assert!(!is_safe_probe_session_id(".."));
        assert!(!is_safe_probe_session_id("../copilot"));
        assert!(!is_safe_probe_session_id("a/b"));
        assert!(!is_safe_probe_session_id("a\\b"));
        assert!(!is_safe_probe_session_id("id..escape"));
        assert!(is_safe_probe_session_id("abc-123_DEF.456"));
    }

    #[tokio::test]
    async fn copilot_each_start_prepends_instructions_once() {
        let dir = tempfile::tempdir().unwrap();
        let script_path = dir.path().join("mock_copilot_instr.py");
        let log_path = dir.path().join("prompts.jsonl");
        let script = r#"
import json, sys
log_path = sys.argv[1]
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": 1}}
    elif method == "session/new":
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"sessionId": "cp-1"}}
    elif method == "session/set_config_option":
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"ok": True}}
    elif method == "session/prompt":
        with open(log_path, "a", encoding="utf-8") as f:
            f.write(json.dumps(msg["params"]["prompt"]) + "\n")
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}}
    else:
        continue
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#;
        std::fs::write(&script_path, script).unwrap();

        let (ev_tx, _ev_rx) = mpsc::unbounded_channel();
        let sess = AcpTransportSession::start(
            AcpLaunchOptions {
                session_id: "s-instr".into(),
                agent: AgentKind::Copilot,
                cwd: dir.path().to_path_buf(),
                additional_dirs: vec![],
                skill_dirs: vec![],
                permission_mode: PermissionMode::Ask,
                model: None,
                effort: None,
                context_window: None,
                instructions_text: Some("SENTINEL_SOUL_INSTRUCTIONS".into()),
                resume_native_id: None,
                project_env: BTreeMap::new(),
                mcp_servers: vec![],
                require_pinned_model: false,
                pool_role: None,
                bot_role: None,
                tool_profile: None,
                available_tools: vec![],
                command_override: Some((
                    "python".into(),
                    vec![
                        script_path.to_string_lossy().into_owned(),
                        log_path.to_string_lossy().into_owned(),
                    ],
                )),
            },
            ev_tx,
        )
        .await
        .unwrap();

        sess.prompt("first user message").await.unwrap();
        sess.prompt("second user message").await.unwrap();
        sess.close().await.unwrap();

        let recorded = std::fs::read_to_string(&log_path).unwrap();
        let lines: Vec<&str> = recorded.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("SENTINEL_SOUL_INSTRUCTIONS"));
        assert!(lines[0].contains("first user message"));
        assert!(!lines[1].contains("SENTINEL_SOUL_INSTRUCTIONS"));
        assert!(lines[1].contains("second user message"));
    }

    #[tokio::test]
    async fn acp_prompt_with_images_sends_multimodal_content_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("mock-img-acp.mjs");
        std::fs::write(
            &script,
            r#"
import readline from 'node:readline';
const rl = readline.createInterface({ input: process.stdin });
rl.on('line', (line) => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: 1 } }));
  } else if (msg.method === 'session/new') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { sessionId: 'img-1' } }));
  } else if (msg.method === 'session/set_config_option') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { ok: true } }));
  } else if (msg.method === 'session/prompt') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { receivedBlocks: msg.params.prompt } }));
  }
});
"#,
        )
        .unwrap();

        let (tx, _rx) = mpsc::unbounded_channel();
        let session = AcpTransportSession::start(
            AcpLaunchOptions {
                session_id: "sess-img".into(),
                agent: AgentKind::Antigravity,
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
            tx,
        )
        .await
        .unwrap();

        let res = session
            .prompt_with_images(
                "Inspect this screenshot",
                &[AcpImageAttachment {
                    mime_type: "image/png".into(),
                    data: "iVBORw0KGgo=".into(),
                    name: Some("ui.png".into()),
                }],
            )
            .await
            .unwrap();
        let blocks = res["receivedBlocks"].as_array().unwrap();
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[0]["text"], "Inspect this screenshot");
        assert_eq!(blocks[1]["type"], "image");
        assert_eq!(blocks[1]["mimeType"], "image/png");
        assert_eq!(blocks[1]["data"], "iVBORw0KGgo=");
        session.close().await.unwrap();
    }

    #[tokio::test]
    async fn acp_steering_and_foreground_activity_events() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("mock-steer-acp.mjs");
        std::fs::write(
            &script,
            r#"
import readline from 'node:readline';
const rl = readline.createInterface({ input: process.stdin });
rl.on('line', (line) => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    console.log(JSON.stringify({
      jsonrpc: '2.0',
      id: msg.id,
      result: { protocolVersion: 1, _meta: { steering: { supported: true } } }
    }));
  } else if (msg.method === 'session/new') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { sessionId: 'steer-1' } }));
  } else if (msg.method === 'session/set_config_option') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { ok: true } }));
  } else if (msg.method === '_session/steering') {
    console.log(JSON.stringify({
      jsonrpc: '2.0',
      method: 'github.com/copilot/sessionEvent',
      params: { sessionId: 'steer-1', agentId: 'sub-1', type: 'assistant.idle', data: { aborted: true } }
    }));
    console.log(JSON.stringify({
      jsonrpc: '2.0',
      method: 'github.com/copilot/sessionEvent',
      params: { sessionId: 'steer-1', type: 'assistant.idle', data: { aborted: false } }
    }));
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { outcome: 'injected', echoed: msg.params.prompt[0].text } }));
  }
});
"#,
        )
        .unwrap();

        let (tx, mut rx) = mpsc::unbounded_channel();
        let sess = AcpTransportSession::start(
            AcpLaunchOptions {
                session_id: "sess-steer".into(),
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
            tx,
        )
        .await
        .unwrap();

        assert!(sess.supports_steering());
        let res = sess.steer("focus on tests").await.unwrap();
        assert_eq!(res["outcome"], "injected");
        assert_eq!(res["echoed"], "focus on tests");

        let mut foreground = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let AcpEvent::ForegroundActivity { phase, aborted } = ev {
                foreground.push((phase, aborted));
            }
        }
        assert_eq!(foreground, vec![("assistant_idle".to_string(), false)]);
        sess.close().await.unwrap();

        let script_no = dir.path().join("mock-no-steer.mjs");
        std::fs::write(
            &script_no,
            r#"
import readline from 'node:readline';
const rl = readline.createInterface({ input: process.stdin });
rl.on('line', (line) => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: 1 } }));
  } else if (msg.method === 'session/new') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { sessionId: 'no-steer-1' } }));
  } else if (msg.method === 'session/set_config_option') {
    console.log(JSON.stringify({ jsonrpc: '2.0', id: msg.id, result: { ok: true } }));
  }
});
"#,
        )
        .unwrap();
        let (tx2, _rx2) = mpsc::unbounded_channel();
        let sess2 = AcpTransportSession::start(
            AcpLaunchOptions {
                session_id: "sess-no-steer".into(),
                agent: AgentKind::Antigravity,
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
                    vec![script_no.to_string_lossy().into_owned()],
                )),
            },
            tx2,
        )
        .await
        .unwrap();
        assert!(!sess2.supports_steering());
        assert!(sess2.steer("nudge").await.is_err());
        sess2.close().await.unwrap();
    }

    #[test]
    fn available_tools_spawn_args_and_events_subscription() {
        let opts = AcpLaunchOptions {
            session_id: "s-tools".into(),
            agent: AgentKind::Copilot,
            cwd: PathBuf::from("."),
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
            pool_role: Some("diag".into()),
            bot_role: Some("worker".into()),
            tool_profile: Some("readonly".into()),
            available_tools: crate::copilot_readonly_tools(true),
            command_override: None,
        };
        let (_, _, args, _) = resolve_spawn_plan(&opts, false);
        let idx = args.iter().position(|a| a == "--available-tools").unwrap();
        assert_eq!(
            &args[idx + 1..idx + 6],
            &["view", "grep", "glob", "web_fetch", "run_program"]
        );
        let caps = client_capabilities_for(&opts);
        assert_eq!(
            caps["_meta"]["github.com/copilot"]["events"],
            json!(["assistant.turn_start", "assistant.idle", "session.idle"])
        );
    }

    #[test]
    fn strict_readonly_tools_excludes_web_fetch() {
        let opts = AcpLaunchOptions {
            session_id: "ro-strict".into(),
            agent: AgentKind::Copilot,
            cwd: PathBuf::from("."),
            additional_dirs: vec![],
            skill_dirs: vec![],
            permission_mode: PermissionMode::Ask,
            model: Some("hy4.1-flash".into()),
            effort: Some("low".into()),
            context_window: None,
            instructions_text: None,
            resume_native_id: None,
            project_env: BTreeMap::new(),
            mcp_servers: vec![],
            require_pinned_model: false,
            pool_role: None,
            bot_role: Some("ea".into()),
            tool_profile: Some("readonly".into()),
            available_tools: crate::copilot_strict_readonly_tools(false),
            command_override: None,
        };
        let (_, _, args, _) = resolve_spawn_plan(&opts, false);
        let idx = args.iter().position(|a| a == "--available-tools").unwrap();
        assert_eq!(&args[idx + 1..idx + 4], &["view", "grep", "glob"]);
        assert!(
            !args.iter().any(|a| a == "web_fetch"),
            "strict read-only profile must never expose web_fetch"
        );
    }

    #[test]
    fn first_mate_isolation_strips_tools_mcps_and_persona() {
        let opts = AcpLaunchOptions {
            session_id: "fm-1".into(),
            agent: AgentKind::Copilot,
            cwd: PathBuf::from("."),
            additional_dirs: vec![],
            skill_dirs: vec![],
            permission_mode: PermissionMode::Ask,
            model: Some("hy4.1-flash".into()),
            effort: Some("low".into()),
            context_window: None,
            instructions_text: None,
            resume_native_id: None,
            project_env: BTreeMap::new(),
            mcp_servers: vec![],
            require_pinned_model: false,
            pool_role: Some("first_mate".into()),
            bot_role: Some("first_mate".into()),
            tool_profile: Some("none".into()),
            available_tools: vec![],
            command_override: None,
        };
        let (_, _, args, env) = resolve_spawn_plan(&opts, false);
        assert!(args.iter().any(|a| a == "--no-custom-instructions"));
        assert!(args.iter().any(|a| a == "--disable-builtin-mcps"));
        assert!(args.iter().any(|a| a == "--trust-folder"));
        let mcp_idx = args.iter().position(|a| a == "--disable-mcp-server").unwrap();
        assert_eq!(args[mcp_idx + 1], "orca-memory");
        assert!(args.iter().any(|a| a == "--excluded-tools"));
        assert!(args.iter().any(|a| a == "web_fetch"));
        assert!(args.iter().any(|a| a == "--deny-tool"));
        assert_eq!(
            env.get("COPILOT_PLUGIN_DIR_ONLY").map(String::as_str),
            Some("true")
        );
        assert_eq!(env.get("ORCA_BOT_ROLE").map(String::as_str), Some("clerk"));
    }
}
