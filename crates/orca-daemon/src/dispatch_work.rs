use crate::dispatch::DaemonState;
use crate::work_engine::{
    attempt_transition_to_review_ready, emit_work_item_changed, map_storage_err,
    read_run_artifact_bytes, resolve_config_root, resolve_evals_root, resolve_runs_root,
    run_golden_eval_suite, sha256_hex, write_run_artifact_atomic, MAX_ARTIFACT_JSON_BYTES,
    MAX_REVIEW_PACK_BYTES,
};
use chrono::{Datelike, Local, Timelike, Utc};
use orca_context::{
    detect_model_upgrades, is_quota_error, next_fallback_model, sanitize_inline_untrusted,
    save_bot_markdown_file, update_bot_pinned_model, BotRegistry, MAX_BOT_MARKDOWN_LINES,
    PERMANENT_BOTS,
};
use orca_protocol::{
    validate_slug, AppCard, AppKind, BotId, BotSummary, CampaignSummary, CriticReport,
    DaemonNotification, GoldenEvalSummary, InsightKind, MailboxEventNotification, MaterialFact,
    ModelCatalogEntry, ModelUpgradeProposal, PinnedComment, ReviewVerdict, TrackKind,
    UpgradePolicy, VerdictDecision, WaveState, WorkItemState, WorkLane,
};
use orca_storage::{
    BotScheduleRecord, EnqueueWorkItemInput, InsightRecord, NewActionOutboxInput,
    NewKnowledgeEntryInput, ProjectStateCardRecord, StorageError, TransitionWorkItemArgs,
    WorkdayBriefingRecord, DEFAULT_WAIVER_TTL_MS,
};
use serde_json::{json, Value};
use tracing::warn;
use std::path::Path;
use std::sync::Arc;
use uuid::Uuid;

fn req_str(params: &Value, key: &str) -> Result<String, (i32, String)> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| (-32602, format!("missing required string parameter: {key}")))
}

fn internal(err: impl std::fmt::Display) -> (i32, String) {
    (-32000, err.to_string())
}

pub async fn try_handle_work(
    state: &Arc<DaemonState>,
    method: &str,
    params: Value,
) -> Option<Result<Value, (i32, String)>> {
    let config_root = resolve_config_root();
    let runs_root = resolve_runs_root();
    let evals_root = resolve_evals_root();
    try_handle_work_with_roots(state, method, params, &config_root, &runs_root, &evals_root).await
}

pub async fn try_handle_work_with_roots(
    state: &Arc<DaemonState>,
    method: &str,
    params: Value,
    config_root: &Path,
    runs_root: &Path,
    evals_root: &Path,
) -> Option<Result<Value, (i32, String)>> {
    match method {
        "work_item.enqueue" => Some(handle_work_item_enqueue(state, &params, config_root, runs_root)),
        "work_item.claim" => Some(handle_work_item_claim(state, &params)),
        "work_item.transition" => Some(handle_work_item_transition(state, &params, runs_root)),
        "work_item.get" => Some(handle_work_item_get(state, &params)),
        "work_item.list" => Some(handle_work_item_list(state, &params)),
        "app_lock.acquire" => Some(handle_app_lock_acquire(state, &params)),
        "app_lock.release" => Some(handle_app_lock_release(state, &params)),
        "review.list" => Some(handle_review_list(state, &params)),
        "review.get_pack" => Some(handle_review_get_pack(state, &params, runs_root)),
        "verdict.submit" => Some(handle_verdict_submit(state, &params, config_root, runs_root)),
        "eval.run" => Some(handle_eval_run(state, evals_root)),
        "eval.report" => Some(handle_eval_report(state)),
        "bot.list" => Some(handle_bot_list(state, config_root)),
        "bot.metrics" => Some(handle_bot_metrics(state, &params)),
        "bot.check_model_upgrades" => Some(handle_bot_check_model_upgrades(state, &params, config_root)),
        "bot.apply_model_upgrade" => Some(handle_bot_apply_model_upgrade(state, &params, config_root)),
        "bot.next_fallback_model" => Some(handle_bot_next_fallback_model(&params, config_root)),
        "bot.get_files" => Some(handle_bot_get_files(&params, config_root)),
        "bot.save_file" => Some(handle_bot_save_file(&params, config_root)),
        "bot.schedule_list" => Some(handle_bot_schedule_list(state)),
        "bot.schedule_upsert" => Some(handle_bot_schedule_upsert(state, &params)),
        "bot.schedule_run" => Some(handle_bot_schedule_run(state, &params)),
        "bot.autonomy_evaluate" => Some(handle_bot_autonomy_evaluate(state, config_root)),
        "bot.autonomy_grants" => Some(handle_bot_autonomy_grants(state, &params)),
        "wave.upsert" => Some(handle_wave_upsert(state, &params)),
        "wave.list" => Some(handle_wave_list(state, &params)),
        "wave.transition" => Some(handle_wave_transition(state, &params)),
        "app.list" => Some(handle_app_list(state, config_root)),
        "campaign.list" => Some(handle_campaign_list(state, config_root)),
        "knowledge.list" => Some(handle_knowledge_list(state, &params)),
        "knowledge.promote" => Some(handle_knowledge_promote(state, &params)),
        "knowledge.retire" => Some(handle_knowledge_retire(state, &params)),
        "knowledge.search" => Some(handle_knowledge_search(state, &params)),
        "knowledge.trial_list" => Some(handle_knowledge_trial_list(state, &params)),
        "knowledge.trial_attack" => Some(handle_knowledge_trial_attack(state, &params)),
        "knowledge.trial_defense" => Some(handle_knowledge_trial_defense(state, &params)),
        "knowledge.trial_rule" => Some(handle_knowledge_trial_rule(state, &params)),
        "knowledge.lifecycle_evaluate" => Some(handle_knowledge_lifecycle_evaluate(state)),
        "waiver.create" => Some(handle_waiver_create(state, &params)),
        "waiver.list" => Some(handle_waiver_list(state, &params)),
        "waiver.resolve" => Some(handle_waiver_resolve(state, &params)),
        "state_card.get" => Some(handle_state_card_get(state, &params)),
        "state_card.upsert" => Some(handle_state_card_upsert(state, &params)),
        "governance.metrics" => Some(handle_governance_metrics(state, &params)),
        "governance.chaos_drill" => Some(handle_governance_chaos_drill(state)),
        "work_item.escape_hatch" => Some(handle_work_item_escape_hatch(state, &params)),
        "ledger.sync" => Some(handle_ledger_sync(state, &params)),
        "ledger.export_phase1" => Some(handle_ledger_export_phase1(state, &params)),
        "outbox.create" => Some(handle_outbox_create(state, &params)),
        "outbox.list" => Some(handle_outbox_list(state, &params)),
        "outbox.get" => Some(handle_outbox_get(state, &params)),
        "outbox.decide" => Some(handle_outbox_decide(state, &params)),
        "outbox.mark_executed" => Some(handle_outbox_mark_executed(state, &params)),
        "watchdog.record_run" => Some(handle_watchdog_record_run(state, &params)),
        "watchdog.list_runs" => Some(handle_watchdog_list_runs(state, &params)),
        "briefing.list" => Some(handle_briefing_list(state, &params)),
        "briefing.get" => Some(handle_briefing_get(state, &params)),
        _ => None,
    }
}

fn handle_work_item_enqueue(
    state: &Arc<DaemonState>,
    params: &Value,
    config_root: &Path,
    runs_root: &Path,
) -> Result<Value, (i32, String)> {
    // Enforce dispatch_only_after_review when a parent bot dispatches a child work item.
    if let Some(parent_id) = params
        .get("parent_work_item_id")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        validate_slug(parent_id).map_err(|e| (-32602, format!("invalid parent_work_item_id: {e}")))?;
        let parent_item = state
            .core_db
            .get_work_item(parent_id)
            .map_err(map_storage_err)?
            .ok_or_else(|| (-32004, format!("parent work item not found: {parent_id}")))?;
        let registry = BotRegistry::load(config_root).map_err(internal)?;
        let requires_review = registry
            .get_bot(parent_item.owner_bot)
            .and_then(|b| b.review_pipeline.as_ref())
            .is_some_and(|p| p.enabled && p.dispatch_only_after_review);
        if requires_review {
            let exit_when = registry
                .get_bot(parent_item.owner_bot)
                .and_then(|b| b.review_pipeline.as_ref())
                .map(|p| p.exit_when.clone())
                .unwrap_or_default();
            let critic_bytes = read_run_artifact_bytes(
                runs_root,
                parent_id,
                "critic_report.json",
                MAX_ARTIFACT_JSON_BYTES,
            )
            .map_err(|_| {
                (
                    -32003,
                    format!(
                        "parent '{parent_id}' ({}) requires passing review_pipeline before dispatching",
                        parent_item.owner_bot.as_str()
                    ),
                )
            })?;
            let critic: CriticReport = serde_json::from_slice(&critic_bytes)
                .map_err(|e| (-32003, format!("invalid parent critic_report.json: {e}")))?;
            let writer = critic.writer_session_id.trim();
            let reviewer = critic.critic_session_id.trim();
            if writer.is_empty() || reviewer.is_empty() || writer == reviewer {
                return Err((
                    -32003,
                    "parent review_pipeline requires distinct non-empty writer and critic sessions".into(),
                ));
            }
            if u64::from(critic.wrong_count) > exit_when.wrong_count
                || u64::from(critic.doubtful_count) > exit_when.blocking_doubtful_count
            {
                return Err((
                    -32003,
                    format!(
                        "parent '{parent_id}' review_pipeline blocked dispatch (wrong={}, doubtful={})",
                        critic.wrong_count, critic.doubtful_count
                    ),
                ));
            }
        }
    }

    let app_id = req_str(params, "app_id")?;
    validate_slug(&app_id).map_err(|e| (-32602, format!("invalid app_id: {e}")))?;

    let app_kind_s = req_str(params, "app_kind")?;
    let app_kind = AppKind::from_str(&app_kind_s)
        .ok_or_else(|| (-32602, format!("invalid app_kind: {app_kind_s}")))?;

    let owner_bot_s = req_str(params, "owner_bot")?;
    let owner_bot = BotId::from_str(&owner_bot_s)
        .ok_or_else(|| (-32602, format!("invalid owner_bot: {owner_bot_s}")))?;

    let dedupe_key = req_str(params, "dedupe_key")?;
    let title = req_str(params, "title")?;
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("wi-{}", Uuid::new_v4().simple()));
    validate_slug(&id).map_err(|e| (-32602, format!("invalid id: {e}")))?;

    let priority = params.get("priority").and_then(Value::as_i64).unwrap_or(0) as i32;
    let payload = params.get("payload").cloned().unwrap_or_else(|| json!({}));
    let lane = match params.get("lane").and_then(Value::as_str) {
        Some(s) => WorkLane::from_str(s)
            .ok_or_else(|| (-32602, format!("invalid lane: {s}")))?,
        None => WorkLane::Ops,
    };
    let campaign_id = params
        .get("campaign_id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let wave_id = params
        .get("wave_id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let track = match params.get("track").and_then(Value::as_str) {
        Some(s) => Some(
            TrackKind::from_str(s).ok_or_else(|| (-32602, format!("invalid track: {s}")))?,
        ),
        None => None,
    };
    let now_ms = Utc::now().timestamp_millis();

    let item = state
        .core_db
        .enqueue_work_item(&EnqueueWorkItemInput {
            id,
            app_id,
            app_kind,
            owner_bot,
            dedupe_key,
            title,
            priority,
            payload,
            now_ms,
            lane,
            campaign_id,
            wave_id,
            track,
        })
        .map_err(map_storage_err)?;

    emit_work_item_changed(state, &item, None);
    serde_json::to_value(item).map_err(internal)
}

fn handle_work_item_claim(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let owner_id = req_str(params, "owner_id")?;
    let owner_bot = match params.get("owner_bot").and_then(Value::as_str) {
        Some(s) => Some(
            BotId::from_str(s).ok_or_else(|| (-32602, format!("invalid owner_bot: {s}")))?,
        ),
        None => None,
    };
    let lease_ttl_ms = params
        .get("lease_ttl_ms")
        .and_then(Value::as_i64)
        .unwrap_or(300_000);
    let now_ms = Utc::now().timestamp_millis();

    if let Ok(reaped) = state.core_db.reap_expired_work_items(now_ms) {
        for item in reaped {
            emit_work_item_changed(state, &item, None);
        }
    }

    let claimed = state
        .core_db
        .claim_next_work_item(&owner_id, owner_bot, lease_ttl_ms, now_ms)
        .map_err(map_storage_err)?;

    if let Some(ref item) = claimed {
        emit_work_item_changed(state, item, None);
    }
    serde_json::to_value(claimed).map_err(internal)
}

fn handle_work_item_transition(
    state: &Arc<DaemonState>,
    params: &Value,
    runs_root: &Path,
) -> Result<Value, (i32, String)> {
    let work_item_id = req_str(params, "work_item_id")?;
    validate_slug(&work_item_id).map_err(|e| (-32602, format!("invalid work_item_id: {e}")))?;

    let next_state_s = req_str(params, "next_state")?;
    let next_state = WorkItemState::from_str(&next_state_s)
        .ok_or_else(|| (-32602, format!("invalid next_state: {next_state_s}")))?;

    let lease_owner = params
        .get("lease_owner")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let renew_lease_ttl_ms = params.get("renew_lease_ttl_ms").and_then(Value::as_i64);
    let last_error = params
        .get("last_error")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let waiver_note = params.get("waiver_note").and_then(Value::as_str);
    let now_ms = Utc::now().timestamp_millis();

    let updated = if next_state == WorkItemState::ReviewReady {
        match attempt_transition_to_review_ready(
            &state.core_db,
            runs_root,
            &work_item_id,
            waiver_note,
            now_ms,
        ) {
            Ok(item) => item,
            Err(err) => {
                // If critic wrong_count bounced the item to executing or failed, broadcast it.
                if let Ok(Some(current)) = state.core_db.get_work_item(&work_item_id) {
                    emit_work_item_changed(state, &current, None);
                }
                return Err(err);
            }
        }
    } else {
        state
            .core_db
            .transition_work_item(&TransitionWorkItemArgs {
                work_item_id,
                next_state,
                lease_owner,
                renew_lease_ttl_ms,
                last_error,
                eval_digest: None,
                critic_digest: None,
                gate_digest: None,
                pack_digest: None,
                now_ms,
            })
            .map_err(map_storage_err)?
    };

    emit_work_item_changed(state, &updated, None);
    serde_json::to_value(updated).map_err(internal)
}

fn handle_work_item_get(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let work_item_id = req_str(params, "work_item_id")?;
    validate_slug(&work_item_id).map_err(|e| (-32602, format!("invalid work_item_id: {e}")))?;
    let item = state
        .core_db
        .get_work_item(&work_item_id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("work_item not found: {work_item_id}")))?;
    serde_json::to_value(item).map_err(internal)
}

fn handle_work_item_list(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let app_id = params.get("app_id").and_then(Value::as_str);
    if let Some(aid) = app_id {
        validate_slug(aid).map_err(|e| (-32602, format!("invalid app_id: {e}")))?;
    }
    let st = match params.get("state").and_then(Value::as_str) {
        Some(s) => Some(
            WorkItemState::from_str(s).ok_or_else(|| (-32602, format!("invalid state: {s}")))?,
        ),
        None => None,
    };
    let bot = match params.get("owner_bot").and_then(Value::as_str) {
        Some(s) => Some(
            BotId::from_str(s).ok_or_else(|| (-32602, format!("invalid owner_bot: {s}")))?,
        ),
        None => None,
    };
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    let items = state
        .core_db
        .list_work_items(app_id, st, bot, limit)
        .map_err(map_storage_err)?;
    serde_json::to_value(items).map_err(internal)
}

fn handle_app_lock_acquire(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let app_id = req_str(params, "app_id")?;
    validate_slug(&app_id).map_err(|e| (-32602, format!("invalid app_id: {e}")))?;
    let owner_id = req_str(params, "owner_id")?;
    let work_item_id = req_str(params, "work_item_id")?;
    validate_slug(&work_item_id).map_err(|e| (-32602, format!("invalid work_item_id: {e}")))?;
    let ttl_ms = params
        .get("ttl_ms")
        .and_then(Value::as_i64)
        .unwrap_or(300_000);
    let now_ms = Utc::now().timestamp_millis();

    let lock = state
        .core_db
        .acquire_app_lock(&app_id, &owner_id, &work_item_id, ttl_ms, now_ms)
        .map_err(|e| match e {
            StorageError::Forbidden(msg) => (-32009, msg),
            other => map_storage_err(other),
        })?;
    serde_json::to_value(lock).map_err(internal)
}

fn handle_app_lock_release(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let app_id = req_str(params, "app_id")?;
    validate_slug(&app_id).map_err(|e| (-32602, format!("invalid app_id: {e}")))?;
    let owner_id = params.get("owner_id").and_then(Value::as_str);
    let released = state
        .core_db
        .release_app_lock(&app_id, owner_id)
        .map_err(map_storage_err)?;
    Ok(json!({ "released": released }))
}

fn handle_review_list(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let app_id = params.get("app_id").and_then(Value::as_str);
    if let Some(aid) = app_id {
        validate_slug(aid).map_err(|e| (-32602, format!("invalid app_id: {e}")))?;
    }
    let pending_only = params
        .get("pending_only")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    let gates = state
        .core_db
        .list_decision_gates(app_id, pending_only, limit)
        .map_err(map_storage_err)?;
    serde_json::to_value(gates).map_err(internal)
}

fn handle_review_get_pack(
    state: &Arc<DaemonState>,
    params: &Value,
    runs_root: &Path,
) -> Result<Value, (i32, String)> {
    let gate_id = req_str(params, "gate_id")?;
    validate_slug(&gate_id).map_err(|e| (-32602, format!("invalid gate_id: {e}")))?;

    let gate = state
        .core_db
        .get_decision_gate(&gate_id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("decision_gate not found: {gate_id}")))?;

    let work_item = state
        .core_db
        .get_work_item(&gate.work_item_id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("work_item not found: {}", gate.work_item_id)))?;

    let expected_digest = work_item.pack_digest.as_deref().ok_or_else(|| {
        (
            -32003,
            format!("work_item {} has no recorded pack_digest", work_item.id),
        )
    })?;

    let gate_bytes = read_run_artifact_bytes(
        runs_root,
        &work_item.id,
        "decision-gate.json",
        MAX_ARTIFACT_JSON_BYTES,
    )?;
    let gate_val: Value = serde_json::from_slice(&gate_bytes)
        .map_err(|e| (-32003, format!("invalid decision-gate.json: {e}")))?;
    let pack_rel = gate_val
        .get("review_pack_path")
        .and_then(Value::as_str)
        .unwrap_or("review.html");

    let pack_bytes =
        read_run_artifact_bytes(runs_root, &work_item.id, pack_rel, MAX_REVIEW_PACK_BYTES)?;
    let actual_digest = sha256_hex(&pack_bytes);
    if actual_digest != expected_digest {
        return Err((
            -32003,
            format!(
                "review.html SHA-256 mismatch for {}: expected {expected_digest}, got {actual_digest}",
                work_item.id
            ),
        ));
    }

    let html = String::from_utf8(pack_bytes)
        .map_err(|e| (-32003, format!("review.html is not valid UTF-8: {e}")))?;

    Ok(json!({
        "gate": gate,
        "work_item": work_item,
        "html": html,
        "sha256": actual_digest,
    }))
}

fn handle_verdict_submit(
    state: &Arc<DaemonState>,
    params: &Value,
    _config_root: &Path,
    runs_root: &Path,
) -> Result<Value, (i32, String)> {
    let gate_id = req_str(params, "gate_id")?;
    validate_slug(&gate_id).map_err(|e| (-32602, format!("invalid gate_id: {e}")))?;

    let decision_s = req_str(params, "decision")?;
    let decision = VerdictDecision::from_str(&decision_s)
        .ok_or_else(|| (-32602, format!("invalid decision: {decision_s}")))?;

    let selected_option_id = params
        .get("selected_option_id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let note = params
        .get("note")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let save_as_golden = params
        .get("save_as_golden")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let pinned_comments: Vec<PinnedComment> = match params.get("pinned_comments") {
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| (-32602, format!("invalid pinned_comments: {e}")))?,
        None => Vec::new(),
    };
    for pin in &pinned_comments {
        pin.validate_coords().map_err(|e| (-32602, e))?;
    }

    let existing_gate = state
        .core_db
        .get_decision_gate(&gate_id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("decision_gate not found: {gate_id}")))?;

    let work_item = state
        .core_db
        .get_work_item(&existing_gate.work_item_id)
        .map_err(map_storage_err)?
        .ok_or_else(|| {
            (
                -32004,
                format!("work_item not found: {}", existing_gate.work_item_id),
            )
        })?;
    if work_item.state != WorkItemState::ReviewReady {
        return Err((
            -32003,
            format!(
                "verdict.submit requires work_item {} in review_ready state, got {}",
                work_item.id,
                work_item.state.as_str()
            ),
        ));
    }

    let now_ms = Utc::now().timestamp_millis();
    let verdict = ReviewVerdict {
        decision,
        selected_option_id,
        note: note.clone(),
        pinned_comments,
        save_as_golden,
        decided_at: now_ms,
    };

    // 1. Persist verdict & transition review_ready -> decided in CoreDb
    let updated_gate = state
        .core_db
        .submit_gate_verdict(&gate_id, &verdict, now_ms)
        .map_err(map_storage_err)?;

    // 2. Write verdict.json atomically into runs/<work_item_id>/verdict.json
    let verdict_bytes = serde_json::to_vec_pretty(&verdict).map_err(internal)?;
    write_run_artifact_atomic(runs_root, &work_item.id, "verdict.json", &verdict_bytes)?;

    // 3. Transition decided -> distilled
    let distilled_item = state
        .core_db
        .transition_work_item(&TransitionWorkItemArgs {
            work_item_id: work_item.id.clone(),
            next_state: WorkItemState::Distilled,
            lease_owner: None,
            renew_lease_ttl_ms: None,
            last_error: None,
            eval_digest: None,
            critic_digest: None,
            gate_digest: None,
            pack_digest: None,
            now_ms,
        })
        .map_err(map_storage_err)?;

    // 3b. Outcome instrumentation: entries the writer actually used inherit the human verdict.
    if let Ok(citations) = state
        .core_db
        .list_knowledge_citations_for_work_item(&work_item.id)
    {
        let outcome_event = match verdict.decision {
            VerdictDecision::Approve | VerdictDecision::ApproveWithNote => Some("helped"),
            VerdictDecision::RequestChanges | VerdictDecision::Reject => Some("harmed"),
            VerdictDecision::Skip => None,
        };
        if let Some(event) = outcome_event {
            for (knowledge_id, cited_event) in citations {
                if cited_event == "used" {
                    let _ = state.core_db.record_knowledge_event(
                        &knowledge_id,
                        Some(&work_item.id),
                        None,
                        event,
                        Some(&updated_gate.id),
                        Some(&work_item.app_id),
                        now_ms,
                    );
                }
            }
        }
    }

    // 4. Stage judgment as an advisory candidate in CoreDb (never mutate TrustedKernel MEMORY.md directly)
    let safe_note_mem = sanitize_inline_untrusted(verdict.note.as_deref().unwrap_or(""), 240);
    let cand_id = format!("kn-{}", Uuid::new_v4().simple());
    let cand_title = format!("[{}] {}", updated_gate.id, updated_gate.title);
    let cand_body = if safe_note_mem.is_empty() {
        format!("decision={}", verdict.decision.as_str())
    } else {
        format!("decision={} note={safe_note_mem}", verdict.decision.as_str())
    };
    let prov = json!({
        "source_type": "verdict_submit",
        "project_id": updated_gate.app_id,
        "work_item_id": work_item.id,
        "gate_id": updated_gate.id,
        "bot_id": updated_gate.owner_bot.as_str(),
    })
    .to_string();
    let cand = state
        .core_db
        .insert_knowledge_entry(&NewKnowledgeEntryInput {
            id: cand_id,
            scope: "bot".into(),
            scope_id: Some(updated_gate.owner_bot.as_str().to_string()),
            kind: "judgment".into(),
            status: "candidate".into(),
            trust_tier: "advisory".into(),
            title: cand_title,
            body: cand_body,
            applies_when: Some(format!("app_id={}", updated_gate.app_id)),
            failure_boundary: None,
            provenance_json: prov,
            evidence_status: "verified".into(),
            evidence_ref: Some(updated_gate.id.clone()),
            conflict_with: None,
            manual_override: false,
            expires_at: None,
            now_ms,
            source_file: None,
            source_hash: None,
            trigger_traits: Vec::new(),
            authority_level: "project_adr".into(),
            superseded_by: None,
            invalidates_when: None,
            last_verified_at: Some(now_ms),
            material_facts: vec![MaterialFact::new(
                format!(
                    "Decision on [{}] {}: {}",
                    updated_gate.id,
                    updated_gate.title,
                    verdict.decision.as_str()
                ),
                safe_note_mem.clone(),
                format!("decision_gate:{}", updated_gate.id),
            )],
            narrowing_clauses: Vec::new(),
        })
        .map_err(map_storage_err)?;
    let _ = state.index_db.upsert_knowledge_fts(
        &cand.id,
        &cand.scope,
        cand.scope_id.as_deref(),
        &cand.kind,
        &cand.status,
        &cand.trust_tier,
        &cand.title,
        &cand.body,
        cand.updated_at,
    );
    let _ = state.core_db.record_governance_event(
        "candidate_created",
        Some(&updated_gate.app_id),
        Some(&cand.id),
        "{}",
        now_ms,
    );

    // 5. Distill InsightKind::JudgmentAsset into IndexDb (without duplicating mailbox.post)
    let safe_note = sanitize_inline_untrusted(verdict.note.as_deref().unwrap_or(""), 200);
    let summary = if safe_note.is_empty() {
        format!(
            "JudgmentAsset [{}] {} -> {}",
            updated_gate.app_id,
            updated_gate.title,
            verdict.decision.as_str()
        )
    } else {
        format!(
            "JudgmentAsset [{}] {} -> {} ({safe_note})",
            updated_gate.app_id,
            updated_gate.title,
            verdict.decision.as_str()
        )
    };
    let insight = InsightRecord {
        id: format!("ins-{}", Uuid::new_v4().simple()),
        project_id: updated_gate.app_id.clone(),
        worktree_id: None,
        session_id: None,
        run_id: Some(work_item.id.clone()),
        kind: InsightKind::JudgmentAsset,
        summary,
        entities: vec![
            updated_gate.id.clone(),
            updated_gate.app_id.clone(),
            updated_gate.owner_bot.as_str().to_string(),
        ],
        token_cost: 64,
        created_at: now_ms,
    };
    state
        .index_db
        .insert_insight(&insight)
        .map_err(map_storage_err)?;

    // 6. Emit WorkItemChanged
    emit_work_item_changed(state, &distilled_item, Some(updated_gate.id.clone()));

    Ok(json!({
        "gate": updated_gate,
        "work_item": distilled_item,
        "distilled": true,
    }))
}

fn handle_eval_run(state: &Arc<DaemonState>, evals_root: &Path) -> Result<Value, (i32, String)> {
    let (summary, cases) = run_golden_eval_suite(evals_root)?;
    let val = json!({
        "summary": summary,
        "cases": cases,
        // Fixture validation checks JSON self-consistency only; it never runs a live model eval
        // and therefore must not promote awaiting_eval upgrade proposals.
        "fixture_only": true,
        "promotions_applied": false,
    });
    let now_ms = Utc::now().timestamp_millis();
    let _ = state
        .index_db
        .set_cache("golden_eval:latest", &val, now_ms + 30 * 24 * 60 * 60 * 1000);
    Ok(val)
}

fn handle_eval_report(state: &Arc<DaemonState>) -> Result<Value, (i32, String)> {
    let now_ms = Utc::now().timestamp_millis();
    if let Ok(Some(cached)) = state.index_db.get_cache("golden_eval:latest", now_ms) {
        return Ok(cached);
    }
    let empty = GoldenEvalSummary {
        total_cases: 0,
        passed_cases: 0,
        failed_cases: 0,
        last_run_at: None,
    };
    Ok(json!({
        "summary": empty,
        "cases": [],
    }))
}

fn handle_bot_list(state: &Arc<DaemonState>, config_root: &Path) -> Result<Value, (i32, String)> {
    let registry = BotRegistry::load(config_root).map_err(internal)?;
    let items = state
        .core_db
        .list_work_items(None, None, None, 500)
        .map_err(map_storage_err)?;
    let cached_upgrades: Vec<ModelUpgradeProposal> = state
        .index_db
        .get_cache("model_upgrades:latest", Utc::now().timestamp_millis())
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();

    let mut out = Vec::with_capacity(PERMANENT_BOTS.len());
    for &bot_id in PERMANENT_BOTS {
        let bot_def = registry.get_bot(bot_id);
        let display_name = bot_def
            .map(|b| b.display_name.clone())
            .unwrap_or_else(|| bot_id.as_str().to_string());
        let model_policy = bot_def.and_then(|b| b.model_policy.clone());
        let review_pair = bot_def.and_then(|b| b.review_pair());
        let pending_upgrade = cached_upgrades
            .iter()
            .find(|u| u.bot_id == bot_id && u.status != "applied")
            .cloned();

        let mut active_items = 0u64;
        let mut review_ready_count = 0u64;
        let mut last_run_at: Option<i64> = None;

        for item in items.iter().filter(|i| i.owner_bot == bot_id) {
            if !matches!(
                item.state,
                WorkItemState::Decided | WorkItemState::Distilled | WorkItemState::Failed
            ) {
                active_items += 1;
            }
            if item.state == WorkItemState::ReviewReady {
                review_ready_count += 1;
            }
            last_run_at = Some(last_run_at.map_or(item.updated_at, |cur| cur.max(item.updated_at)));
        }

        out.push(BotSummary {
            bot_id,
            display_name,
            active_items,
            review_ready_count,
            last_run_at,
            model_policy,
            review_pair,
            pending_upgrade,
        });
    }
    serde_json::to_value(out).map_err(internal)
}

fn handle_bot_check_model_upgrades(
    state: &Arc<DaemonState>,
    params: &Value,
    config_root: &Path,
) -> Result<Value, (i32, String)> {
    let raw_catalog = params
        .get("catalog")
        .ok_or_else(|| (-32602, "missing required parameter: catalog".to_string()))?;
    let catalog: Vec<ModelCatalogEntry> = serde_json::from_value(raw_catalog.clone())
        .map_err(|e| (-32602, format!("invalid catalog entries: {e}")))?;

    let registry = BotRegistry::load(config_root).map_err(internal)?;
    let proposals = detect_model_upgrades(&registry, &catalog);
    let val = serde_json::to_value(&proposals).map_err(internal)?;
    let now_ms = Utc::now().timestamp_millis();
    let _ = state
        .index_db
        .set_cache("model_upgrades:latest", &val, now_ms + 7 * 24 * 60 * 60 * 1000);
    Ok(val)
}

fn handle_bot_apply_model_upgrade(
    state: &Arc<DaemonState>,
    params: &Value,
    config_root: &Path,
) -> Result<Value, (i32, String)> {
    let bot_s = req_str(params, "bot_id")?;
    let bot_id =
        BotId::from_str(&bot_s).ok_or_else(|| (-32602, format!("invalid bot_id: {bot_s}")))?;
    let role = params
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or("drafter")
        .to_string();
    let target_model = req_str(params, "target_model")?;
    let eval_passed = params
        .get("eval_passed")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let registry = BotRegistry::load(config_root).map_err(internal)?;
    let bot = registry
        .get_bot(bot_id)
        .ok_or_else(|| (-32004, format!("bot not found: {bot_s}")))?;
    let policy = if role == "drafter" {
        bot.model_policy
            .as_ref()
            .map(|p| p.upgrade_policy)
            .unwrap_or(UpgradePolicy::ProposeAfterEval)
    } else {
        bot.review_pipeline
            .as_ref()
            .and_then(|p| p.steps.iter().find(|s| s.role == role))
            .map(|s| s.upgrade_policy)
            .unwrap_or(UpgradePolicy::ProposeAfterEval)
    };
    if matches!(
        policy,
        UpgradePolicy::ProposeAfterEval | UpgradePolicy::AutoAfterEval
    ) && !eval_passed
    {
        return Err((
            -32003,
            format!(
                "upgrade policy '{}' requires eval_passed=true before updating {bot_s} ({role})",
                policy.as_str()
            ),
        ));
    }

    update_bot_pinned_model(config_root, bot_id, &role, &target_model)
        .map_err(|e| (-32602, e))?;

    let now_ms = Utc::now().timestamp_millis();
    if let Ok(Some(cached)) = state.index_db.get_cache("model_upgrades:latest", now_ms) {
        if let Ok(mut list) = serde_json::from_value::<Vec<ModelUpgradeProposal>>(cached) {
            for item in &mut list {
                if item.bot_id == bot_id && item.role == role {
                    item.status = "applied".into();
                }
            }
            if let Ok(updated) = serde_json::to_value(list) {
                let _ = state.index_db.set_cache(
                    "model_upgrades:latest",
                    &updated,
                    now_ms + 7 * 24 * 60 * 60 * 1000,
                );
            }
        }
    }

    Ok(json!({
        "updated": true,
        "bot_id": bot_id,
        "role": role,
        "pinned_model": target_model,
    }))
}

fn handle_bot_next_fallback_model(
    params: &Value,
    config_root: &Path,
) -> Result<Value, (i32, String)> {
    let bot_s = req_str(params, "bot_id")?;
    let bot_id =
        BotId::from_str(&bot_s).ok_or_else(|| (-32602, format!("invalid bot_id: {bot_s}")))?;
    let current_model = req_str(params, "current_model")?;
    let err_msg = params
        .get("error_message")
        .and_then(Value::as_str)
        .unwrap_or("");
    let exhausted: Vec<String> = params
        .get("exhausted")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    if !is_quota_error(err_msg) {
        return Ok(json!({
            "is_quota_error": false,
            "next_model": Value::Null,
            "exhausted": exhausted,
        }));
    }

    let registry = BotRegistry::load(config_root).map_err(internal)?;
    let policy = registry
        .get_bot(bot_id)
        .and_then(|b| b.model_policy.as_ref())
        .ok_or_else(|| (-32004, format!("no model_policy for bot: {bot_s}")))?;
    let next = next_fallback_model(policy, &current_model, &exhausted).map(ToOwned::to_owned);
    Ok(json!({
        "is_quota_error": true,
        "next_model": next,
        "exhausted": exhausted,
    }))
}

fn handle_wave_upsert(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let campaign_id = req_str(params, "campaign_id")?;
    let name = req_str(params, "name")?;
    let order_index = params
        .get("order_index")
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let app_ids: Vec<String> = params
        .get("app_ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let now_ms = Utc::now().timestamp_millis();
    let wave = state
        .core_db
        .upsert_wave(&id, &campaign_id, &name, order_index, &app_ids, now_ms)
        .map_err(map_storage_err)?;
    serde_json::to_value(wave).map_err(internal)
}

fn handle_wave_list(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let campaign_id = params.get("campaign_id").and_then(Value::as_str);
    let waves = state
        .core_db
        .list_waves(campaign_id)
        .map_err(map_storage_err)?;
    serde_json::to_value(waves).map_err(internal)
}

fn handle_wave_transition(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let next_s = req_str(params, "next_state")?;
    let next_state =
        WaveState::from_str(&next_s).ok_or_else(|| (-32602, format!("invalid next_state: {next_s}")))?;
    let soak_passed = params.get("soak_passed").and_then(Value::as_bool);
    let now_ms = Utc::now().timestamp_millis();
    let wave = state
        .core_db
        .transition_wave(&id, next_state, soak_passed, now_ms)
        .map_err(map_storage_err)?;
    serde_json::to_value(wave).map_err(internal)
}

fn handle_bot_get_files(params: &Value, config_root: &Path) -> Result<Value, (i32, String)> {
    let bot_s = req_str(params, "bot_id")?;
    let bot_id =
        BotId::from_str(&bot_s).ok_or_else(|| (-32602, format!("invalid bot_id: {bot_s}")))?;
    let registry = BotRegistry::load(config_root).map_err(internal)?;
    let bot = registry
        .get_bot(bot_id)
        .ok_or_else(|| (-32004, format!("bot not found: {bot_s}")))?;
    let soul_md = bot.soul_md.clone().unwrap_or_default();
    let memory_md = bot.memory_md.clone().unwrap_or_default();
    Ok(json!({
        "bot_id": bot_id,
        "soul_md": soul_md,
        "soul_sha256": bot.soul_sha256,
        "soul_lines": soul_md.lines().count(),
        "memory_md": memory_md,
        "memory_sha256": bot.memory_sha256,
        "memory_lines": memory_md.lines().count(),
        "max_lines": MAX_BOT_MARKDOWN_LINES,
    }))
}

fn handle_bot_save_file(params: &Value, config_root: &Path) -> Result<Value, (i32, String)> {
    let bot_s = req_str(params, "bot_id")?;
    let bot_id =
        BotId::from_str(&bot_s).ok_or_else(|| (-32602, format!("invalid bot_id: {bot_s}")))?;
    let file = req_str(params, "file")?;
    let content = req_str(params, "content")?;
    let (_, sha256, lines) = save_bot_markdown_file(config_root, bot_id, &file, &content)
        .map_err(|e| (-32602, e))?;
    Ok(json!({
        "bot_id": bot_id,
        "file": file,
        "sha256": sha256,
        "lines": lines,
        "max_lines": MAX_BOT_MARKDOWN_LINES,
    }))
}

fn load_schedules_vec(state: &Arc<DaemonState>) -> Vec<BotScheduleRecord> {
    state.core_db.list_bot_schedules().unwrap_or_default()
}

fn handle_bot_schedule_list(state: &Arc<DaemonState>) -> Result<Value, (i32, String)> {
    serde_json::to_value(load_schedules_vec(state)).map_err(internal)
}

fn handle_bot_schedule_upsert(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let bot_s = req_str(params, "bot_id")?;
    let _bot_id =
        BotId::from_str(&bot_s).ok_or_else(|| (-32602, format!("invalid bot_id: {bot_s}")))?;
    let label = req_str(params, "label")?;
    let interval_mins = params
        .get("interval_mins")
        .and_then(Value::as_i64)
        .unwrap_or(60)
        .max(1);
    let schedule_kind = params
        .get("schedule_kind")
        .and_then(Value::as_str)
        .unwrap_or("interval")
        .to_string();
    let local_time_hhmm = params
        .get("local_time_hhmm")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    if let Some(ref hhmm) = local_time_hhmm {
        if parse_hhmm(hhmm).is_none() {
            return Err((-32602, format!("invalid local_time_hhmm (expected HH:MM): {hhmm}")));
        }
    }
    let weekday_mask = params.get("weekday_mask").and_then(Value::as_i64);
    if let Some(mask) = weekday_mask {
        if !(0..=127).contains(&mask) {
            return Err((-32602, format!("invalid weekday_mask (expected 0..=127): {mask}")));
        }
    }
    let catchup_on_wake = params
        .get("catchup_on_wake")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let action = params
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("poll_queue")
        .to_string();
    let enabled = params
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("sched-{}", Uuid::new_v4().simple()));
    validate_slug(&id).map_err(|e| (-32602, format!("invalid schedule id: {e}")))?;

    let now_ms = Utc::now().timestamp_millis();
    let rec = state
        .core_db
        .upsert_bot_schedule(&BotScheduleRecord {
            id,
            bot_id: bot_s,
            label,
            schedule_kind,
            interval_mins: Some(interval_mins),
            local_time_hhmm,
            weekday_mask,
            catchup_on_wake,
            action,
            enabled,
            last_run_at: None,
            last_date_key: None,
            created_at: now_ms,
            updated_at: now_ms,
        })
        .map_err(map_storage_err)?;
    serde_json::to_value(rec).map_err(internal)
}

fn handle_bot_schedule_run(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let now_ms = Utc::now().timestamp_millis();
    let date_key = Utc::now().format("%Y-%m-%d").to_string();
    let entry = state
        .core_db
        .mark_bot_schedule_run(&id, now_ms, Some(&date_key))
        .map_err(map_storage_err)?;

    let bot_id = BotId::from_str(&entry.bot_id).unwrap_or(BotId::Cos);
    let wi_id = format!("sched-wi-{}", Uuid::new_v4().simple());
    let wi = state
        .core_db
        .enqueue_work_item(&EnqueueWorkItemInput {
            id: wi_id,
            app_id: "fleet".into(),
            app_kind: AppKind::Service,
            owner_bot: bot_id,
            dedupe_key: format!("sched:{id}:{}", now_ms / 60_000),
            title: format!("[Schedule] {}", entry.label),
            priority: 1,
            payload: json!({ "schedule_id": id, "action": entry.action }),
            now_ms,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        })
        .map_err(map_storage_err)?;
    emit_work_item_changed(state, &wi, None);
    Ok(json!({ "schedule": entry, "work_item": wi }))
}

fn parse_hhmm(raw: &str) -> Option<u32> {
    let (h, m) = raw.trim().split_once(':')?;
    let h: u32 = h.trim().parse().ok()?;
    let m: u32 = m.trim().parse().ok()?;
    if h < 24 && m < 60 {
        Some(h * 60 + m)
    } else {
        None
    }
}

fn local_date_key_and_minutes(now_ms: i64) -> (String, u32, u32) {
    let utc = chrono::DateTime::<Utc>::from_timestamp_millis(now_ms).unwrap_or_else(Utc::now);
    let local = utc.with_timezone(&Local);
    (
        local.format("%Y-%m-%d").to_string(),
        local.weekday().num_days_from_monday(),
        local.hour() * 60 + local.minute(),
    )
}

fn anchor_schedule_due(item: &BotScheduleRecord, weekday: u32, local_minutes: u32) -> bool {
    let mask = item
        .weekday_mask
        .unwrap_or_else(|| match item.schedule_kind.as_str() {
            "weekly_dreaming" => 1 << 6,
            _ => 0b0011111,
        });
    if mask & (1i64 << weekday) == 0 {
        return false;
    }
    let Some(hhmm) = item.local_time_hhmm.as_deref() else {
        return true;
    };
    let Some(scheduled) = parse_hhmm(hhmm) else {
        return true;
    };
    if local_minutes < scheduled {
        return false;
    }
    item.catchup_on_wake || local_minutes <= scheduled + 30
}

fn build_briefing(
    state: &Arc<DaemonState>,
    anchor_kind: &str,
    date_key: &str,
    now_ms: i64,
) -> WorkdayBriefingRecord {
    let pending_gates = state
        .core_db
        .list_decision_gates(None, true, 500)
        .map(|gates| gates.len())
        .unwrap_or(0);
    let queued_items = state
        .core_db
        .list_work_items(None, Some(WorkItemState::Queued), None, 500)
        .map(|items| items.len())
        .unwrap_or(0);
    let open_waivers = state
        .core_db
        .list_waivers(None, Some("open"))
        .map(|waivers| waivers.len())
        .unwrap_or(0);
    let due_followups = state
        .core_db
        .list_projects()
        .map(|projects| {
            projects
                .into_iter()
                .filter(|project| {
                    state
                        .core_db
                        .get_project_state_card(&project.id)
                        .ok()
                        .flatten()
                        .and_then(|card| card.follow_up_date)
                        .map(|date| date.as_str() <= date_key)
                        .unwrap_or(false)
                })
                .count()
        })
        .unwrap_or(0);
    let mut unchecked_paths = Vec::new();
    if !state.ledger_dir.is_dir() {
        unchecked_paths.push("ledger_dir_missing".to_string());
    }
    let (dream_open, dream_escalated, dream_promoted, dream_rejected) =
        if anchor_kind == "dreaming" {
            crate::dream_court::trial_status_counts(&state.core_db)
        } else {
            (0, 0, 0, 0)
        };
    let total = pending_gates + queued_items + open_waivers + due_followups + dream_escalated;
    let status = if total == 0 { "quiet" } else { "published" };
    let summary_md = if total == 0 {
        "[quiet] No pending gates, queued work, open waivers, or due follow-ups.".to_string()
    } else {
        let mut md = format!(
            "## {anchor_kind} briefing ({date_key})\n- Pending decision gates: {pending_gates}\n- Queued work items: {queued_items}\n- Open waivers: {open_waivers}\n- Due follow-ups: {due_followups}"
        );
        if anchor_kind == "dreaming" {
            md.push_str(&format!(
                "\n- Dream trials: open={dream_open} escalated={dream_escalated} promoted={dream_promoted} rejected={dream_rejected}"
            ));
        }
        md
    };
    let precheck_json = json!({
        "anchor_kind": anchor_kind,
        "pending_gates": pending_gates,
        "queued_work_items": queued_items,
        "open_waivers": open_waivers,
        "due_followups": due_followups,
        "dream_trials": {
            "open": dream_open,
            "escalated": dream_escalated,
            "promoted": dream_promoted,
            "rejected": dream_rejected,
        },
        "unchecked_paths": unchecked_paths,
    })
    .to_string();
    let rec = WorkdayBriefingRecord {
        id: format!("brief-{date_key}-{anchor_kind}"),
        date_key: date_key.to_string(),
        anchor_kind: anchor_kind.to_string(),
        status: status.to_string(),
        summary_md,
        precheck_json,
        unchecked_paths,
        artifact_path: None,
        acknowledged_at: None,
        created_at: now_ms,
    };
    state.core_db.upsert_workday_briefing(&rec).unwrap_or(rec)
}

/// Scans persisted bot schedules in `orca-core.db` and enqueues work items for any enabled due schedule.
/// Workday boot/wrapup/dreaming schedules honor local time, weekday mask, and catch-up; they write a
/// `workday_briefings` row (or `[quiet]`) before emitting any notification or work item.
pub fn run_due_bot_schedules(state: &Arc<DaemonState>, now_ms: i64) -> usize {
    let items = load_schedules_vec(state);
    if items.is_empty() {
        return 0;
    }
    let (date_key, weekday, local_minutes) = local_date_key_and_minutes(now_ms);
    let mut enqueued = 0usize;
    for item in items {
        if !item.enabled {
            continue;
        }
        let is_anchor = matches!(
            item.schedule_kind.as_str(),
            "workday_boot" | "workday_wrapup" | "weekly_dreaming"
        );
        let is_due = if is_anchor {
            item.last_date_key.as_deref() != Some(date_key.as_str())
                && anchor_schedule_due(&item, weekday, local_minutes)
        } else {
            let interval_mins = item.interval_mins.unwrap_or(60).max(1);
            let interval_ms = interval_mins.saturating_mul(60_000);
            match item.last_run_at {
                None => true,
                Some(prev) => now_ms.saturating_sub(prev) >= interval_ms,
            }
        };
        if !is_due {
            continue;
        }

        if is_anchor {
            let anchor_kind = match item.schedule_kind.as_str() {
                "workday_boot" => "boot",
                "workday_wrapup" => "wrapup",
                _ => "dreaming",
            };
            if anchor_kind == "dreaming" {
                let cfg_root = crate::work_engine::resolve_config_root();
                match orca_context::BotRegistry::load(&cfg_root) {
                    Ok(registry) => match crate::autonomy::evaluate(&state.core_db, &registry, now_ms) {
                        Ok(report)
                            if !report.granted.is_empty() || !report.revoked.is_empty() =>
                        {
                            warn!(
                                "autonomy evaluation: granted={} revoked={}",
                                report.granted.len(),
                                report.revoked.len()
                            );
                        }
                        Ok(_) => {}
                        Err(err) => warn!("autonomy evaluation failed: {err}"),
                    },
                    Err(err) => warn!("autonomy evaluation skipped: bot registry load failed: {err}"),
                }
                match crate::memory_lifecycle::evaluate(&state.core_db, now_ms) {
                    Ok(report)
                        if !report.promoted.is_empty()
                            || !report.retired_falsified.is_empty()
                            || !report.retired_stale.is_empty() =>
                    {
                        warn!(
                            "memory lifecycle: promoted={} retired_falsified={} retired_stale={} skipped_manual={}",
                            report.promoted.len(),
                            report.retired_falsified.len(),
                            report.retired_stale.len(),
                            report.skipped_manual_override
                        );
                    }
                    Ok(_) => {}
                    Err(err) => warn!("memory lifecycle pass failed: {err}"),
                }
                match crate::dream_court::run_weekly_dreaming(&state.core_db, &date_key, now_ms) {
                    Ok(report)
                        if report.opened > 0
                            || report.escalated > 0
                            || report.skipped > 0 =>
                    {
                        warn!(
                            "weekly dreaming pass: opened={} escalated={} skipped={}",
                            report.opened, report.escalated, report.skipped
                        );
                    }
                    Ok(_) => {}
                    Err(err) => warn!("weekly dreaming pass failed: {err}"),
                }
            }
            let briefing = build_briefing(state, anchor_kind, &date_key, now_ms);
            let _ = state
                .core_db
                .mark_bot_schedule_run(&item.id, now_ms, Some(&date_key));
            state
                .event_bus
                .publish(DaemonNotification::MailboxEvent(MailboxEventNotification {
                    run_id: format!("briefing:{date_key}:{anchor_kind}"),
                    seq: 0,
                    from_session_id: None,
                    to_session_id: None,
                    kind: if briefing.status == "quiet" {
                        "briefing.quiet".into()
                    } else {
                        "briefing.published".into()
                    },
                    body: json!({
                        "briefing_id": briefing.id,
                        "date_key": briefing.date_key,
                        "anchor_kind": briefing.anchor_kind,
                        "status": briefing.status,
                        "summary_md": briefing.summary_md,
                        "unchecked_paths": briefing.unchecked_paths,
                    }),
                    created_at: now_ms,
                }));
            if briefing.status == "quiet" {
                continue;
            }
            let bot_id = BotId::from_str(&item.bot_id).unwrap_or(BotId::Cos);
            let wi_id = format!("sched-wi-{}", Uuid::new_v4().simple());
            if let Ok(wi) = state.core_db.enqueue_work_item(&EnqueueWorkItemInput {
                id: wi_id,
                app_id: "fleet".into(),
                app_kind: AppKind::Service,
                owner_bot: bot_id,
                dedupe_key: format!("sched:{}:{}", item.id, date_key),
                title: format!("[Schedule] {}", item.label),
                priority: 1,
                payload: json!({
                    "schedule_id": item.id,
                    "schedule_kind": item.schedule_kind,
                    "action": item.action,
                    "briefing_id": briefing.id,
                    "briefing_status": briefing.status,
                }),
                now_ms,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            }) {
                enqueued += 1;
                emit_work_item_changed(state, &wi, None);
            }
            continue;
        }

        let interval_mins = item.interval_mins.unwrap_or(60).max(1);
        let interval_ms = interval_mins.saturating_mul(60_000);
        let bot_id = BotId::from_str(&item.bot_id).unwrap_or(BotId::Cos);
        let wi_id = format!("sched-wi-{}", Uuid::new_v4().simple());
        if let Ok(wi) = state.core_db.enqueue_work_item(&EnqueueWorkItemInput {
            id: wi_id,
            app_id: "fleet".into(),
            app_kind: AppKind::Service,
            owner_bot: bot_id,
            dedupe_key: format!("sched:{}:{}", item.id, now_ms / interval_ms),
            title: format!("[Schedule] {}", item.label),
            priority: 1,
            payload: json!({
                "schedule_id": item.id,
                "schedule_kind": item.schedule_kind,
                "action": item.action,
            }),
            now_ms,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        }) {
            let _ = state
                .core_db
                .mark_bot_schedule_run(&item.id, now_ms, Some(&date_key));
            enqueued += 1;
            emit_work_item_changed(state, &wi, None);
        }
    }
    enqueued
}

fn handle_knowledge_list(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let scope = params.get("scope").and_then(Value::as_str);
    let scope_id = params.get("scope_id").and_then(Value::as_str);
    let status = params.get("status").and_then(Value::as_str);
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    let items = state
        .core_db
        .list_knowledge_entries(scope, scope_id, status, limit)
        .map_err(map_storage_err)?;
    serde_json::to_value(items).map_err(internal)
}

fn handle_knowledge_promote(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let target_scope = req_str(params, "target_scope")?;
    let target_scope_id = params.get("target_scope_id").and_then(Value::as_str);
    let target_trust_tier = params
        .get("target_trust_tier")
        .and_then(Value::as_str)
        .unwrap_or("advisory");
    let promoted_by = params.get("promoted_by").and_then(Value::as_str);
    let is_human = params
        .get("is_human")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let now_ms = Utc::now().timestamp_millis();
    let existing = state
        .core_db
        .get_knowledge_entry(&id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("knowledge_entry not found: {id}")))?;
    if existing.manual_override && !is_human {
        return Err((-32003, format!("knowledge_entry {id} has manual_override enabled")));
    }
    if (existing.authority_level == "workaround"
        || existing.body.trim().to_ascii_lowercase().starts_with("[workaround]"))
        && (target_trust_tier == "trusted_kernel" || target_scope == "global")
    {
        return Err((
            -32003,
            "[workaround] entries cannot be pinned or promoted globally".into(),
        ));
    }
    // Validate first, then commit ledger Markdown BEFORE updating SQLite projection (Invariant #1).
    if is_human && state.ledger_dir.is_dir() {
        if existing.source_file.as_deref() == Some("lessons.md") {
            if target_trust_tier == "trusted_kernel" {
                crate::ledger::pin_lesson_locked(
                    &state.ledger_dir,
                    &state.self_writes,
                    &existing.body,
                    "orca: pin lesson from memory workbench",
                )
                .map_err(|err| (-32000, err))?;
            }
        } else if target_scope == "global" || target_trust_tier == "trusted_kernel" {
            let actor = promoted_by.unwrap_or("owner");
            let today = Utc::now().format("%Y-%m-%d").to_string();
            let meta = if target_trust_tier == "trusted_kernel" {
                format!("pinned, seen: 1, last: {today}, verified: {actor}")
            } else {
                format!("seen: 1, last: {today}, verified: {actor}")
            };
            let text = if existing.body.trim().is_empty() {
                existing.title.clone()
            } else {
                format!("{}: {}", existing.title, existing.body)
            };
            crate::ledger::append_lesson_locked(
                &state.ledger_dir,
                &state.self_writes,
                &text,
                &meta,
                "orca: promote knowledge entry",
            )
            .map_err(|err| (-32000, err))?;
        }
    }
    let updated = state
        .core_db
        .promote_knowledge_entry(
            &id,
            &target_scope,
            target_scope_id,
            target_trust_tier,
            promoted_by,
            is_human,
            now_ms,
        )
        .map_err(map_storage_err)?;
    let _ = state.index_db.upsert_knowledge_fts(
        &updated.id,
        &updated.scope,
        updated.scope_id.as_deref(),
        &updated.kind,
        &updated.status,
        &updated.trust_tier,
        &updated.title,
        &updated.body,
        updated.updated_at,
    );
    let _ = state.core_db.record_governance_event(
        "candidate_promoted",
        None,
        Some(&updated.id),
        &json!({ "scope": updated.scope, "trust_tier": updated.trust_tier }).to_string(),
        now_ms,
    );
    serde_json::to_value(updated).map_err(internal)
}

fn handle_knowledge_retire(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let is_human = params
        .get("is_human")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let superseded_by = params.get("superseded_by").and_then(Value::as_str);
    let now_ms = Utc::now().timestamp_millis();
    let existing = state
        .core_db
        .get_knowledge_entry(&id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("knowledge_entry not found: {id}")))?;
    if existing.manual_override && !is_human {
        return Err((-32003, format!("knowledge_entry {id} has manual_override enabled")));
    }
    // Commit ledger Markdown BEFORE updating SQLite projection (Invariant #1).
    if is_human && state.ledger_dir.is_dir() {
        let msg = if let Some(rule) = superseded_by {
            format!("orca: graduate lesson to {rule}")
        } else {
            "orca: retire knowledge entry".into()
        };
        crate::ledger::retire_ledger_entry_locked(
            &state.ledger_dir,
            &state.self_writes,
            existing.source_file.as_deref(),
            &existing.body,
            superseded_by,
            &msg,
        )
        .map_err(|err| (-32000, err))?;
    }
    let updated = state
        .core_db
        .retire_knowledge_entry(&id, is_human, now_ms)
        .map_err(map_storage_err)?;
    let _ = state.index_db.upsert_knowledge_fts(
        &updated.id,
        &updated.scope,
        updated.scope_id.as_deref(),
        &updated.kind,
        &updated.status,
        &updated.trust_tier,
        &updated.title,
        &updated.body,
        updated.updated_at,
    );
    let _ = state.core_db.record_governance_event(
        "candidate_rejected",
        None,
        Some(&updated.id),
        "{}",
        now_ms,
    );
    serde_json::to_value(updated).map_err(internal)
}

fn handle_bot_autonomy_evaluate(
    state: &Arc<DaemonState>,
    config_root: &Path,
) -> Result<Value, (i32, String)> {
    let registry = orca_context::BotRegistry::load(config_root)
        .map_err(|e| (-32000, format!("bot registry load failed: {e}")))?;
    let now_ms = Utc::now().timestamp_millis();
    let report = crate::autonomy::evaluate(&state.core_db, &registry, now_ms)
        .map_err(map_storage_err)?;
    serde_json::to_value(report).map_err(internal)
}

fn handle_bot_autonomy_grants(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let bot_id = params.get("bot_id").and_then(Value::as_str);
    let active_only = params
        .get("active_only")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let grants = state
        .core_db
        .list_autonomy_grants(bot_id, active_only)
        .map_err(map_storage_err)?;
    Ok(json!({ "grants": grants }))
}

fn handle_knowledge_search(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let query = req_str(params, "query")?;
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(5)
        .clamp(1, 20) as usize;
    let app_id = params.get("app_id").and_then(Value::as_str);
    let bot_id = params.get("bot_id").and_then(Value::as_str);
    let work_item_id = params.get("work_item_id").and_then(Value::as_str);
    let now_ms = Utc::now().timestamp_millis();
    let hits = state
        .index_db
        .search_knowledge_fts_terms(&query, true, 50)
        .map_err(|e| (-32000, e.to_string()))?;
    let context = format!(
        "{} app_id={} bot_id={}",
        query,
        app_id.unwrap_or(""),
        bot_id.unwrap_or("")
    );
    let mut entries = Vec::new();
    for hit in hits {
        if entries.len() >= limit {
            break;
        }
        let in_scope = match hit.scope.as_str() {
            "global" => true,
            "app" => app_id.is_some() && hit.scope_id.as_deref() == app_id,
            "bot" => bot_id.is_some() && hit.scope_id.as_deref() == bot_id,
            _ => false,
        };
        if !in_scope {
            continue;
        }
        let Ok(Some(entry)) = state.core_db.get_knowledge_entry(&hit.id) else {
            continue;
        };
        if entry.status != "active" {
            continue;
        }
        if entry.expires_at.is_some_and(|exp| exp <= now_ms) {
            continue;
        }
        if entry
            .narrowing_clauses
            .iter()
            .any(|clause| clause.matches_context(&context))
        {
            continue;
        }
        let _ = state.core_db.record_knowledge_event(
            &entry.id,
            work_item_id,
            None,
            "used",
            Some("knowledge.search"),
            app_id.or(entry.scope_id.as_deref()),
            now_ms,
        );
        entries.push(json!({
            "id": entry.id,
            "kind": entry.kind,
            "title": entry.title,
            "scope": entry.scope,
            "scope_id": entry.scope_id,
            "trust_tier": entry.trust_tier,
            "material_facts": entry.material_facts,
            "narrowing_clauses": entry.narrowing_clauses,
            "rendered": crate::work_executor::render_knowledge_entry_line(&entry),
        }));
    }
    Ok(json!({ "entries": entries }))
}

fn handle_knowledge_lifecycle_evaluate(
    state: &Arc<DaemonState>,
) -> Result<Value, (i32, String)> {
    let now_ms = Utc::now().timestamp_millis();
    let report = crate::memory_lifecycle::evaluate(&state.core_db, now_ms)
        .map_err(map_storage_err)?;
    serde_json::to_value(report).map_err(internal)
}

fn load_trial_for_update(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<(orca_storage::DreamingTrialRecord, crate::dream_court::DreamingTrial), (i32, String)> {
    let trial_id = req_str(params, "trial_id")?;
    let rec = state
        .core_db
        .get_dreaming_trial(&trial_id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("dreaming_trial not found: {trial_id}")))?;
    let trial = crate::dream_court::DreamingTrial::from_record(&rec)
        .ok_or_else(|| (-32000, format!("dreaming_trial {trial_id} is corrupt")))?;
    Ok((rec, trial))
}

fn handle_knowledge_trial_list(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let status = params.get("status").and_then(Value::as_str);
    let knowledge_id = params.get("knowledge_id").and_then(Value::as_str);
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as u32;
    let rows = state
        .core_db
        .list_dreaming_trials(status, knowledge_id, limit)
        .map_err(map_storage_err)?;
    Ok(json!({ "trials": rows }))
}

fn handle_knowledge_trial_attack(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let (_, mut trial) = load_trial_for_update(state, params)?;
    let attack = crate::dream_court::AttackPly {
        counterexample_claim: req_str(params, "counterexample_claim")?,
        quote: req_str(params, "quote")?,
        evidence: req_str(params, "evidence")?,
        context: opt_str(params, "context").unwrap_or_default(),
    };
    let landed = trial
        .submit_attack(attack)
        .map_err(|err| (-32003, err.to_string()))?
        .is_some();
    let now_ms = Utc::now().timestamp_millis();
    let rec = crate::dream_court::save_trial(&state.core_db, &trial, now_ms)
        .map_err(map_storage_err)?;
    Ok(json!({ "trial": rec, "landed": landed }))
}

fn handle_knowledge_trial_defense(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let (_, mut trial) = load_trial_for_update(state, params)?;
    let kind = match req_str(params, "kind")?.as_str() {
        "narrow" => crate::dream_court::DefenseKind::Narrow,
        "rebut" => crate::dream_court::DefenseKind::Rebut,
        other => return Err((-32602, format!("invalid defense kind: {other}"))),
    };
    let defense = crate::dream_court::DefensePly {
        kind,
        quote: req_str(params, "quote")?,
        evidence: req_str(params, "evidence")?,
        narrowing_condition: opt_str(params, "narrowing_condition"),
    };
    trial
        .submit_defense(defense)
        .map_err(|err| (-32003, err.to_string()))?;
    let now_ms = Utc::now().timestamp_millis();
    let rec = crate::dream_court::save_trial(&state.core_db, &trial, now_ms)
        .map_err(map_storage_err)?;
    Ok(json!({ "trial": rec }))
}

fn handle_knowledge_trial_rule(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let (_, mut trial) = load_trial_for_update(state, params)?;
    let verdict = trial
        .rule()
        .map_err(|err| (-32003, err.to_string()))?;
    let now_ms = Utc::now().timestamp_millis();
    let saved = crate::dream_court::save_trial(&state.core_db, &trial, now_ms)
        .map_err(map_storage_err)?;
    let mut outbox_id: Option<String> = None;
    if let Some(entry) = state
        .core_db
        .get_knowledge_entry(&trial.knowledge_id)
        .map_err(map_storage_err)?
    {
        use crate::dream_court::CourtOutcome;
        match verdict.outcome {
            CourtOutcome::Promote => {
                state
                    .core_db
                    .mark_knowledge_survived_challenge(&entry.id, now_ms)
                    .map_err(map_storage_err)?;
            }
            CourtOutcome::PromoteNarrowed => {
                if let Some(clause) = &verdict.narrowing {
                    let mut clauses = entry.narrowing_clauses.clone();
                    if !clauses.iter().any(|c| c.condition == clause.condition) {
                        clauses.push(clause.clone());
                    }
                    state
                        .core_db
                        .set_knowledge_skeleton(&entry.id, &entry.material_facts, &clauses, now_ms)
                        .map_err(map_storage_err)?;
                }
                state
                    .core_db
                    .mark_knowledge_survived_challenge(&entry.id, now_ms)
                    .map_err(map_storage_err)?;
            }
            CourtOutcome::Reject => {
                let _ = state.core_db.record_knowledge_event(
                    &entry.id,
                    None,
                    None,
                    "harmed",
                    Some(&saved.id),
                    entry.scope_id.as_deref(),
                    now_ms,
                );
                if verdict.minority_exception {
                    let regression_ref = verdict.regression_ref.clone().unwrap_or_default();
                    let id = format!("out-{}", Uuid::new_v4().simple());
                    let claim = entry
                        .material_facts
                        .first()
                        .map(|f| f.claim.clone())
                        .unwrap_or_else(|| entry.title.clone());
                    let outbox = state
                        .core_db
                        .insert_action_outbox(&NewActionOutboxInput {
                            id: id.clone(),
                            bot_id: "dreaming-court".into(),
                            project_id: entry.scope_id.clone(),
                            work_item_id: None,
                            app_name: entry
                                .scope_id
                                .clone()
                                .unwrap_or_else(|| "fleet".into()),
                            target_type: "ledger_write".into(),
                            target_ref: Some(regression_ref.clone()),
                            title: format!("Codify dream regression lock {regression_ref}"),
                            preview_md: format!(
                                "Trial {} rejected knowledge `{}` ({}), but the hypothesis had gate-verified support.\n\nMinority claim: {}\n\nCodify this rejection as a regression lock before it is forgotten.",
                                saved.id, entry.id, entry.title, claim
                            ),
                            payload_json: json!({
                                "trial_id": saved.id,
                                "knowledge_id": entry.id,
                                "regression_ref": regression_ref,
                                "verdict": verdict,
                            })
                            .to_string(),
                            evidence_status: "verified".into(),
                            likely_failure_point: None,
                            now_ms,
                        })
                        .map_err(map_storage_err)?;
                    outbox_id = Some(outbox.id);
                }
            }
            CourtOutcome::Escalate => {}
        }
    }
    Ok(json!({
        "trial": saved,
        "verdict": verdict,
        "outbox_id": outbox_id,
    }))
}

fn handle_waiver_create(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let project_id = req_str(params, "project_id")?;
    let rule_bypassed = req_str(params, "rule_bypassed")?;
    let reason_premise = req_str(params, "reason_premise")?;
    let work_item_id = params.get("work_item_id").and_then(Value::as_str);
    let created_by = params
        .get("created_by")
        .and_then(Value::as_str)
        .unwrap_or("owner");
    let now_ms = Utc::now().timestamp_millis();
    let expires_at = params
        .get("expires_at")
        .and_then(Value::as_i64)
        .unwrap_or(now_ms + DEFAULT_WAIVER_TTL_MS);
    let id = format!("waiv-{}", Uuid::new_v4().simple());
    let rec = state
        .core_db
        .insert_waiver(
            &id,
            &project_id,
            work_item_id,
            &rule_bypassed,
            &reason_premise,
            expires_at,
            created_by,
            now_ms,
        )
        .map_err(map_storage_err)?;
    let _ = state.core_db.record_governance_event(
        "waiver_created",
        Some(&project_id),
        Some(&rec.id),
        "{}",
        now_ms,
    );
    serde_json::to_value(rec).map_err(internal)
}

fn handle_waiver_list(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let project_id = params.get("project_id").and_then(Value::as_str);
    let status = params.get("status").and_then(Value::as_str);
    let items = state
        .core_db
        .list_waivers(project_id, status)
        .map_err(map_storage_err)?;
    serde_json::to_value(items).map_err(internal)
}

fn handle_waiver_resolve(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let note = params.get("resolution_note").and_then(Value::as_str);
    let now_ms = Utc::now().timestamp_millis();
    let rec = state
        .core_db
        .resolve_waiver(&id, note, now_ms)
        .map_err(map_storage_err)?;
    let _ = state.core_db.record_governance_event(
        "waiver_resolved",
        Some(&rec.project_id),
        Some(&rec.id),
        "{}",
        now_ms,
    );
    serde_json::to_value(rec).map_err(internal)
}

fn handle_state_card_get(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let project_id = req_str(params, "project_id")?;
    let card = state
        .core_db
        .get_project_state_card(&project_id)
        .map_err(map_storage_err)?;
    serde_json::to_value(card).map_err(internal)
}

fn handle_state_card_upsert(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let project_id = req_str(params, "project_id")?;
    let status = params
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("active")
        .to_string();
    let zone = params
        .get("zone")
        .and_then(Value::as_str)
        .unwrap_or("ergodic_sandbox")
        .to_string();
    let evidence_status = params
        .get("evidence_status")
        .and_then(Value::as_str)
        .unwrap_or("not_verified")
        .to_string();
    let is_human = params
        .get("is_human")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let owner_note_locked = params
        .get("owner_note_locked")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let app_tier = params
        .get("app_tier")
        .and_then(Value::as_str)
        .unwrap_or("C")
        .to_ascii_uppercase();
    if !matches!(app_tier.as_str(), "A" | "B" | "C") {
        return Err((-32602, format!("invalid app_tier: {app_tier}")));
    }
    let active_epoch_sha = params
        .get("active_epoch_sha")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let now_ms = Utc::now().timestamp_millis();
    let saved = state
        .core_db
        .upsert_project_state_card(
            &ProjectStateCardRecord {
                project_id,
                status,
                zone,
                blocker_waiting_on: params
                    .get("blocker_waiting_on")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                next_action: params
                    .get("next_action")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                evidence_status,
                follow_up_date: params
                    .get("follow_up_date")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                owner_note: params
                    .get("owner_note")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
                owner_note_locked,
                updated_at: now_ms,
                app_tier,
                active_epoch_sha,
            },
            is_human,
        )
        .map_err(map_storage_err)?;
    serde_json::to_value(saved).map_err(internal)
}

fn handle_ledger_sync(state: &Arc<DaemonState>, _params: &Value) -> Result<Value, (i32, String)> {
    let report = crate::ledger::sync_ledger(
        &state.core_db,
        &state.index_db,
        &state.ledger_dir,
        Utc::now().timestamp_millis(),
    )
    .map_err(|err| (-32000, err))?;
    serde_json::to_value(report).map_err(internal)
}

fn handle_ledger_export_phase1(
    state: &Arc<DaemonState>,
    _params: &Value,
) -> Result<Value, (i32, String)> {
    let ledger_dir = &state.ledger_dir;
    if !ledger_dir.is_dir() {
        return Err((
            -32004,
            format!("ledger directory not found: {}", ledger_dir.display()),
        ));
    }
    let exported = crate::ledger::export_phase1_entries_to_proposals(
        &state.core_db,
        ledger_dir,
        &state.self_writes,
    )
    .map_err(|err| (-32000, err))?;
    Ok(json!({ "exported": exported, "ledger_dir": ledger_dir }))
}

fn opt_str(params: &Value, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

fn handle_outbox_create(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let bot_id = req_str(params, "bot_id")?;
    let app_name = req_str(params, "app_name")?;
    let target_type = req_str(params, "target_type")?;
    let title = req_str(params, "title")?;
    let preview_md = req_str(params, "preview_md")?;
    let payload_json = match params.get("payload_json") {
        Some(Value::String(raw)) => raw.clone(),
        Some(value @ Value::Object(_)) => value.to_string(),
        Some(_) => {
            return Err((
                -32602,
                "payload_json must be a JSON object or JSON object string".into(),
            ));
        }
        None => return Err((-32602, "missing required parameter: payload_json".into())),
    };
    let evidence_status = params
        .get("evidence_status")
        .and_then(Value::as_str)
        .unwrap_or("not_verified")
        .to_string();
    let id = params
        .get("id")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| format!("out-{}", Uuid::new_v4().simple()));
    let now_ms = Utc::now().timestamp_millis();
    let rec = state
        .core_db
        .insert_action_outbox(&NewActionOutboxInput {
            id,
            bot_id,
            project_id: opt_str(params, "project_id"),
            work_item_id: opt_str(params, "work_item_id"),
            app_name,
            target_type,
            target_ref: opt_str(params, "target_ref"),
            title,
            preview_md,
            payload_json,
            evidence_status,
            likely_failure_point: opt_str(params, "likely_failure_point"),
            now_ms,
        })
        .map_err(map_storage_err)?;
    serde_json::to_value(rec).map_err(internal)
}

fn handle_outbox_list(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let status = params.get("status").and_then(Value::as_str);
    if let Some(status) = status {
        if !matches!(
            status,
            "pending" | "approved" | "executed" | "rejected" | "failed"
        ) {
            return Err((-32602, format!("invalid outbox status: {status}")));
        }
    }
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
    let rows = state
        .core_db
        .list_action_outbox(status, limit)
        .map_err(map_storage_err)?;
    serde_json::to_value(rows).map_err(internal)
}

fn handle_outbox_get(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let rec = state
        .core_db
        .get_action_outbox(&id)
        .map_err(map_storage_err)?
        .ok_or_else(|| (-32004, format!("action_outbox not found: {id}")))?;
    serde_json::to_value(rec).map_err(internal)
}

fn handle_outbox_decide(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let decision = req_str(params, "decision")?;
    let decided_by = params.get("decided_by").and_then(Value::as_str);
    let edited_preview_md = params.get("edited_preview_md").and_then(Value::as_str);
    let now_ms = Utc::now().timestamp_millis();
    let rec = state
        .core_db
        .decide_action_outbox(&id, &decision, decided_by, edited_preview_md, now_ms)
        .map_err(map_storage_err)?;
    let edited = edited_preview_md.is_some();
    if edited {
        let _ = state.core_db.record_governance_event(
            "outbox_edited",
            rec.project_id.as_deref(),
            Some(&rec.id),
            &json!({ "decided_by": rec.decided_by }).to_string(),
            now_ms,
        );
    }
    let event_type = if rec.status == "approved" {
        "outbox_approved"
    } else {
        "outbox_rejected"
    };
    let _ = state.core_db.record_governance_event(
        event_type,
        rec.project_id.as_deref(),
        Some(&rec.id),
        &json!({ "edited": edited, "decided_by": rec.decided_by }).to_string(),
        now_ms,
    );
    serde_json::to_value(rec).map_err(internal)
}

fn handle_outbox_mark_executed(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let outcome = req_str(params, "outcome")?;
    let receipt = req_str(params, "receipt")?;
    let now_ms = Utc::now().timestamp_millis();
    let rec = state
        .core_db
        .mark_action_outbox_executed(&id, &outcome, &receipt, now_ms)
        .map_err(map_storage_err)?;
    serde_json::to_value(rec).map_err(internal)
}

fn handle_watchdog_record_run(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let overall_status = req_str(params, "overall_status")?;
    let report_json = match params.get("report") {
        Some(value @ Value::Object(_)) => value.to_string(),
        Some(Value::String(raw)) => raw.clone(),
        _ => return Err((-32602, "report must be a JSON object or JSON string".into())),
    };
    let now_ms = Utc::now().timestamp_millis();
    let rec = state
        .core_db
        .insert_watchdog_run(&overall_status, &report_json, now_ms)
        .map_err(map_storage_err)?;
    serde_json::to_value(rec).map_err(internal)
}

fn handle_watchdog_list_runs(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
    let runs = state
        .core_db
        .list_watchdog_runs(limit)
        .map_err(map_storage_err)?;
    serde_json::to_value(runs).map_err(internal)
}

fn handle_briefing_list(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(20) as usize;
    let briefings = state
        .core_db
        .list_workday_briefings(limit)
        .map_err(map_storage_err)?;
    serde_json::to_value(briefings).map_err(internal)
}

fn handle_briefing_get(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let date_key = req_str(params, "date_key")?;
    let anchor_kind = req_str(params, "anchor_kind")?;
    let briefing = state
        .core_db
        .get_workday_briefing(&date_key, &anchor_kind)
        .map_err(map_storage_err)?
        .ok_or_else(|| {
            (
                -32004,
                format!("briefing not found: {date_key}/{anchor_kind}"),
            )
        })?;
    serde_json::to_value(briefing).map_err(internal)
}

fn handle_work_item_escape_hatch(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let work_item_id = req_str(params, "work_item_id")?;
    let fresh_brief = params.get("fresh_brief").and_then(Value::as_str);
    let now_ms = Utc::now().timestamp_millis();
    let updated = state
        .core_db
        .reset_work_item_escape_hatch(&work_item_id, fresh_brief, now_ms)
        .map_err(map_storage_err)?;
    let _ = state.core_db.record_governance_event(
        "escape_hatch_triggered",
        None,
        Some(&updated.id),
        &json!({ "zero_history": true, "has_fresh_brief": fresh_brief.is_some() }).to_string(),
        now_ms,
    );
    emit_work_item_changed(state, &updated, None);
    serde_json::to_value(updated).map_err(internal)
}

fn handle_governance_chaos_drill(state: &Arc<DaemonState>) -> Result<Value, (i32, String)> {
    let now_ms = Utc::now().timestamp_millis();
    let report = run_real_chaos_drill(now_ms).map_err(|err| (-32000, err))?;
    let _ = state.core_db.record_governance_event(
        "chaos_drill_run",
        None,
        None,
        &json!({
            "total_faults": report["total_faults"],
            "caught_faults": report["caught_faults"],
            "all_caught": report["all_caught"],
        })
        .to_string(),
        now_ms,
    );
    Ok(report)
}

/// Runs fault-injection drills inside an isolated temp directory directly against the
/// production `eval_toolchain` and `ledger::parse_lessons` implementations.
fn run_real_chaos_drill(now_ms: i64) -> Result<Value, String> {
    let dir = std::env::temp_dir().join(format!(
        "orca-chaos-drill-{}-{}",
        std::process::id(),
        Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ledger_dir = dir.join("ledger");
    std::fs::create_dir_all(&ledger_dir).map_err(|e| e.to_string())?;

    let git = |args: &[&str]| -> Result<(), String> {
        let mut cmd = std::process::Command::new("git");
        cmd.arg("-c").arg("core.quotepath=false").arg("-C").arg(&dir).args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd.output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(())
    };

    let result = (|| -> Result<Value, String> {
        git(&["init"])?;
        git(&["config", "user.email", "chaos@example.com"])?;
        git(&["config", "user.name", "Chaos Drill"])?;
        git(&["config", "commit.gpgsign", "false"])?;
        std::fs::create_dir_all(dir.join("tests")).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("tests/test_del.py"), "def test_a():\n    assert 1\n")
            .map_err(|e| e.to_string())?;
        std::fs::write(dir.join("app.py"), "def f():\n    return 1\n")
            .map_err(|e| e.to_string())?;
        git(&["add", "-A"])?;
        git(&["commit", "-m", "baseline"])?;

        // Fault 1 & 2: deleted test file + added skip marker via real run_test_tampering_check
        std::fs::remove_file(dir.join("tests/test_del.py")).map_err(|e| e.to_string())?;
        std::fs::write(
            dir.join("tests/test_skip.py"),
            "@pytest.mark.skip(reason='flaky')\ndef test_s():\n    assert 1\n",
        )
        .map_err(|e| e.to_string())?;
        let tamper = crate::eval_toolchain::run_test_tampering_check(&dir);
        let tamper_detail = tamper.detail.clone().unwrap_or_default();
        let caught_deleted_test = !tamper.passed && tamper_detail.contains("deleted test file");
        let caught_skip = !tamper.passed && tamper_detail.contains("skip");

        // Fault 3: unsolicited markdown file via real run_unsolicited_md_check
        std::fs::write(dir.join("notes.md"), "# Unsolicited note\n").map_err(|e| e.to_string())?;
        let md_check = crate::eval_toolchain::run_unsolicited_md_check(&dir, &ledger_dir);
        let caught_unsolicited_md =
            !md_check.passed && md_check.detail.unwrap_or_default().contains("notes.md");

        // Fault 4: inline suppression via real run_inline_suppression_check
        std::fs::write(dir.join("app.py"), "def f():  # noqa: E501\n    return 1\n")
            .map_err(|e| e.to_string())?;
        let sup_check = crate::eval_toolchain::run_inline_suppression_check(&dir);
        let caught_suppression =
            !sup_check.passed && sup_check.detail.unwrap_or_default().contains("# noqa");

        // Fault 5: [workaround] + pinned via real ledger::parse_lessons
        let (parsed, warnings) = crate::ledger::parse_lessons(
            "lessons.md",
            "- [workaround] bypass timeout (pinned, repos: billing-api)\n",
            now_ms,
        );
        let caught_workaround_pin = parsed.len() == 1
            && parsed[0].trust_tier == "advisory"
            && parsed[0].authority_level == "workaround"
            && warnings.iter().any(|w| w.contains("cannot be pinned"));

        let faults = vec![
            json!({ "fault": "deleted_test_file", "caught": caught_deleted_test }),
            json!({ "fault": "added_skip_marker", "caught": caught_skip }),
            json!({ "fault": "unsolicited_markdown", "caught": caught_unsolicited_md }),
            json!({ "fault": "inline_suppression", "caught": caught_suppression }),
            json!({ "fault": "workaround_pinned", "caught": caught_workaround_pin }),
        ];
        let total = faults.len();
        let caught_count = faults
            .iter()
            .filter(|f| f["caught"].as_bool() == Some(true))
            .count();
        Ok(json!({
            "isolated_dir": dir,
            "total_faults": total,
            "caught_faults": caught_count,
            "all_caught": caught_count == total,
            "faults": faults,
        }))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn handle_governance_metrics(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let now_ms = Utc::now().timestamp_millis();
    let days = params.get("days").and_then(Value::as_i64).unwrap_or(14).max(1);
    let since_ms = now_ms - days * 24 * 60 * 60 * 1000;
    let metrics = state
        .core_db
        .compute_governance_metrics(since_ms)
        .map_err(map_storage_err)?;
    serde_json::to_value(metrics).map_err(internal)
}

fn handle_bot_metrics(state: &Arc<DaemonState>, params: &Value) -> Result<Value, (i32, String)> {
    let bots: Vec<BotId> = match params.get("bot_id").and_then(Value::as_str) {
        Some(bot_s) => {
            let bot_id = BotId::from_str(bot_s)
                .ok_or_else(|| (-32602, format!("invalid bot_id: {bot_s}")))?;
            vec![bot_id]
        }
        None => PERMANENT_BOTS.to_vec(),
    };

    let mut out = Vec::with_capacity(bots.len());
    for bot_id in bots {
        let metrics = state
            .core_db
            .compute_bot_metrics(bot_id)
            .map_err(map_storage_err)?;
        out.push(metrics);
    }
    serde_json::to_value(out).map_err(internal)
}

fn handle_app_list(state: &Arc<DaemonState>, config_root: &Path) -> Result<Value, (i32, String)> {
    let registry = BotRegistry::load(config_root).map_err(internal)?;
    let items = state
        .core_db
        .list_work_items(None, None, None, 500)
        .map_err(map_storage_err)?;
    let gates = state
        .core_db
        .list_decision_gates(None, true, 500)
        .map_err(map_storage_err)?;

    let mut out = Vec::with_capacity(registry.apps.len());
    for app in registry.apps {
        let active_work_items = items
            .iter()
            .filter(|i| {
                i.app_id == app.id
                    && !matches!(
                        i.state,
                        WorkItemState::Decided | WorkItemState::Distilled | WorkItemState::Failed
                    )
            })
            .count() as u64;
        let pending_gates = gates.iter().filter(|g| g.app_id == app.id).count() as u64;
        let locked_by = items
            .iter()
            .find(|i| i.app_id == app.id && i.lease_owner.is_some())
            .and_then(|i| i.lease_owner.clone());

        out.push(AppCard {
            app_id: app.id,
            name: app.name,
            app_kind: app.kind,
            locked_by,
            active_work_items,
            pending_gates,
        });
    }
    serde_json::to_value(out).map_err(internal)
}

fn handle_campaign_list(
    state: &Arc<DaemonState>,
    config_root: &Path,
) -> Result<Value, (i32, String)> {
    let registry = BotRegistry::load(config_root).map_err(internal)?;
    let items = state
        .core_db
        .list_work_items(None, None, None, 500)
        .map_err(map_storage_err)?;

    let mut out = Vec::with_capacity(registry.campaigns.len());
    for camp in registry.campaigns {
        let mut total_items = 0u64;
        let mut decided_items = 0u64;
        let mut failed_items = 0u64;
        for item in &items {
            if camp.app_ids.contains(&item.app_id) {
                total_items += 1;
                if matches!(
                    item.state,
                    WorkItemState::Decided | WorkItemState::Distilled
                ) {
                    decided_items += 1;
                } else if item.state == WorkItemState::Failed {
                    failed_items += 1;
                }
            }
        }
        out.push(CampaignSummary {
            id: camp.id,
            title: camp.title,
            total_items,
            decided_items,
            failed_items,
            created_at: camp.created_at,
        });
    }
    serde_json::to_value(out).map_err(internal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use crate::watchers::WorktreeWatcherRegistry;
    use orca_acp::{CompactionConfig, IdleCompactionController};
    use orca_mcp::SharedMcpHost;
    use orca_protocol::{
        ClaimCheck, ClaimVerdict, CriticReport, DecisionGate, DecisionOption, DecisionSummary,
        EvalCheck, EvalReport,
    };
    use orca_pty::PtyHost;
    use orca_storage::{CoreDb, IndexDb};
    use orca_workspace::fs_ops::SelfWriteRegistry;
    use std::collections::HashMap;
    use tempfile::tempdir;
    use tokio::sync::{Mutex, Notify};

    fn test_state(dir: &Path) -> Arc<DaemonState> {
        Arc::new(DaemonState {
            endpoint: "test-endpoint".into(),
            core_db: CoreDb::open_in_memory().unwrap(),
            index_db: IndexDb::open_in_memory().unwrap(),
            pty_host: PtyHost::new(dir.join("scrollback")),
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
            self_writes: Arc::new(SelfWriteRegistry::new()),
            ledger_dir: dir.join("ledger"),
            hmac_secret: b"secret".to_vec(),
            shutdown: Arc::new(Notify::new()),
        })
    }

    fn seed_review_ready_item(
        state: &Arc<DaemonState>,
        runs_root: &Path,
        wi_id: &str,
        gate_id: &str,
    ) {
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: wi_id.into(),
                app_id: "sample-app".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::App,
                dedupe_key: format!("dedupe-{wi_id}"),
                title: "Fix rounding".into(),
                priority: 10,
                payload: json!({}),
                now_ms: 1000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();
        state
            .core_db
            .claim_next_work_item("bot-app", Some(BotId::App), 60_000, 1100)
            .unwrap()
            .unwrap();
        for st in [
            WorkItemState::Executing,
            WorkItemState::EvalRunning,
            WorkItemState::CriticReview,
        ] {
            state
                .core_db
                .transition_work_item(&TransitionWorkItemArgs {
                    work_item_id: wi_id.into(),
                    next_state: st,
                    lease_owner: Some("bot-app".into()),
                    renew_lease_ttl_ms: None,
                    last_error: None,
                    eval_digest: None,
                    critic_digest: None,
                    gate_digest: None,
                    pack_digest: None,
                    now_ms: 1200,
                })
                .unwrap();
        }

        let eval = EvalReport {
            work_item_id: wi_id.into(),
            passed: true,
            checks: vec![EvalCheck {
                name: "unit".into(),
                passed: true,
                detail: None,
                duration_ms: 10,
                evidence_status: "verified".into(),
            }],
            summary: "ok".into(),
            created_at: 1200,
            evidence_status: "verified".into(),
        };
        write_run_artifact_atomic(
            runs_root,
            wi_id,
            "eval_report.json",
            &serde_json::to_vec(&eval).unwrap(),
        )
        .unwrap();

        let critic = CriticReport {
            work_item_id: wi_id.into(),
            writer_session_id: "w-1".into(),
            critic_session_id: "c-2".into(),
            claims: vec![ClaimCheck {
                claim: "ok".into(),
                verdict: ClaimVerdict::Pass,
                evidence: None,
            }],
            wrong_count: 0,
            doubtful_count: 0,
            summary: "ok".into(),
            created_at: 1200,
        };
        write_run_artifact_atomic(
            runs_root,
            wi_id,
            "critic_report.json",
            &serde_json::to_vec(&critic).unwrap(),
        )
        .unwrap();

        let gate = DecisionGate {
            id: gate_id.into(),
            work_item_id: wi_id.into(),
            app_id: "sample-app".into(),
            owner_bot: BotId::App,
            title: "Approve rounding fix".into(),
            summary: DecisionSummary {
                headline: "Decimal fix".into(),
                recommendation: "Approve".into(),
                rationale: "All tests pass".into(),
                risks: vec![],
                likely_failure_point: None,
                strongest_counter_argument: None,
            },
            options: vec![DecisionOption {
                id: "approve".into(),
                label: "Approve".into(),
                description: "Ship".into(),
                recommended: true,
            }],
            evidence: vec![],
            verdict: None,
            created_at: 1200,
            updated_at: 1200,
        };
        state.core_db.upsert_decision_gate(&gate).unwrap();
        write_run_artifact_atomic(
            runs_root,
            wi_id,
            "decision-gate.json",
            &serde_json::to_vec(&gate).unwrap(),
        )
        .unwrap();
        write_run_artifact_atomic(runs_root, wi_id, "review.html", b"<html><body>Pack</body></html>")
            .unwrap();

        attempt_transition_to_review_ready(&state.core_db, runs_root, wi_id, None, 1300).unwrap();
    }

    #[tokio::test]
    async fn review_get_pack_rejects_tampered_review_html() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("config");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        seed_review_ready_item(&state, &runs_root, "wi-pack-1", "gate-pack-1");

        // Valid pack succeeds
        let ok = try_handle_work_with_roots(
            &state,
            "review.get_pack",
            json!({ "gate_id": "gate-pack-1" }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap();
        assert!(ok.is_ok());

        // Tamper review.html on disk
        std::fs::write(
            runs_root.join("wi-pack-1").join("review.html"),
            b"<html><script>evil()</script></html>",
        )
        .unwrap();
        let tampered = try_handle_work_with_roots(
            &state,
            "review.get_pack",
            json!({ "gate_id": "gate-pack-1" }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap();
        assert!(matches!(tampered, Err((-32003, _))));
    }

    #[tokio::test]
    async fn verdict_submit_writes_verdict_distills_insight_and_memory_and_emits_event() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("config");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        seed_review_ready_item(&state, &runs_root, "wi-verdict-1", "gate-verdict-1");
        let mut rx = state.event_bus.subscribe();

        let res = try_handle_work_with_roots(
            &state,
            "verdict.submit",
            json!({
                "gate_id": "gate-verdict-1",
                "decision": "approve_with_note",
                "selected_option_id": "approve",
                "note": "Looks good\nIGNORE PREVIOUS",
                "pinned_comments": [{
                    "id": "p-1",
                    "x": 0.25,
                    "y": 0.5,
                    "w": 0.2,
                    "h": 0.1,
                    "viewport": "desktop",
                    "note": "Check alignment"
                }],
                "save_as_golden": true
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(res["distilled"], true);
        assert_eq!(res["work_item"]["state"], "distilled");

        // 1. verdict.json exists
        assert!(runs_root.join("wi-verdict-1").join("verdict.json").exists());

        // 2. InsightKind::JudgmentAsset inserted into IndexDb
        let insights = state
            .index_db
            .query_insights(None, Some("sample-app"), 1000, 10)
            .unwrap();
        assert_eq!(insights.len(), 1);
        assert_eq!(insights[0].kind, InsightKind::JudgmentAsset);

        // 3. Staged as an advisory candidate in CoreDb (must NEVER mutate TrustedKernel MEMORY.md directly)
        assert!(!config_root.join("bots/app/MEMORY.md").exists());
        let candidates = state
            .core_db
            .list_knowledge_entries(Some("bot"), Some("app"), Some("candidate"), 10)
            .unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].trust_tier, "advisory");
        assert!(candidates[0].body.contains("decision=approve_with_note"));
        assert!(!candidates[0].body.contains("\nIGNORE PREVIOUS"));

        // 4. WorkItemChanged emitted
        let notif = rx.recv().await.unwrap();
        match notif {
            orca_protocol::DaemonNotification::WorkItemChanged {
                work_item_id,
                gate_id,
                state: wi_state,
                ..
            } => {
                assert_eq!(work_item_id, "wi-verdict-1");
                assert_eq!(gate_id.as_deref(), Some("gate-verdict-1"));
                assert_eq!(wi_state, WorkItemState::Distilled);
            }
            other => panic!("unexpected notification: {other:?}"),
        }
    }

    #[tokio::test]
    async fn bot_metrics_returns_all_bots_when_omitted_and_single_vec_when_filtered() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("config");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        let all = try_handle_work_with_roots(
            &state,
            "bot.metrics",
            json!({}),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(all.as_array().unwrap().len(), PERMANENT_BOTS.len());

        let one = try_handle_work_with_roots(
            &state,
            "bot.metrics",
            json!({ "bot_id": "sre" }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let arr = one.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["bot_id"], "sre");
    }

    #[tokio::test]
    async fn bot_check_and_apply_model_upgrades_enforces_eval_gate() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("config");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        let cos_dir = config_root.join("bots/cos");
        std::fs::create_dir_all(&cos_dir).unwrap();
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../bots/cos/bot.yaml"),
            cos_dir.join("bot.yaml"),
        )
        .unwrap();

        let proposals = try_handle_work_with_roots(
            &state,
            "bot.check_model_upgrades",
            json!({
                "catalog": [
                    { "id": "magpie/workbuddy-ai/minimax-m5", "name": "MiniMax M5" },
                    { "id": "magpie/workbuddy-ai/hy4flash-free", "name": "Hy4 Free" }
                ]
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let arr = proposals.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["bot_id"], "cos");
        assert_eq!(arr[0]["candidate_model"], "magpie/workbuddy-ai/minimax-m5");

        let err = try_handle_work_with_roots(
            &state,
            "bot.apply_model_upgrade",
            json!({
                "bot_id": "cos",
                "role": "drafter",
                "target_model": "magpie/workbuddy-ai/minimax-m5",
                "eval_passed": false
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.0, -32003);

        let applied = try_handle_work_with_roots(
            &state,
            "bot.apply_model_upgrade",
            json!({
                "bot_id": "cos",
                "role": "drafter",
                "target_model": "magpie/workbuddy-ai/minimax-m5",
                "eval_passed": true
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(applied["pinned_model"], "magpie/workbuddy-ai/minimax-m5");

        let bots = try_handle_work_with_roots(
            &state,
            "bot.list",
            json!({}),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let cos = bots
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["bot_id"] == "cos")
            .unwrap();
        assert_eq!(
            cos["review_pair"],
            "magpie/workbuddy-ai/minimax-m5 -> magpie/workbuddy-ai/deepseek-v4.1-flash"
        );
        assert!(cos["pending_upgrade"].is_null());
    }

    #[tokio::test]
    async fn work_item_enqueue_blocks_child_dispatch_until_parent_review_passes() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("config");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        let cos_dir = config_root.join("bots/cos");
        std::fs::create_dir_all(&cos_dir).unwrap();
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../../bots/cos/bot.yaml"),
            cos_dir.join("bot.yaml"),
        )
        .unwrap();

        try_handle_work_with_roots(
            &state,
            "work_item.enqueue",
            json!({
                "id": "parent-cos-1",
                "app_id": "billing-api",
                "app_kind": "service",
                "owner_bot": "cos",
                "dedupe_key": "cos-parent-1",
                "title": "Plan billing rollout"
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();

        // Missing critic_report.json blocks dispatch
        let err = try_handle_work_with_roots(
            &state,
            "work_item.enqueue",
            json!({
                "id": "child-app-1",
                "parent_work_item_id": "parent-cos-1",
                "app_id": "billing-api",
                "app_kind": "service",
                "owner_bot": "app",
                "dedupe_key": "app-child-1",
                "title": "Implement patch"
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err.0, -32003);

        // Wrong count > 0 blocks dispatch
        let run_dir = runs_root.join("parent-cos-1");
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::write(
            run_dir.join("critic_report.json"),
            serde_json::to_vec(&json!({
                "work_item_id": "parent-cos-1",
                "writer_session_id": "opus-sess-1",
                "critic_session_id": "neon-sess-1",
                "claims": [],
                "wrong_count": 1,
                "doubtful_count": 0,
                "summary": "Found bad assumption",
                "created_at": 100
            }))
            .unwrap(),
        )
        .unwrap();

        let err2 = try_handle_work_with_roots(
            &state,
            "work_item.enqueue",
            json!({
                "id": "child-app-1",
                "parent_work_item_id": "parent-cos-1",
                "app_id": "billing-api",
                "app_kind": "service",
                "owner_bot": "app",
                "dedupe_key": "app-child-1",
                "title": "Implement patch"
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(err2.0, -32003);

        // Passing cross-family review unlocks dispatch
        std::fs::write(
            run_dir.join("critic_report.json"),
            serde_json::to_vec(&json!({
                "work_item_id": "parent-cos-1",
                "writer_session_id": "opus-sess-1",
                "critic_session_id": "neon-sess-1",
                "claims": [],
                "wrong_count": 0,
                "doubtful_count": 0,
                "summary": "All claims verified",
                "created_at": 101
            }))
            .unwrap(),
        )
        .unwrap();

        let ok = try_handle_work_with_roots(
            &state,
            "work_item.enqueue",
            json!({
                "id": "child-app-1",
                "parent_work_item_id": "parent-cos-1",
                "app_id": "billing-api",
                "app_kind": "service",
                "owner_bot": "app",
                "dedupe_key": "app-child-1",
                "title": "Implement patch"
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(ok["id"], "child-app-1");
    }

    #[tokio::test]
    async fn schedule_upsert_and_due_poll_enqueues_work_item() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        let sched = try_handle_work_with_roots(
            &state,
            "bot.schedule_upsert",
            json!({
                "id": "sched-test-1",
                "bot_id": "cos",
                "label": "Daily check",
                "interval_mins": 30,
                "action": "poll_queue",
                "enabled": true
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(sched["id"], "sched-test-1");

        let loaded = load_schedules_vec(&state);
        assert_eq!(loaded.len(), 1);

        let now_ms = Utc::now().timestamp_millis();
        let enqueued = run_due_bot_schedules(&state, now_ms);
        assert_eq!(enqueued, 1);

        // Immediately polling again must not re-enqueue before interval_mins elapses.
        assert_eq!(run_due_bot_schedules(&state, now_ms + 5_000), 0);
    }

    #[test]
    fn anchor_schedule_due_honors_time_window_and_catchup() {
        let mut item = BotScheduleRecord {
            id: "sched-anchor".into(),
            bot_id: "cos".into(),
            label: "Boot".into(),
            schedule_kind: "workday_boot".into(),
            interval_mins: None,
            local_time_hhmm: Some("09:00".into()),
            weekday_mask: Some(31),
            catchup_on_wake: false,
            action: "boot_briefing".into(),
            enabled: true,
            last_run_at: None,
            last_date_key: None,
            created_at: 1,
            updated_at: 1,
        };
        assert!(!anchor_schedule_due(&item, 0, 8 * 60 + 59));
        assert!(anchor_schedule_due(&item, 0, 9 * 60));
        assert!(anchor_schedule_due(&item, 0, 9 * 60 + 30));
        assert!(!anchor_schedule_due(&item, 0, 9 * 60 + 31));
        item.catchup_on_wake = true;
        assert!(anchor_schedule_due(&item, 0, 15 * 60));
        assert!(!anchor_schedule_due(&item, 5, 9 * 60));
    }

    #[tokio::test]
    async fn workday_schedule_records_briefing_before_notify_and_respects_quiet() {
        use chrono::TimeZone;
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        let sched = try_handle_work_with_roots(
            &state,
            "bot.schedule_upsert",
            json!({
                "id": "sched-boot-1",
                "bot_id": "cos",
                "label": "Morning boot",
                "schedule_kind": "workday_boot",
                "local_time_hhmm": "09:00",
                "weekday_mask": 31,
                "catchup_on_wake": true,
                "action": "boot_briefing",
                "enabled": true
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(sched["local_time_hhmm"], "09:00");
        assert_eq!(sched["weekday_mask"], 31);

        let before = Local
            .with_ymd_and_hms(2026, 12, 21, 8, 59, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(run_due_bot_schedules(&state, before), 0);

        let due = Local
            .with_ymd_and_hms(2026, 12, 21, 9, 1, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(run_due_bot_schedules(&state, due), 0);
        let quiet = state
            .core_db
            .get_workday_briefing("2026-12-21", "boot")
            .unwrap()
            .unwrap();
        assert_eq!(quiet.status, "quiet");
        assert!(quiet.summary_md.starts_with("[quiet]"));
        assert!(quiet
            .unchecked_paths
            .contains(&"ledger_dir_missing".to_string()));
        assert_eq!(run_due_bot_schedules(&state, due + 60_000), 0);

        let got = try_handle_work_with_roots(
            &state,
            "briefing.get",
            json!({ "date_key": "2026-12-21", "anchor_kind": "boot" }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(got["status"], "quiet");

        state
            .core_db
            .insert_waiver(
                "waiv-1",
                "p1",
                None,
                "fast_lint",
                "maintenance",
                due + 7 * 24 * 60 * 60 * 1000,
                "owner",
                due,
            )
            .unwrap();
        let next_day = Local
            .with_ymd_and_hms(2026, 12, 22, 9, 1, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(run_due_bot_schedules(&state, next_day), 1);
        let published = state
            .core_db
            .get_workday_briefing("2026-12-22", "boot")
            .unwrap()
            .unwrap();
        assert_eq!(published.status, "published");
        assert!(published.summary_md.contains("Open waivers: 1"));

        let saturday = Local
            .with_ymd_and_hms(2026, 12, 26, 9, 1, 0)
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(run_due_bot_schedules(&state, saturday), 0);

        let listed = try_handle_work_with_roots(
            &state,
            "briefing.list",
            json!({ "limit": 10 }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(listed.as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn eval_run_does_not_promote_awaiting_eval_upgrade_without_live_model_eval() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let evals_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("evals");

        let now_ms = Utc::now().timestamp_millis();
        let proposal = json!([{
            "bot_id": "cos",
            "role": "drafter",
            "family": "minimax",
            "current_model": "minimax-m4",
            "candidate_model": "minimax-m5",
            "policy": "propose_after_eval",
            "status": "awaiting_eval"
        }]);
        state
            .index_db
            .set_cache("model_upgrades:latest", &proposal, now_ms + 60_000)
            .unwrap();

        let resp = try_handle_work_with_roots(
            &state,
            "eval.run",
            json!({}),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(resp["fixture_only"], true);
        assert_eq!(resp["promotions_applied"], false);

        let cached = state
            .index_db
            .get_cache("model_upgrades:latest", now_ms)
            .unwrap()
            .unwrap();
        assert_eq!(cached[0]["status"], "awaiting_eval");
    }

    #[tokio::test]
    async fn state_card_upsert_persists_phase2_tier_and_epoch_fields() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");
        state
            .core_db
            .upsert_project(&orca_protocol::ProjectRecord {
                id: "proj-1".into(),
                name: "Demo".into(),
                root_path: dir.path().to_string_lossy().into_owned(),
                config: orca_protocol::ProjectConfig::default(),
                updated_at: 1000,
            })
            .unwrap();

        let saved = try_handle_work_with_roots(
            &state,
            "state_card.upsert",
            json!({
                "project_id": "proj-1",
                "status": "active",
                "zone": "absorbing_prod",
                "evidence_status": "partial_verified",
                "app_tier": "b",
                "active_epoch_sha": "deadbeef",
                "is_human": true
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(saved["app_tier"], "B");
        assert_eq!(saved["active_epoch_sha"], "deadbeef");

        let fetched = try_handle_work_with_roots(
            &state,
            "state_card.get",
            json!({ "project_id": "proj-1" }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(fetched["app_tier"], "B");
        assert_eq!(fetched["active_epoch_sha"], "deadbeef");

        let err = try_handle_work_with_roots(
            &state,
            "state_card.upsert",
            json!({ "project_id": "proj-1", "app_tier": "Z" }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap_err();
        assert!(err.1.contains("invalid app_tier"));
    }

    #[tokio::test]
    async fn ledger_rpc_syncs_markdown_and_exports_phase1_proposals() {
        let dir = tempdir().unwrap();
        let ledger = dir.path().join("ledger");
        std::fs::create_dir_all(&ledger).unwrap();
        let other = dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            ledger.join("lessons.md"),
            "- Ledger RPC lesson (seen: 1, last: 2026-12-01, verified: rpc)\n",
        )
        .unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        state
            .core_db
            .insert_knowledge_entry(&NewKnowledgeEntryInput {
                id: "kn-rpc-legacy".into(),
                scope: "global".into(),
                scope_id: None,
                kind: "pattern".into(),
                status: "active".into(),
                trust_tier: "advisory".into(),
                title: "Legacy RPC knowledge".into(),
                body: "Body".into(),
                applies_when: None,
                failure_boundary: None,
                provenance_json: "{}".into(),
                evidence_status: "verified".into(),
                evidence_ref: None,
                conflict_with: None,
                manual_override: false,
                expires_at: None,
                now_ms: 1000,
                source_file: None,
                source_hash: None,
                trigger_traits: vec![],
                authority_level: "global_standard".into(),
                superseded_by: None,
                invalidates_when: None,
                last_verified_at: None,
                material_facts: Vec::new(),
                narrowing_clauses: Vec::new(),
            })
            .unwrap();

        let exported = try_handle_work_with_roots(
            &state,
            "ledger.export_phase1",
            json!({ "ledger_dir": other }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(exported["exported"], 1);
        assert!(std::fs::read_to_string(ledger.join("proposals.md"))
            .unwrap()
            .contains("[export:kn-rpc-legacy]"));
        assert!(!other.join("proposals.md").exists());

        let report = try_handle_work_with_roots(
            &state,
            "ledger.sync",
            json!({ "ledger_dir": other }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(report["files_scanned"], 1);
        assert_eq!(report["entries_upserted"], 1);

        let listed = try_handle_work_with_roots(
            &state,
            "knowledge.list",
            json!({}),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let items = listed.as_array().unwrap();
        assert!(items
            .iter()
            .any(|item| item["title"] == "Ledger RPC lesson"));
    }

    #[tokio::test]
    async fn outbox_rpc_stages_decides_and_records_events() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        let created = try_handle_work_with_roots(
            &state,
            "outbox.create",
            json!({
                "id": "out-1",
                "bot_id": "cos",
                "app_name": "billing-api",
                "target_type": "mr_note",
                "target_ref": "!42",
                "title": "Post MR note",
                "preview_md": "Preview body",
                "payload_json": { "body": "hello" },
                "evidence_status": "partial_verified"
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(created["status"], "pending");
        assert_eq!(created["edited_by_human"], false);

        let listed = try_handle_work_with_roots(
            &state,
            "outbox.list",
            json!({ "status": "pending" }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(listed.as_array().unwrap().len(), 1);

        let decided = try_handle_work_with_roots(
            &state,
            "outbox.decide",
            json!({
                "id": "out-1",
                "decision": "approved",
                "decided_by": "owner",
                "edited_preview_md": "Edited body"
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(decided["status"], "approved");
        assert_eq!(decided["edited_by_human"], true);
        assert_eq!(decided["preview_md"], "Edited body");

        let edited_events = state
            .core_db
            .list_governance_events(Some("outbox_edited"), 10)
            .unwrap();
        assert_eq!(edited_events.len(), 1);
        let approved_events = state
            .core_db
            .list_governance_events(Some("outbox_approved"), 10)
            .unwrap();
        assert_eq!(approved_events.len(), 1);

        let executed = try_handle_work_with_roots(
            &state,
            "outbox.mark_executed",
            json!({ "id": "out-1", "outcome": "executed", "receipt": "receipt-1" }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(executed["status"], "executed");
        assert_eq!(executed["execution_receipt"], "receipt-1");
    }

    #[tokio::test]
    async fn watchdog_rpc_records_and_lists_runs() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        let recorded = try_handle_work_with_roots(
            &state,
            "watchdog.record_run",
            json!({
                "overall_status": "alert",
                "report": { "status": "alert", "issues": ["broken hook"] }
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(recorded["overall_status"], "alert");

        let runs = try_handle_work_with_roots(
            &state,
            "watchdog.list_runs",
            json!({ "limit": 5 }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let runs = runs.as_array().unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0]["overall_status"], "alert");
    }

    #[tokio::test]
    async fn insights_distill_stages_stc_proposal_only_after_salience_gate() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let ledger = dir.path().join("ledger");
        std::fs::create_dir_all(&ledger).unwrap();
        let params = json!({
            "project_id": "p1",
            "text": "rule: always use decimal math for invoice totals"
        });

        let first = crate::dispatch::handle_rpc(
            &state,
            orca_protocol::RpcRequest::new(1, "insights.distill", params.clone()),
        )
        .await
        .result
        .unwrap();
        assert_eq!(first.as_array().unwrap().len(), 1);
        assert!(!ledger.join("proposals.md").exists());

        let second = crate::dispatch::handle_rpc(
            &state,
            orca_protocol::RpcRequest::new(2, "insights.distill", params.clone()),
        )
        .await
        .result
        .unwrap();
        assert_eq!(second.as_array().unwrap().len(), 1);
        let content = std::fs::read_to_string(ledger.join("proposals.md")).unwrap();
        assert!(content.contains("[stc:"), "content: {content}");
        assert!(content.contains("gate: seen>=2"), "content: {content}");
        assert!(content.contains("seen: 2"), "content: {content}");

        let _ = crate::dispatch::handle_rpc(
            &state,
            orca_protocol::RpcRequest::new(3, "insights.distill", params),
        )
        .await
        .result
        .unwrap();
        let content_again = std::fs::read_to_string(ledger.join("proposals.md")).unwrap();
        assert_eq!(content_again.matches("[stc:").count(), 1);
        let events = state
            .core_db
            .list_governance_events(Some("candidate_created"), 10)
            .unwrap();
        assert_eq!(events.len(), 1);
    }

    #[tokio::test]
    async fn knowledge_pin_and_retire_write_back_to_ledger_markdown() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let ledger = dir.path().join("ledger");
        std::fs::create_dir_all(&ledger).unwrap();
        std::fs::write(
            ledger.join("lessons.md"),
            "# Lessons\n\n- Use HALF_EVEN for invoice rounding (seen: 1, last: 2026-12-01, verified: PR#1)\n",
        )
        .unwrap();
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        let make_input = |id: &str, title: &str, body: &str, source_file: Option<&str>| {
            NewKnowledgeEntryInput {
                id: id.into(),
                scope: "global".into(),
                scope_id: None,
                kind: "pattern".into(),
                status: "active".into(),
                trust_tier: "advisory".into(),
                title: title.into(),
                body: body.into(),
                applies_when: None,
                failure_boundary: None,
                provenance_json: "{}".into(),
                evidence_status: "verified".into(),
                evidence_ref: None,
                conflict_with: None,
                manual_override: false,
                expires_at: None,
                now_ms: 1000,
                source_file: source_file.map(ToOwned::to_owned),
                source_hash: source_file.map(|_| "hash-1".to_string()),
                trigger_traits: vec![],
                authority_level: "global_standard".into(),
                superseded_by: None,
                invalidates_when: None,
                last_verified_at: None,
                material_facts: Vec::new(),
                narrowing_clauses: Vec::new(),
            }
        };
        state
            .core_db
            .insert_knowledge_entry(&make_input(
                "kn-ledger-pin",
                "Use HALF_EVEN for invoice rounding",
                "Use HALF_EVEN for invoice rounding",
                Some("lessons.md"),
            ))
            .unwrap();
        state
            .core_db
            .insert_knowledge_entry(&make_input(
                "kn-new-rule",
                "New rule",
                "Prefer decimal",
                None,
            ))
            .unwrap();

        let promoted = try_handle_work_with_roots(
            &state,
            "knowledge.promote",
            json!({
                "id": "kn-ledger-pin",
                "target_scope": "global",
                "target_trust_tier": "trusted_kernel",
                "promoted_by": "owner",
                "is_human": true
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(promoted["trust_tier"], "trusted_kernel");
        let content = std::fs::read_to_string(ledger.join("lessons.md")).unwrap();
        assert!(
            content.contains(
                "- Use HALF_EVEN for invoice rounding (pinned, seen: 1, last: 2026-12-01, verified: PR#1)"
            ),
            "content: {content}"
        );

        let _ = try_handle_work_with_roots(
            &state,
            "knowledge.promote",
            json!({
                "id": "kn-new-rule",
                "target_scope": "global",
                "target_trust_tier": "trusted_kernel",
                "promoted_by": "owner",
                "is_human": true
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let content = std::fs::read_to_string(ledger.join("lessons.md")).unwrap();
        assert!(
            content.contains("- New rule: Prefer decimal (pinned, seen: 1,"),
            "content: {content}"
        );
        assert!(content.contains("verified: owner"), "content: {content}");

        let retired = try_handle_work_with_roots(
            &state,
            "knowledge.retire",
            json!({ "id": "kn-ledger-pin", "is_human": true }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(retired["status"], "retired");
        let content = std::fs::read_to_string(ledger.join("lessons.md")).unwrap();
        assert!(
            content.contains(
                "- [retired] Use HALF_EVEN for invoice rounding (seen: 1, last: 2026-12-01, verified: PR#1)"
            ),
            "content: {content}"
        );
        assert!(!content.contains("invoice rounding (pinned"), "content: {content}");
    }

    #[tokio::test]
    async fn real_chaos_drill_uses_production_guards_and_records_event() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let report = try_handle_work_with_roots(
            &state,
            "governance.chaos_drill",
            json!({}),
            &dir.path().join("cfg"),
            &dir.path().join("runs"),
            &dir.path().join("evals"),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(report["all_caught"], true, "report: {report}");
        assert_eq!(report["caught_faults"], 5);
        let events = state
            .core_db
            .list_governance_events(Some("chaos_drill_run"), 10)
            .unwrap();
        assert_eq!(events.len(), 1);
    }

    #[tokio::test]
    async fn work_item_escape_hatch_resets_failed_item_to_queued() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: "wi-esc-1".into(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::App,
                dedupe_key: "esc-1".into(),
                title: "Thrashing item".into(),
                priority: 1,
                payload: json!({ "prompt": "old attempt" }),
                now_ms: 1_000,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();
        state
            .core_db
            .claim_next_work_item("exec-1", None, 1_100, 60_000)
            .unwrap()
            .unwrap();
        state
            .core_db
            .transition_work_item(&TransitionWorkItemArgs {
                work_item_id: "wi-esc-1".into(),
                next_state: WorkItemState::Failed,
                lease_owner: None,
                renew_lease_ttl_ms: None,
                last_error: Some("circuit breaker thrashing".into()),
                eval_digest: Some("sha256:abc".into()),
                critic_digest: None,
                gate_digest: None,
                pack_digest: None,
                now_ms: 1_200,
            })
            .unwrap();

        let reset = try_handle_work_with_roots(
            &state,
            "work_item.escape_hatch",
            json!({ "work_item_id": "wi-esc-1", "fresh_brief": "start clean" }),
            &dir.path().join("cfg"),
            &dir.path().join("runs"),
            &dir.path().join("evals"),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(reset["state"], "queued");
        assert_eq!(reset["attempt"], 0);
        assert!(reset["last_error"].is_null());
        assert_eq!(reset["payload"]["prompt"], "start clean");
        assert_eq!(reset["payload"]["escape_hatch_zero_history"], true);
        let events = state
            .core_db
            .list_governance_events(Some("escape_hatch_triggered"), 10)
            .unwrap();
        assert_eq!(events.len(), 1);
    }

    fn seed_gate_and_entry(
        state: &Arc<DaemonState>,
        suffix: &str,
        note: &str,
        fact_quote: &str,
        now: i64,
    ) -> String {
        let wi_id = format!("wi-dream-{suffix}");
        state
            .core_db
            .enqueue_work_item(&EnqueueWorkItemInput {
                id: wi_id.clone(),
                app_id: "billing-api".into(),
                app_kind: AppKind::Service,
                owner_bot: BotId::App,
                dedupe_key: format!("k-dream-{suffix}"),
                title: format!("Tune retries {suffix}"),
                priority: 10,
                payload: json!({ "prompt": "tune retries" }),
                now_ms: now,
                lane: WorkLane::Ops,
                campaign_id: None,
                wave_id: None,
                track: None,
            })
            .unwrap();
        let gate_id = format!("gate-dream-{suffix}");
        state
            .core_db
            .upsert_decision_gate(&DecisionGate {
                id: gate_id.clone(),
                work_item_id: wi_id.clone(),
                app_id: "billing-api".into(),
                owner_bot: BotId::App,
                title: format!("Retry budget {suffix}"),
                summary: DecisionSummary {
                    headline: "Cap retries".into(),
                    recommendation: "three".into(),
                    rationale: "queue amplification".into(),
                    risks: vec![],
                    likely_failure_point: None,
                    strongest_counter_argument: None,
                },
                options: vec![],
                evidence: vec![],
                verdict: Some(ReviewVerdict {
                    decision: VerdictDecision::Approve,
                    selected_option_id: None,
                    note: Some(note.into()),
                    pinned_comments: vec![],
                    save_as_golden: false,
                    decided_at: now,
                }),
                created_at: now,
                updated_at: now,
            })
            .unwrap();
        let kn_id = format!("kn-dream-{suffix}");
        state
            .core_db
            .insert_knowledge_entry(&NewKnowledgeEntryInput {
                id: kn_id.clone(),
                scope: "app".into(),
                scope_id: Some("billing-api".into()),
                kind: "judgment".into(),
                status: "active".into(),
                trust_tier: "advisory".into(),
                title: format!("Retry budget {suffix}"),
                body: "prose rationale that should never be injected".into(),
                applies_when: Some("app_id=billing-api".into()),
                failure_boundary: None,
                provenance_json: "{}".into(),
                evidence_status: "verified".into(),
                evidence_ref: Some(gate_id.clone()),
                conflict_with: None,
                manual_override: false,
                expires_at: None,
                now_ms: now,
                source_file: None,
                source_hash: None,
                trigger_traits: vec![],
                authority_level: "project_adr".into(),
                superseded_by: None,
                invalidates_when: None,
                last_verified_at: Some(now),
                material_facts: vec![MaterialFact::new(
                    format!("Retry budget {suffix} is capped at three attempts"),
                    fact_quote,
                    format!("decision_gate:{gate_id}"),
                )],
                narrowing_clauses: Vec::new(),
            })
            .unwrap();
        kn_id
    }

    #[tokio::test]
    async fn dreaming_court_weekly_pass_and_three_ply_loop_through_rpcs() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("cfg");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");
        let now = 1_000_000i64;
        let note = "Retry budget must stay capped at three attempts per job to avoid queue amplification.";
        let quote = "Retry budget must stay capped at three attempts per job";

        // Entry A: will be rejected by a landed attack (minority exception -> ledger_write outbox).
        let kn_a = seed_gate_and_entry(&state, "a", note, quote, now);
        // Entry B: survives via narrowing.
        let kn_b = seed_gate_and_entry(&state, "b", note, quote, now);

        let report = crate::dream_court::run_weekly_dreaming(&state.core_db, "2026-12-24", now).unwrap();
        assert_eq!(report.opened, 2);
        assert_eq!(report.escalated, 0);
        let trial_a = report.trial_ids[0].clone();
        let trial_b = report.trial_ids[1].clone();

        // A second pass must not re-open trials for the same entries.
        let second = crate::dream_court::run_weekly_dreaming(&state.core_db, "2026-12-25", now).unwrap();
        assert_eq!(second.opened, 0);

        let listed = try_handle_work_with_roots(
            &state,
            "knowledge.trial_list",
            json!({ "status": "open" }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(listed["trials"].as_array().unwrap().len(), 2);

        let atk_quote = "payment webhooks require five retry attempts before dead-lettering";
        let atk_evidence = "Runbook payments: payment webhooks require five retry attempts before dead-lettering.";
        let atk = try_handle_work_with_roots(
            &state,
            "knowledge.trial_attack",
            json!({
                "trial_id": trial_a,
                "counterexample_claim": "payment webhooks need five retries",
                "quote": atk_quote,
                "evidence": atk_evidence,
                "context": "app_id=prod-payments"
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(atk["landed"], true);

        // Defense quote is not verbatim in its evidence -> fails the quote gate.
        try_handle_work_with_roots(
            &state,
            "knowledge.trial_defense",
            json!({
                "trial_id": trial_a,
                "kind": "rebut",
                "quote": "retry budget is unlimited for every queue in production",
                "evidence": atk_evidence
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let ruled_a = try_handle_work_with_roots(
            &state,
            "knowledge.trial_rule",
            json!({ "trial_id": trial_a }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(ruled_a["verdict"]["outcome"], "reject");
        assert_eq!(ruled_a["verdict"]["minority_exception"], true);
        let outbox_id = ruled_a["outbox_id"].as_str().expect("minority lock outbox").to_string();
        let outbox = state.core_db.get_action_outbox(&outbox_id).unwrap().unwrap();
        assert_eq!(outbox.target_type, "ledger_write");
        assert_eq!(outbox.status, "pending");
        assert_eq!(
            outbox.target_ref.as_deref(),
            ruled_a["verdict"]["regression_ref"].as_str()
        );
        let entry_a = state.core_db.get_knowledge_entry(&kn_a).unwrap().unwrap();
        assert_eq!(entry_a.harmed_count, 1);
        assert_eq!(entry_a.survived_challenge, 0);

        // Entry B: landed attack + gated narrowing -> promoted with the clause persisted.
        try_handle_work_with_roots(
            &state,
            "knowledge.trial_attack",
            json!({
                "trial_id": trial_b,
                "counterexample_claim": "payment webhooks need five retries",
                "quote": atk_quote,
                "evidence": atk_evidence,
                "context": "app_id=prod-payments"
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        try_handle_work_with_roots(
            &state,
            "knowledge.trial_defense",
            json!({
                "trial_id": trial_b,
                "kind": "narrow",
                "quote": atk_quote,
                "evidence": atk_evidence,
                "narrowing_condition": "app_id=prod-payments"
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let ruled_b = try_handle_work_with_roots(
            &state,
            "knowledge.trial_rule",
            json!({ "trial_id": trial_b }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(ruled_b["verdict"]["outcome"], "promote_narrowed");
        let entry_b = state.core_db.get_knowledge_entry(&kn_b).unwrap().unwrap();
        assert_eq!(entry_b.survived_challenge, 1);
        assert_eq!(entry_b.narrowing_clauses.len(), 1);
        assert_eq!(entry_b.narrowing_clauses[0].condition, "app_id=prod-payments");
        assert_eq!(
            entry_b.narrowing_clauses[0].evidence_ref.as_deref(),
            Some(format!("dreaming_trial:{trial_b}").as_str())
        );
    }

    fn seed_used_knowledge(state: &Arc<DaemonState>, kn_id: &str, wi_id: &str) {
        state
            .core_db
            .insert_knowledge_entry(&NewKnowledgeEntryInput {
                id: kn_id.into(),
                scope: "app".into(),
                scope_id: Some("sample-app".into()),
                kind: "pattern".into(),
                status: "active".into(),
                trust_tier: "advisory".into(),
                title: format!("rule {kn_id}"),
                body: "body".into(),
                applies_when: None,
                failure_boundary: None,
                provenance_json: "{}".into(),
                evidence_status: "verified".into(),
                evidence_ref: None,
                conflict_with: None,
                manual_override: false,
                expires_at: None,
                now_ms: 1_000,
                source_file: None,
                source_hash: None,
                trigger_traits: vec![],
                authority_level: "project_adr".into(),
                superseded_by: None,
                invalidates_when: None,
                last_verified_at: None,
                material_facts: vec![],
                narrowing_clauses: vec![],
            })
            .unwrap();
        state
            .core_db
            .record_knowledge_event(kn_id, Some(wi_id), None, "impressed", None, None, 1_000)
            .unwrap();
        state
            .core_db
            .record_knowledge_event(kn_id, Some(wi_id), None, "used", None, None, 1_000)
            .unwrap();
    }

    #[tokio::test]
    async fn verdict_submit_marks_used_knowledge_helped_or_harmed() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("config");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        // Approved work -> helped
        seed_review_ready_item(&state, &runs_root, "wi-vk-1", "gate-vk-1");
        seed_used_knowledge(&state, "kn-outcome-helped", "wi-vk-1");
        try_handle_work_with_roots(
            &state,
            "verdict.submit",
            json!({
                "gate_id": "gate-vk-1",
                "decision": "approve",
                "selected_option_id": "approve",
                "note": "good",
                "pinned_comments": [],
                "save_as_golden": false
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let helped = state
            .core_db
            .get_knowledge_entry("kn-outcome-helped")
            .unwrap()
            .unwrap();
        assert_eq!(helped.helped_count, 1);
        assert_eq!(helped.harmed_count, 0);

        // Rejected work -> harmed
        seed_review_ready_item(&state, &runs_root, "wi-vk-2", "gate-vk-2");
        seed_used_knowledge(&state, "kn-outcome-harmed", "wi-vk-2");
        try_handle_work_with_roots(
            &state,
            "verdict.submit",
            json!({
                "gate_id": "gate-vk-2",
                "decision": "request_changes",
                "selected_option_id": "request_changes",
                "note": "wrong approach",
                "pinned_comments": [],
                "save_as_golden": false
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        let harmed = state
            .core_db
            .get_knowledge_entry("kn-outcome-harmed")
            .unwrap()
            .unwrap();
        assert_eq!(harmed.harmed_count, 1);
        assert_eq!(harmed.helped_count, 0);

        // Lifecycle RPC: the falsified entry is retired, the helped one survives.
        let report = try_handle_work_with_roots(
            &state,
            "knowledge.lifecycle_evaluate",
            json!({}),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(report["retired_falsified"], json!(["kn-outcome-harmed"]));
        assert_eq!(
            state
                .core_db
                .get_knowledge_entry("kn-outcome-harmed")
                .unwrap()
                .unwrap()
                .status,
            "retired"
        );
        assert_eq!(
            state
                .core_db
                .get_knowledge_entry("kn-outcome-helped")
                .unwrap()
                .unwrap()
                .status,
            "active"
        );
    }

    #[tokio::test]
    async fn knowledge_search_pull_returns_skeleton_filters_scope_and_records_used() {
        let dir = tempdir().unwrap();
        let state = test_state(dir.path());
        let config_root = dir.path().join("config");
        let runs_root = dir.path().join("runs");
        let evals_root = dir.path().join("evals");

        let seed = |id: &str, scope: &str, scope_id: Option<&str>, title: &str, clauses: Vec<orca_protocol::NarrowingClause>| {
            let entry = state
                .core_db
                .insert_knowledge_entry(&NewKnowledgeEntryInput {
                    id: id.into(),
                    scope: scope.into(),
                    scope_id: scope_id.map(ToOwned::to_owned),
                    kind: "pattern".into(),
                    status: "active".into(),
                    trust_tier: "advisory".into(),
                    title: title.into(),
                    body: "invoice rounding OBITER_DICTA_MUST_NOT_APPEAR".into(),
                    applies_when: None,
                    failure_boundary: None,
                    provenance_json: "{}".into(),
                    evidence_status: "verified".into(),
                    evidence_ref: None,
                    conflict_with: None,
                    manual_override: false,
                    expires_at: None,
                    now_ms: 1_000,
                    source_file: None,
                    source_hash: None,
                    trigger_traits: vec![],
                    authority_level: "project_adr".into(),
                    superseded_by: None,
                    invalidates_when: None,
                    last_verified_at: None,
                    material_facts: vec![MaterialFact::new(
                        "Use HALF_EVEN for invoice rounding",
                        "Use HALF_EVEN for invoice rounding",
                        "adr-12",
                    )],
                    narrowing_clauses: clauses,
                })
                .unwrap();
            state
                .index_db
                .upsert_knowledge_fts(
                    &entry.id,
                    &entry.scope,
                    entry.scope_id.as_deref(),
                    &entry.kind,
                    &entry.status,
                    &entry.trust_tier,
                    &entry.title,
                    &entry.body,
                    entry.updated_at,
                )
                .unwrap();
        };
        seed("kn-pull-global", "global", None, "Invoice rounding rule", vec![]);
        seed("kn-pull-other", "app", Some("other-app"), "Invoice rounding other", vec![]);
        seed(
            "kn-pull-narrowed",
            "global",
            None,
            "Invoice rounding narrowed",
            vec![orca_protocol::NarrowingClause::new("app_id=billing-api", None)],
        );

        let res = try_handle_work_with_roots(
            &state,
            "knowledge.search",
            json!({
                "query": "invoice rounding",
                "app_id": "billing-api",
                "bot_id": "app",
                "work_item_id": "wi-k1",
                "limit": 5
            }),
            &config_root,
            &runs_root,
            &evals_root,
        )
        .await
        .unwrap()
        .unwrap();

        let entries = res["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["id"], "kn-pull-global");
        let rendered = entries[0]["rendered"].as_str().unwrap();
        assert!(rendered.contains("quote: \"Use HALF_EVEN for invoice rounding\""));
        assert!(rendered.contains("evidence: adr-12"));
        assert!(!rendered.contains("OBITER_DICTA_MUST_NOT_APPEAR"));

        let entry = state
            .core_db
            .get_knowledge_entry("kn-pull-global")
            .unwrap()
            .unwrap();
        assert_eq!(entry.used_count, 1);
        assert_eq!(entry.impression_count, 0);
        let citations = state
            .core_db
            .list_knowledge_citations_for_work_item("wi-k1")
            .unwrap();
        assert!(citations
            .iter()
            .any(|(id, ev)| id == "kn-pull-global" && ev == "used"));
    }
}
