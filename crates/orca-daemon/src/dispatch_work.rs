use crate::dispatch::DaemonState;
use crate::work_engine::{
    attempt_transition_to_review_ready, emit_work_item_changed, map_storage_err,
    read_run_artifact_bytes, resolve_config_root, resolve_evals_root, resolve_runs_root,
    run_golden_eval_suite, sha256_hex, write_run_artifact_atomic, MAX_ARTIFACT_JSON_BYTES,
    MAX_REVIEW_PACK_BYTES,
};
use chrono::Utc;
use orca_context::{
    append_judgment_to_memory, detect_model_upgrades, is_quota_error, next_fallback_model,
    sanitize_inline_untrusted, save_bot_markdown_file, update_bot_pinned_model, BotRegistry,
    MAX_BOT_MARKDOWN_LINES, PERMANENT_BOTS,
};
use orca_protocol::{
    validate_slug, AppCard, AppKind, BotId, BotSummary, CampaignSummary, CriticReport,
    GoldenEvalSummary, InsightKind, ModelCatalogEntry, ModelUpgradeProposal, PinnedComment,
    ReviewVerdict, TrackKind, UpgradePolicy, VerdictDecision, WaveState, WorkItemState, WorkLane,
};
use orca_storage::{EnqueueWorkItemInput, InsightRecord, StorageError, TransitionWorkItemArgs};
use serde_json::{json, Value};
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
        "wave.upsert" => Some(handle_wave_upsert(state, &params)),
        "wave.list" => Some(handle_wave_list(state, &params)),
        "wave.transition" => Some(handle_wave_transition(state, &params)),
        "app.list" => Some(handle_app_list(state, config_root)),
        "campaign.list" => Some(handle_campaign_list(state, config_root)),
        "work_tool.list" => Some(
            serde_json::to_value(orca_mcp::orca_work_tool_specs()).map_err(internal),
        ),
        "work_tool.call" => Some(handle_work_tool_call(state, &params, config_root, runs_root)),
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

fn handle_work_tool_call(
    state: &Arc<DaemonState>,
    params: &Value,
    config_root: &Path,
    runs_root: &Path,
) -> Result<Value, (i32, String)> {
    let tool_name = req_str(params, "tool")?;
    let args = params.get("args").cloned().unwrap_or_else(|| json!({}));
    let call = orca_mcp::translate_orca_work_tool(&tool_name, args)
        .map_err(|e| (-32602, e))?;
    match call.rpc_method.as_str() {
        "work_item.get" => handle_work_item_get(state, &call.params),
        "work_item.enqueue" => handle_work_item_enqueue(state, &call.params, config_root, runs_root),
        "eval.report" => handle_eval_report(state),
        "review.get_pack" => handle_review_get_pack(state, &call.params, runs_root),
        "insights.query" => {
            let query = call.params.get("query").and_then(Value::as_str);
            let limit = call.params.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
            let hits = state
                .index_db
                .query_insights(query, None, 4096, limit)
                .map_err(map_storage_err)?;
            serde_json::to_value(hits).map_err(internal)
        }
        other => Err((-32602, format!("unsupported work_tool rpc target: {other}"))),
    }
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
    config_root: &Path,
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

    // 4. Distill to bot MEMORY.md (sanitized single line, atomic write)
    append_judgment_to_memory(
        config_root,
        updated_gate.owner_bot,
        &updated_gate.id,
        verdict.decision,
        verdict.note.as_deref(),
    )
    .map_err(|e| (-32000, format!("append MEMORY.md failed: {e}")))?;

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
    });
    let now_ms = Utc::now().timestamp_millis();
    let _ = state
        .index_db
        .set_cache("golden_eval:latest", &val, now_ms + 30 * 24 * 60 * 60 * 1000);

    // Promote awaiting_eval model upgrade proposals when the eval suite passes cleanly.
    if summary.total_cases > 0 && summary.failed_cases == 0 {
        if let Ok(Some(cached)) = state.index_db.get_cache("model_upgrades:latest", now_ms) {
            if let Ok(mut list) = serde_json::from_value::<Vec<ModelUpgradeProposal>>(cached) {
                let mut changed = false;
                for item in &mut list {
                    if item.status == "awaiting_eval" {
                        item.status = match item.policy {
                            UpgradePolicy::AutoAfterEval => "auto_eligible".into(),
                            UpgradePolicy::ProposeAfterEval => "ready_for_gate".into(),
                            UpgradePolicy::Exact => "logged_only".into(),
                        };
                        changed = true;
                    }
                }
                if changed {
                    if let Ok(updated) = serde_json::to_value(list) {
                        let _ = state.index_db.set_cache(
                            "model_upgrades:latest",
                            &updated,
                            now_ms + 7 * 24 * 60 * 60 * 1000,
                        );
                    }
                }
            }
        }
    }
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

const BOT_SCHEDULES_CACHE_KEY: &str = "bot_schedules:v1";

fn load_schedules_vec(state: &Arc<DaemonState>) -> Vec<Value> {
    let now_ms = Utc::now().timestamp_millis();
    state
        .index_db
        .get_cache(BOT_SCHEDULES_CACHE_KEY, now_ms)
        .ok()
        .flatten()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
}

fn handle_bot_schedule_list(state: &Arc<DaemonState>) -> Result<Value, (i32, String)> {
    Ok(Value::Array(load_schedules_vec(state)))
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
        .and_then(Value::as_u64)
        .unwrap_or(60)
        .max(1);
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

    let mut items = load_schedules_vec(state);
    let entry = json!({
        "id": id,
        "bot_id": bot_s,
        "label": label,
        "interval_mins": interval_mins,
        "action": action,
        "enabled": enabled,
        "last_run_at": Value::Null,
    });
    if let Some(pos) = items
        .iter()
        .position(|v| v.get("id").and_then(Value::as_str) == Some(id.as_str()))
    {
        items[pos] = entry.clone();
    } else {
        items.push(entry.clone());
    }
    let now_ms = Utc::now().timestamp_millis();
    state
        .index_db
        .set_cache(
            BOT_SCHEDULES_CACHE_KEY,
            &Value::Array(items),
            now_ms + 365 * 24 * 60 * 60 * 1000,
        )
        .map_err(map_storage_err)?;
    Ok(entry)
}

fn handle_bot_schedule_run(
    state: &Arc<DaemonState>,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let id = req_str(params, "id")?;
    let mut items = load_schedules_vec(state);
    let now_ms = Utc::now().timestamp_millis();
    let mut found = None;
    for item in &mut items {
        if item.get("id").and_then(Value::as_str) == Some(id.as_str()) {
            item["last_run_at"] = json!(now_ms);
            found = Some(item.clone());
            break;
        }
    }
    let entry = found.ok_or_else(|| (-32004, format!("schedule not found: {id}")))?;
    state
        .index_db
        .set_cache(
            BOT_SCHEDULES_CACHE_KEY,
            &Value::Array(items),
            now_ms + 365 * 24 * 60 * 60 * 1000,
        )
        .map_err(map_storage_err)?;

    let bot_s = entry
        .get("bot_id")
        .and_then(Value::as_str)
        .unwrap_or("cos");
    let bot_id = BotId::from_str(bot_s).unwrap_or(BotId::Cos);
    let label = entry
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("Scheduled run");
    let wi_id = format!("sched-wi-{}", Uuid::new_v4().simple());
    let wi = state
        .core_db
        .enqueue_work_item(&EnqueueWorkItemInput {
            id: wi_id,
            app_id: "fleet".into(),
            app_kind: AppKind::Service,
            owner_bot: bot_id,
            dedupe_key: format!("sched:{id}:{}", now_ms / 60_000),
            title: format!("[Schedule] {label}"),
            priority: 1,
            payload: json!({ "schedule_id": id, "action": entry.get("action") }),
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

/// Scans persisted bot schedules and enqueues work items for any enabled schedule whose interval has elapsed.
pub fn run_due_bot_schedules(state: &Arc<DaemonState>, now_ms: i64) -> usize {
    let mut items = load_schedules_vec(state);
    if items.is_empty() {
        return 0;
    }

    let mut changed = false;
    let mut enqueued = 0usize;
    for item in &mut items {
        let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        if !enabled {
            continue;
        }
        let interval_mins = item
            .get("interval_mins")
            .and_then(Value::as_u64)
            .unwrap_or(60)
            .max(1);
        let interval_ms = (interval_mins as i64).saturating_mul(60_000);
        let last_run_at = item.get("last_run_at").and_then(Value::as_i64);
        let is_due = match last_run_at {
            None => true,
            Some(prev) => now_ms.saturating_sub(prev) >= interval_ms,
        };
        if !is_due {
            continue;
        }

        let Some(id) = item.get("id").and_then(Value::as_str).map(ToOwned::to_owned) else {
            continue;
        };
        let bot_s = item.get("bot_id").and_then(Value::as_str).unwrap_or("cos");
        let bot_id = BotId::from_str(bot_s).unwrap_or(BotId::Cos);
        let label = item
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("Scheduled run");
        let action = item.get("action").cloned().unwrap_or(Value::Null);
        let wi_id = format!("sched-wi-{}", Uuid::new_v4().simple());

        if let Ok(wi) = state.core_db.enqueue_work_item(&EnqueueWorkItemInput {
            id: wi_id,
            app_id: "fleet".into(),
            app_kind: AppKind::Service,
            owner_bot: bot_id,
            dedupe_key: format!("sched:{id}:{}", now_ms / interval_ms),
            title: format!("[Schedule] {label}"),
            priority: 1,
            payload: json!({ "schedule_id": id, "action": action }),
            now_ms,
            lane: WorkLane::Ops,
            campaign_id: None,
            wave_id: None,
            track: None,
        }) {
            item["last_run_at"] = json!(now_ms);
            changed = true;
            enqueued += 1;
            emit_work_item_changed(state, &wi, None);
        }
    }

    if changed {
        let _ = state.index_db.set_cache(
            BOT_SCHEDULES_CACHE_KEY,
            &Value::Array(items),
            now_ms + 365 * 24 * 60 * 60 * 1000,
        );
    }
    enqueued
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
            }],
            summary: "ok".into(),
            created_at: 1200,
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

        // 3. Sanitized line appended to MEMORY.md
        let mem = std::fs::read_to_string(config_root.join("bots/app/MEMORY.md")).unwrap();
        assert!(mem.contains("[gate-verdict-1] decision=approve_with_note"));
        assert!(!mem.contains("\nIGNORE PREVIOUS"));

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

    #[tokio::test]
    async fn eval_run_promotes_awaiting_eval_upgrade_to_ready_for_gate() {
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

        let _ = try_handle_work_with_roots(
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

        let cached = state
            .index_db
            .get_cache("model_upgrades:latest", now_ms)
            .unwrap()
            .unwrap();
        assert_eq!(cached[0]["status"], "ready_for_gate");
    }
}
