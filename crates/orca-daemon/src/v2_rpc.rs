use crate::clerk::{
    approve_sleep_proposal, generate_zpd_digest_card, run_sleep_cycle, ClerkQueue,
    DeterministicClerkBackend,
};
use crate::run::{
    resolve_execution_model, resolve_live_catalog, BotManifest, BotRegistry, DagNode,
    DagNodeStatus, DagScheduler, Difficulty, LiveModelCatalog, RoutingConfig,
};
use crate::store::{
    rebuild_db, CardAttachments, CardGates, CardHeader, CardRow, CardSummary, KripkeState,
    NoteRow, RunRow, TenSecondBox, V2Store,
};
use anyhow::{anyhow, Result};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Mutex;

pub struct V2Runtime {
    pub store: V2Store,
    pub routing: Mutex<RoutingConfig>,
    pub config_root: PathBuf,
    pub bots: Mutex<BotRegistry>,
    pub dag: Mutex<DagScheduler>,
    pub clerk: ClerkQueue,
    pub ledger_lessons_path: PathBuf,
    pub live_catalog: Mutex<Option<LiveModelCatalog>>,
}

impl V2Runtime {
    pub fn init(data_dir: &Path, config_root: &Path, ledger_dir: &Path) -> Result<Self> {
        let store = V2Store::open(data_dir)?;
        let data_cfg_path = data_dir.join("orca-daemon.toml");
        let cfg_path = if data_cfg_path.is_file() {
            data_cfg_path
        } else {
            config_root.join("orca-daemon.toml")
        };
        let routing = RoutingConfig::load_from_path(&cfg_path);
        let bots = BotRegistry::load_from_dir(&config_root.join("bots"));
        let dag = DagScheduler::new(routing.max_concurrent_worktrees, vec![])?;
        let clerk = ClerkQueue::new(
            Arc::new(DeterministicClerkBackend::default()),
            routing.clerk_concurrency,
        );
        let ledger_lessons_path = ledger_dir.join("lessons.md");
        Ok(Self {
            store,
            routing: Mutex::new(routing),
            config_root: config_root.to_path_buf(),
            bots: Mutex::new(bots),
            dag: Mutex::new(dag),
            clerk,
            ledger_lessons_path,
            live_catalog: Mutex::new(None),
        })
    }

    pub async fn update_live_catalog(
        &self,
        raw_models: &[(String, String)],
        source: &str,
    ) -> LiveModelCatalog {
        let routing = self.routing.lock().await.clone();
        let catalog = resolve_live_catalog(&routing, raw_models, source);
        *self.live_catalog.lock().await = Some(catalog.clone());
        catalog
    }
}

pub async fn try_handle_v2_rpc(
    v2: &V2Runtime,
    method: &str,
    params: &Value,
) -> Option<Result<Value>> {
    let res = match method {
        "v2.dashboard.get" => handle_dashboard_get(v2).await,
        "v2.helm.dispatch" => handle_helm_dispatch(v2, params).await,
        "v2.cards.list" => handle_cards_list(v2, params),
        "v2.cards.get" => handle_cards_get(v2, params),
        "v2.cards.action" => handle_cards_action(v2, params).await,
        "v2.cards.reply" => handle_cards_reply(v2, params).await,
        "v2.campaign.dag" => handle_campaign_dag(v2, params).await,
        "v2.campaign.pause_node" => handle_campaign_pause_node(v2, params).await,
        "v2.campaign.pause_downstream" => handle_campaign_pause_downstream(v2, params).await,
        "v2.campaign.steer" => handle_campaign_steer(v2, params).await,
        "v2.bots.list" => Ok(json!({ "bots": v2.bots.lock().await.list() })),
        "v2.bots.get" => {
            let id = params.get("id").and_then(Value::as_str).unwrap_or("");
            Ok(json!({ "bot": v2.bots.lock().await.get(id).cloned() }))
        }
        "v2.bots.toggle" => handle_bots_toggle(v2, params).await,
        "v2.bots.save" | "v2.bots.create" => handle_bots_save(v2, params).await,
        "v2.runs.list" => handle_runs_list(v2, params),
        "v2.runs.raw_trace" => handle_runs_raw_trace(v2, params),
        "v2.store.rebuild" => handle_store_rebuild(v2),
        "v2.sleep.run" => handle_sleep_run(v2, params),
        "v2.zpd.generate" => handle_zpd_generate(v2, params),
        "v2.verify.morning" => handle_verify_morning(v2),
        _ => return None,
    };
    Some(res)
}

async fn handle_dashboard_get(v2: &V2Runtime) -> Result<Value> {
    let cards = v2.store.list_cards(None, false)?;
    let runs = v2.store.list_runs(None, None)?;
    let bots = v2.bots.lock().await.list();
    let inbox_count = cards.iter().filter(|c| c.mailbox_folder == "inbox" && c.status == "inbox").count();
    let sleep_pending = cards.iter().filter(|c| c.card_type == "sleep_proposal" && c.status == "inbox").count();
    let urgent: Vec<&CardRow> = cards
        .iter()
        .filter(|c| c.status == "inbox" && matches!(c.severity.as_str(), "red" | "yellow" | "blue"))
        .take(5)
        .collect();
    let (runs_count, notes_count, cards_count) = v2.store.table_counts()?;
    Ok(json!({
        "health": {
            "daemon_ok": true,
            "inbox_count": inbox_count,
            "sleep_pending": sleep_pending,
            "runs_count": runs_count,
            "notes_count": notes_count,
            "cards_count": cards_count,
        },
        "urgent_cards": urgent,
        "recent_runs": runs.into_iter().take(6).collect::<Vec<_>>(),
        "bots": bots,
    }))
}

async fn handle_helm_dispatch(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let prompt = params.get("prompt").and_then(Value::as_str).unwrap_or("").trim();
    if prompt.is_empty() {
        return Err(anyhow!("prompt is required"));
    }
    let project_id = params.get("project_id").and_then(Value::as_str).unwrap_or("default");
    let dispatch_mode = params.get("dispatch_mode").and_then(Value::as_str).unwrap_or("direct");
    if dispatch_mode == "tournament" {
        return Err(anyhow!(
            "3-Way Tournament dispatch mode has been removed; use direct or campaign_pilot"
        ));
    }
    let difficulty = params
        .get("difficulty")
        .and_then(Value::as_str)
        .map(Difficulty::from_str_lossy);
    let model_override = params.get("model_override").and_then(Value::as_str);
    let routing = v2.routing.lock().await.clone();
    let mut route = resolve_execution_model(&routing, difficulty, model_override, prompt, 2);
    if model_override.is_none() {
        if let Some(cat) = v2.live_catalog.lock().await.as_ref() {
            if let Some(live) = cat.routes.get(route.difficulty.as_str()) {
                route.executor_model = live.executor_id.clone();
                route.executor_family = live.executor_family;
                route.reviewer_model = live.reviewer_id.clone();
                route.reviewer_family = live.reviewer_family;
            }
        }
    }

    let now = Utc::now().to_rfc3339();
    let run_id = format!("run-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let group_id = format!("grp-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let campaign_id = if dispatch_mode == "campaign_pilot" {
        Some(format!("camp-{}", &uuid::Uuid::new_v4().simple().to_string()[..6]))
    } else {
        params.get("campaign_id").and_then(Value::as_str).map(str::to_string)
    };
    let mode_str = match dispatch_mode {
        "campaign_pilot" => "review",
        _ => "linear",
    };
    let run = RunRow {
        id: run_id.clone(),
        campaign_id: campaign_id.clone(),
        project_id: project_id.to_string(),
        bot_id: Some("lead".into()),
        parent_id: None,
        group_id: group_id.clone(),
        workstream_id: format!("ws:chat:{run_id}"),
        depends_json: "[]".into(),
        is_critical_path: 1,
        mode: mode_str.into(),
        role: "team_lead".into(),
        entry_point: "chat".into(),
        difficulty: route.difficulty.as_str().into(),
        model: Some(route.executor_model.clone()),
        model_family: Some(route.executor_family.as_str().into()),
        copilot_session_id: None,
        skill: None,
        worktree_path: None,
        precedent_id: None,
        lifecycle: "staged".into(),
        kripke: "ungrounded".into(),
        friction_score: 0.0,
        handoff_json: json!({
            "version": 1,
            "workstream_id": format!("ws:chat:{run_id}"),
            "goal": prompt,
            "completed": [],
            "in_progress": ["Dispatched to Helm"],
            "blockers": [],
            "open_questions": [],
            "next_step": "execute"
        })
        .to_string(),
        milestones_json: "[]".into(),
        unchecked_paths_json: "[]".into(),
        created_at: now.clone(),
        sealed_at: None,
    };
    v2.store.upsert_run(&run)?;

    // Also emit an inbox card summarizing dispatch routing.
    let card_type = if dispatch_mode == "campaign_pilot" {
        "pilot_review"
    } else {
        "review_verdict"
    };
    let severity = if dispatch_mode == "campaign_pilot" {
        "blue"
    } else {
        "green"
    };
    let summary = CardSummary {
        mailbox_folder: "inbox".into(),
        card_type: card_type.into(),
        severity: severity.into(),
        header: CardHeader {
            title: prompt.chars().take(72).collect(),
            breadcrumb: format!("{project_id} > Helm > {run_id}"),
            executor_model: route.executor_model.clone(),
            reviewer_model: Some(route.reviewer_model.clone()),
            difficulty: route.difficulty.as_str().into(),
        },
        ten_second_box: TenSecondBox {
            done: format!("Dispatched ({dispatch_mode}) to {}", route.executor_model),
            proof: format!("Orthogonal reviewer locked: {}", route.reviewer_model),
            unproven: vec!["Run awaiting execution & verify.ps1 --check".into()],
            silent_decisions: vec![],
        },
        gates: CardGates {
            kripke: "ungrounded".into(),
            danger_flags: vec![],
            unchecked_paths: vec![],
            can_quick_approve: false,
        },
        compressed_milestones: vec![],
        attachments: CardAttachments::default(),
        actions: vec!["reject".into(), "ask_second_model".into(), "remind_later".into()],
    }
    .normalize();
    let card = CardRow {
        id: format!("card-{run_id}"),
        campaign_id,
        project_id: project_id.to_string(),
        run_id: Some(run_id.clone()),
        mailbox_folder: "inbox".into(),
        card_type: card_type.into(),
        severity: severity.into(),
        title: summary.header.title.clone(),
        summary_json: serde_json::to_string(&summary)?,
        payload_json: json!({ "prompt": prompt, "route": route }).to_string(),
        kripke: "ungrounded".into(),
        danger_flags_json: "[]".into(),
        action_hash: None,
        is_read: 0,
        is_flagged: 0,
        remind_at: None,
        status: "inbox".into(),
        created_at: now.clone(),
        updated_at: now,
    };
    v2.store.upsert_card(&card)?;
    Ok(json!({ "run": run, "card": card, "route": route }))
}

fn handle_cards_list(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let folder = params.get("folder").and_then(Value::as_str);
    let flagged_only = params.get("flagged_only").and_then(Value::as_bool).unwrap_or(false);
    let cards = v2.store.list_cards(folder, flagged_only)?;
    Ok(json!({ "cards": cards }))
}

fn handle_cards_get(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let id = params.get("id").and_then(Value::as_str).ok_or_else(|| anyhow!("id required"))?;
    let card = v2.store.get_card(id)?;
    Ok(json!({ "card": card }))
}

async fn handle_cards_action(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let id = params.get("id").and_then(Value::as_str).ok_or_else(|| anyhow!("id required"))?;
    let action = params.get("action").and_then(Value::as_str).ok_or_else(|| anyhow!("action required"))?;
    let card = v2.store.get_card(id)?.ok_or_else(|| anyhow!("card '{id}' not found"))?;
    let danger_flags: Vec<String> = serde_json::from_str(&card.danger_flags_json).unwrap_or_default();

    // Physical anti-rubber-stamp gate enforced server-side too!
    if matches!(action, "approve" | "approve_as_precedent")
        && (card.kripke == "ungrounded" || !danger_flags.is_empty())
    {
        return Err(anyhow!(
            "Anti-rubber-stamp lock: cannot approve ungrounded card or card with danger_flags"
        ));
    }

    match action {
        "approve" => {
            if card.card_type == "sleep_proposal" {
                let written = approve_sleep_proposal(&v2.store, id, &v2.ledger_lessons_path)?;
                return Ok(json!({ "ok": true, "written_lesson": written }));
            }
            v2.store.update_card(&card.project_id, id, Some("archive".into()), Some("approved".into()), Some(1), None, None, None, None)?;
        }
        "approve_as_precedent" => {
            let campaign_id = card.campaign_id.clone().unwrap_or_else(|| card.project_id.clone());
            let allowed_prefixes = params
                .get("allowed_prefixes")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>())
                .unwrap_or_default();
            let allowed_suffixes = params
                .get("allowed_suffixes")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>())
                .unwrap_or_default();
            let now = Utc::now().to_rfc3339();
            let prec_id = format!("prec-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
            v2.store.create_precedent(
                &card.project_id,
                &NoteRow {
                    id: prec_id.clone(),
                    scope: format!("campaign:{campaign_id}"),
                    run_id: card.run_id.clone(),
                    kind: "precedent".into(),
                    subject: format!("Precedent from {}", card.title),
                    body: "Approved via Mailbox [P]".into(),
                    meta_json: json!({
                        "allowed_prefixes": allowed_prefixes,
                        "allowed_suffixes": allowed_suffixes,
                        "pilot_run_id": card.run_id.clone().unwrap_or_default(),
                        "target_branch": null,
                    })
                    .to_string(),
                    disposition: "active".into(),
                    kripke: "true".into(),
                    valid_to: None,
                    superseded_by: None,
                    expires_at: Some((Utc::now() + Duration::days(14)).to_rfc3339()),
                    decay: 1.0,
                    pinned: 0,
                    cluster_key: None,
                    source_event_id: format!("card-p-{id}"),
                    created_at: now,
                },
            )?;
            v2.store.update_card(&card.project_id, id, Some("archive".into()), Some("approved".into()), Some(1), None, None, None, None)?;
            return Ok(json!({ "ok": true, "precedent_id": prec_id }));
        }
        "reject" => {
            v2.store.update_card(&card.project_id, id, Some("archive".into()), Some("rejected".into()), Some(1), None, None, None, None)?;
        }
        "archive" => {
            v2.store.update_card(&card.project_id, id, Some("archive".into()), Some("archived".into()), Some(1), None, None, None, None)?;
        }
        "flag" => {
            let next_flag = if card.is_flagged == 0 { 1 } else { 0 };
            v2.store.update_card(&card.project_id, id, None, None, None, Some(next_flag), None, None, None)?;
        }
        "remind_later" => {
            let remind_at = params
                .get("remind_at")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| (Utc::now() + Duration::hours(1)).to_rfc3339());
            v2.store.update_card(&card.project_id, id, None, None, None, None, Some(remind_at), None, None)?;
        }
        "mark_read" => {
            v2.store.update_card(&card.project_id, id, None, None, Some(1), None, None, None, None)?;
        }
        "ask_second_model" => {
            let mut summary: CardSummary = serde_json::from_str(&card.summary_json)?;
            let exec_fam = crate::run::infer_model_family(&summary.header.executor_model);
            let diff = crate::run::Difficulty::from_str_lossy(&summary.header.difficulty);
            let (rev_model, rev_fam) = {
                let guard = v2.live_catalog.lock().await;
                if let Some(live) = guard.as_ref().and_then(|c| c.routes.get(diff.as_str())) {
                    if live.reviewer_family != exec_fam {
                        (live.reviewer_id.clone(), live.reviewer_family)
                    } else {
                        let routing = v2.routing.lock().await.clone();
                        crate::run::select_orthogonal_reviewer(&routing, exec_fam, diff)
                    }
                } else {
                    let routing = v2.routing.lock().await.clone();
                    crate::run::select_orthogonal_reviewer(&routing, exec_fam, diff)
                }
            };
            summary.attachments.second_opinion = Some(json!({
                "reviewer_model": rev_model,
                "reviewer_family": rev_fam.as_str(),
                "verdict": "queued",
                "note": "Orthogonal zero-history /critic review queued",
                "requested_at": Utc::now().to_rfc3339(),
            }));
            v2.store.update_card(
                &card.project_id,
                id,
                None,
                None,
                None,
                None,
                None,
                Some(serde_json::to_string(&summary)?),
                None,
            )?;
            return Ok(json!({ "ok": true, "reviewer_model": rev_model, "reviewer_family": rev_fam.as_str() }));
        }
        other => return Err(anyhow!("unknown card action '{other}'")),
    }
    Ok(json!({ "ok": true }))
}

async fn handle_cards_reply(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let id = params.get("id").and_then(Value::as_str).ok_or_else(|| anyhow!("id required"))?;
    let text = params.get("text").and_then(Value::as_str).unwrap_or("").trim();
    if text.is_empty() {
        return Err(anyhow!("reply text is empty"));
    }
    let card = v2.store.get_card(id)?.ok_or_else(|| anyhow!("card '{id}' not found"))?;
    let mut payload: Value = serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
    let replies = payload
        .as_object_mut()
        .and_then(|o| Some(o.entry("replies").or_insert_with(|| json!([])).as_array_mut()))
        .flatten();
    if let Some(arr) = replies {
        arr.push(json!({ "text": text, "at": Utc::now().to_rfc3339(), "from": "human" }));
    }
    v2.store.update_card(&card.project_id, id, None, None, Some(1), None, None, None, Some(payload.to_string()))?;
    Ok(json!({ "ok": true, "payload": payload }))
}

async fn handle_campaign_dag(v2: &V2Runtime, _params: &Value) -> Result<Value> {
    let dag = v2.dag.lock().await;
    let nodes: Vec<&DagNode> = dag.nodes.values().collect();
    let counts = json!({
        "running": nodes.iter().filter(|n| n.status == DagNodeStatus::Running).count(),
        "sealed": nodes.iter().filter(|n| n.status == DagNodeStatus::Sealed).count(),
        "blocked": nodes.iter().filter(|n| n.status == DagNodeStatus::Blocked).count(),
        "paused": nodes.iter().filter(|n| n.status == DagNodeStatus::Paused).count(),
        "pending": nodes.iter().filter(|n| matches!(n.status, DagNodeStatus::Pending | DagNodeStatus::Ready)).count(),
    });
    Ok(json!({ "nodes": nodes, "counts": counts }))
}

async fn handle_campaign_pause_node(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let id = params.get("node_id").and_then(Value::as_str).ok_or_else(|| anyhow!("node_id required"))?;
    v2.dag.lock().await.pause_node(id)?;
    Ok(json!({ "ok": true, "node_id": id }))
}

async fn handle_campaign_pause_downstream(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let id = params.get("node_id").and_then(Value::as_str).ok_or_else(|| anyhow!("node_id required"))?;
    let affected = v2.dag.lock().await.pause_downstream(id, false)?;
    Ok(json!({ "ok": true, "affected": affected }))
}

async fn handle_campaign_steer(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let id = params.get("node_id").and_then(Value::as_str).ok_or_else(|| anyhow!("node_id required"))?;
    let project_id = params.get("project_id").and_then(Value::as_str).unwrap_or("default");
    let instruction = params.get("instruction").and_then(Value::as_str).unwrap_or("").trim();
    if instruction.is_empty() {
        return Err(anyhow!("instruction required"));
    }
    v2.dag.lock().await.steer_node(id, instruction)?;
    v2.store.upsert_note(
        project_id,
        &NoteRow {
            id: format!("note-steer-{}", uuid::Uuid::new_v4().simple()),
            scope: format!("project:{project_id}"),
            run_id: None,
            kind: "friction".into(),
            subject: format!("steer:{id}"),
            body: instruction.to_string(),
            meta_json: json!({ "node_id": id }).to_string(),
            disposition: "active".into(),
            kripke: "true".into(),
            valid_to: None,
            superseded_by: None,
            expires_at: None,
            decay: 1.0,
            pinned: 0,
            cluster_key: None,
            source_event_id: format!("steer-{id}"),
            created_at: Utc::now().to_rfc3339(),
        },
    )?;
    Ok(json!({ "ok": true }))
}

async fn handle_bots_toggle(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let id = params.get("id").and_then(Value::as_str).ok_or_else(|| anyhow!("id required"))?;
    let enabled = params.get("enabled").and_then(Value::as_bool).ok_or_else(|| anyhow!("enabled required"))?;
    let bot = v2.bots.lock().await.set_enabled(id, enabled)?;
    Ok(json!({ "bot": bot }))
}

async fn handle_bots_save(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let manifest: BotManifest = serde_json::from_value(params.get("bot").cloned().unwrap_or_else(|| params.clone()))?;
    let saved = v2.bots.lock().await.save_bot(manifest)?;
    Ok(json!({ "bot": saved }))
}

fn handle_runs_list(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let campaign_id = params.get("campaign_id").and_then(Value::as_str);
    let project_id = params.get("project_id").and_then(Value::as_str);
    Ok(json!({ "runs": v2.store.list_runs(campaign_id, project_id)? }))
}

fn handle_runs_raw_trace(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let id = params.get("run_id").and_then(Value::as_str).ok_or_else(|| anyhow!("run_id required"))?;
    let run = v2.store.get_run(id)?;
    let milestones: Value = run
        .as_ref()
        .and_then(|r| serde_json::from_str(&r.milestones_json).ok())
        .unwrap_or_else(|| json!([]));
    Ok(json!({ "run_id": id, "milestones": milestones, "raw_trace": [] }))
}

fn handle_store_rebuild(v2: &V2Runtime) -> Result<Value> {
    let report = rebuild_db(v2.store.data_dir())?;
    let _ = v2.store.rebuild_from_jsonl()?;
    Ok(serde_json::to_value(report)?)
}

fn handle_sleep_run(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let project_id = params.get("project_id").and_then(Value::as_str).unwrap_or("default");
    let report = run_sleep_cycle(&v2.store, project_id, 0.85)?;
    Ok(serde_json::to_value(report)?)
}

fn handle_zpd_generate(v2: &V2Runtime, params: &Value) -> Result<Value> {
    let project_id = params.get("project_id").and_then(Value::as_str).unwrap_or("default");
    let card = generate_zpd_digest_card(&v2.store, project_id)?;
    Ok(json!({ "card": card }))
}

fn handle_verify_morning(v2: &V2Runtime) -> Result<Value> {
    let (runs_count, notes_count, cards_count) = v2.store.table_counts()?;
    let now = Utc::now();
    let expired_waivers = v2
        .store
        .list_notes(None, Some("waiver"), true)?
        .into_iter()
        .filter(|n| {
            n.expires_at
                .as_deref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .is_some_and(|dt| dt.with_timezone(&Utc) <= now)
        })
        .count();
    let sleep_pending = v2
        .store
        .list_cards(Some("ea_maintenance"), false)?
        .into_iter()
        .filter(|c| c.card_type == "sleep_proposal" && c.status == "inbox")
        .count();
    Ok(json!({
        "daemon_healthy": true,
        "runs_count": runs_count,
        "notes_count": notes_count,
        "cards_count": cards_count,
        "expired_waivers": expired_waivers,
        "pending_sleep_proposals": sleep_pending,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::{analyze_matzinger_diff, evaluate_precedent, PrecedentMeta, VerifyReceipt};

    #[tokio::test]
    async fn full_pilot_to_batch_and_ungrounded_lock_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let bots_dir = dir.path().join("bots");
        std::fs::create_dir_all(&bots_dir).unwrap();
        let v2 = V2Runtime::init(dir.path(), dir.path(), &dir.path().join("ledger")).unwrap();

        // Dispatch a pilot task via v2 RPC.
        let disp = try_handle_v2_rpc(
            &v2,
            "v2.helm.dispatch",
            &json!({
                "prompt": "Migrate Login.vue to Login.razor",
                "project_id": "blazor",
                "dispatch_mode": "campaign_pilot",
                "difficulty": "medium"
            }),
        )
        .await
        .unwrap()
        .unwrap();
        let card_id = disp["card"]["id"].as_str().unwrap().to_string();
        let campaign_id = disp["card"]["campaign_id"].as_str().unwrap().to_string();

        // Newly dispatched card is ungrounded -> [A] and [P] MUST be blocked server-side!
        let blocked = try_handle_v2_rpc(
            &v2,
            "v2.cards.action",
            &json!({ "id": card_id, "action": "approve_as_precedent" }),
        )
        .await
        .unwrap();
        assert!(blocked.is_err());

        // Seed a verified green Pilot #1 card, approve as precedent [P].
        let now = Utc::now().to_rfc3339();
        v2.store
            .upsert_card(&CardRow {
                id: "pilot-ok".into(),
                campaign_id: Some(campaign_id.clone()),
                project_id: "blazor".into(),
                run_id: None,
                mailbox_folder: "inbox".into(),
                card_type: "pilot_review".into(),
                severity: "blue".into(),
                title: "Pilot #1 Verified".into(),
                summary_json: "{}".into(),
                payload_json: "{}".into(),
                kripke: "true".into(),
                danger_flags_json: "[]".into(),
                action_hash: None,
                is_read: 0,
                is_flagged: 0,
                remind_at: None,
                status: "inbox".into(),
                created_at: now.clone(),
                updated_at: now,
            })
            .unwrap();
        let ok = try_handle_v2_rpc(
            &v2,
            "v2.cards.action",
            &json!({
                "id": "pilot-ok",
                "action": "approve_as_precedent",
                "allowed_prefixes": ["src/pages/"],
                "allowed_suffixes": [".razor"]
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(ok["ok"].as_bool().unwrap());

        // Verify precedent auto-approves Task #2 and melts down Task #3 (auth path).
        let receipt = VerifyReceipt {
            kripke: KripkeState::True,
            checks_executed: 2,
            unchecked_paths: vec![],
            fails_on_base: true,
        };
        let clean = analyze_matzinger_diff("", true, false);
        assert!(matches!(
            evaluate_precedent(&v2.store, &campaign_id, "r2", &["src/pages/Home.razor".into()], &receipt, &clean, None, "match").unwrap(),
            crate::gate::PrecedentOutcome::AutoApprove { .. }
        ));
        assert!(matches!(
            evaluate_precedent(&v2.store, &campaign_id, "r3", &["src/auth/Auth.razor".into()], &receipt, &clean, None, "match").unwrap(),
            crate::gate::PrecedentOutcome::Meltdown { .. }
        ));
        let _ = PrecedentMeta {
            allowed_prefixes: vec![],
            allowed_suffixes: vec![],
            pilot_run_id: String::new(),
            target_branch: None,
        };
    }
}
