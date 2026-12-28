use crate::store::{
    CardAttachments, CardGates, CardHeader, CardRow, CardSummary, NoteRow, TenSecondBox, V2Store,
};
use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Stateless 6-slot LivingHandoff snapshot (versioned v1 -> vN via RFC 6902 Patch).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LivingHandoff {
    pub version: u32,
    pub workstream_id: String,
    pub goal: String,
    pub completed: Vec<String>,
    pub in_progress: Vec<String>,
    pub blockers: Vec<String>,
    pub open_questions: Vec<String>,
    pub next_step: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JsonPatchOp {
    pub op: String,
    pub path: String,
    pub value: Option<serde_json::Value>,
}

impl LivingHandoff {
    pub fn initial(workstream_id: &str, goal: &str) -> Self {
        Self {
            version: 1,
            workstream_id: workstream_id.to_string(),
            goal: goal.to_string(),
            completed: vec![],
            in_progress: vec![],
            blockers: vec![],
            open_questions: vec![],
            next_step: "start".to_string(),
        }
    }

    pub fn apply_patch(&self, ops: &[JsonPatchOp]) -> Self {
        let mut next = self.clone();
        next.version += 1;
        for op in ops {
            match (op.op.as_str(), op.path.as_str()) {
                ("replace", "/goal") => {
                    if let Some(s) = op.value.as_ref().and_then(|v| v.as_str()) {
                        next.goal = s.to_string();
                    }
                }
                ("replace", "/next_step") => {
                    if let Some(s) = op.value.as_ref().and_then(|v| v.as_str()) {
                        next.next_step = s.to_string();
                    }
                }
                ("replace", "/completed") => {
                    if let Some(arr) = op.value.as_ref().and_then(|v| v.as_array()) {
                        next.completed = arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
                    }
                }
                ("replace", "/in_progress") => {
                    if let Some(arr) = op.value.as_ref().and_then(|v| v.as_array()) {
                        next.in_progress = arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
                    }
                }
                ("replace", "/blockers") => {
                    if let Some(arr) = op.value.as_ref().and_then(|v| v.as_array()) {
                        next.blockers = arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
                    }
                }
                ("replace", "/open_questions") => {
                    if let Some(arr) = op.value.as_ref().and_then(|v| v.as_array()) {
                        next.open_questions = arr.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
                    }
                }
                ("add", "/completed/-") => {
                    if let Some(s) = op.value.as_ref().and_then(|v| v.as_str()) {
                        next.completed.push(s.to_string());
                    }
                }
                ("add", "/blockers/-") => {
                    if let Some(s) = op.value.as_ref().and_then(|v| v.as_str()) {
                        next.blockers.push(s.to_string());
                    }
                }
                _ => {}
            }
        }
        next
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClerkTurnDigest {
    pub workstream_id: String,
    pub project_id: String,
    pub run_id: String,
    pub summary: String,
    pub clean_green: bool,
    pub new_completed: Option<String>,
    pub new_blocker: Option<String>,
    pub premise_changed: Option<String>,
}

/// Stateless 0x LLM backend trait (production uses Copilot 0x Included model in empty dir with ORCA_BOT_ROLE=clerk).
pub trait ObserverLlmBackend: Send + Sync {
    fn model_name(&self) -> &str;
    fn observe_turn(&self, prev: &LivingHandoff, digest: &ClerkTurnDigest) -> Vec<JsonPatchOp>;
}

/// Default deterministic 0x backend (zero Sanguo flavor, zero prose leak, works offline).
pub struct DeterministicClerkBackend {
    model: String,
}

impl Default for DeterministicClerkBackend {
    fn default() -> Self {
        Self {
            model: "0x-included".into(),
        }
    }
}

impl DeterministicClerkBackend {
    pub fn ensure_empty_dir() -> PathBuf {
        let dir = std::env::temp_dir().join("orca-observer-empty");
        let _ = fs::create_dir_all(&dir);
        dir
    }
}

impl ObserverLlmBackend for DeterministicClerkBackend {
    fn model_name(&self) -> &str {
        &self.model
    }

    fn observe_turn(&self, _prev: &LivingHandoff, digest: &ClerkTurnDigest) -> Vec<JsonPatchOp> {
        let _empty_cwd = Self::ensure_empty_dir();
        let mut ops = Vec::new();
        if let Some(ref done) = digest.new_completed {
            ops.push(JsonPatchOp {
                op: "add".into(),
                path: "/completed/-".into(),
                value: Some(serde_json::Value::String(done.clone())),
            });
        }
        if let Some(ref blk) = digest.new_blocker {
            ops.push(JsonPatchOp {
                op: "add".into(),
                path: "/blockers/-".into(),
                value: Some(serde_json::Value::String(blk.clone())),
            });
        }
        ops.push(JsonPatchOp {
            op: "replace".into(),
            path: "/next_step".into(),
            value: Some(serde_json::Value::String(if digest.new_blocker.is_some() {
                "resolve blocker".into()
            } else {
                "continue".into()
            })),
        });
        ops
    }
}

/// Zero-crosstalk per-workstream FIFO clerk engine with global concurrency semaphore (1..=2).
pub struct ClerkQueue {
    backend: Arc<dyn ObserverLlmBackend>,
    semaphore: Arc<Semaphore>,
    handoffs: tokio::sync::Mutex<HashMap<String, Vec<LivingHandoff>>>,
}

impl ClerkQueue {
    pub fn new(backend: Arc<dyn ObserverLlmBackend>, concurrency: usize) -> Self {
        Self {
            backend,
            semaphore: Arc::new(Semaphore::new(concurrency.clamp(1, 2))),
            handoffs: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    pub fn model_name(&self) -> &str {
        self.backend.model_name()
    }

    pub async fn on_turn_boundary(
        &self,
        store: &V2Store,
        digest: ClerkTurnDigest,
    ) -> Result<LivingHandoff> {
        let _permit = self.semaphore.acquire().await?;
        let mut map = self.handoffs.lock().await;
        let chain = map
            .entry(digest.workstream_id.clone())
            .or_insert_with(|| vec![LivingHandoff::initial(&digest.workstream_id, &digest.summary)]);
        let prev = chain.last().unwrap().clone();

        // 0-LLM short-circuit on clean green turns with no new blocker or premise shift.
        let next = if digest.clean_green && digest.new_blocker.is_none() && digest.premise_changed.is_none() {
            let mut n = prev.clone();
            n.version += 1;
            if let Some(ref done) = digest.new_completed {
                n.completed.push(done.clone());
            }
            n
        } else {
            let ops = self.backend.observe_turn(&prev, &digest);
            prev.apply_patch(&ops)
        };
        chain.push(next.clone());

        // Emit friction / premise_overturned notes scoped strictly to this workstream's project.
        if let Some(ref blk) = digest.new_blocker {
            store.upsert_note(
                &digest.project_id,
                &NoteRow {
                    id: format!("note-fric-{}", uuid::Uuid::new_v4().simple()),
                    scope: format!("project:{}", digest.project_id),
                    run_id: Some(digest.run_id.clone()),
                    kind: "friction".into(),
                    subject: format!("blocker:{}", digest.workstream_id),
                    body: blk.clone(),
                    meta_json: json!({ "workstream_id": digest.workstream_id }).to_string(),
                    disposition: "active".into(),
                    kripke: "true".into(),
                    valid_to: None,
                    superseded_by: None,
                    expires_at: None,
                    decay: 1.0,
                    pinned: 0,
                    cluster_key: Some(normalize_cluster_key(blk)),
                    source_event_id: format!("clerk-turn-{}", digest.run_id),
                    created_at: Utc::now().to_rfc3339(),
                },
            )?;
        }
        if let Some(ref prem) = digest.premise_changed {
            store.upsert_note(
                &digest.project_id,
                &NoteRow {
                    id: format!("note-prem-{}", uuid::Uuid::new_v4().simple()),
                    scope: format!("project:{}", digest.project_id),
                    run_id: Some(digest.run_id.clone()),
                    kind: "premise_overturned".into(),
                    subject: format!("premise:{}", digest.workstream_id),
                    body: prem.clone(),
                    meta_json: json!({ "workstream_id": digest.workstream_id }).to_string(),
                    disposition: "active".into(),
                    kripke: "true".into(),
                    valid_to: None,
                    superseded_by: None,
                    expires_at: None,
                    decay: 1.0,
                    pinned: 1,
                    cluster_key: Some(normalize_cluster_key(prem)),
                    source_event_id: format!("clerk-prem-{}", digest.run_id),
                    created_at: Utc::now().to_rfc3339(),
                },
            )?;
        }
        Ok(next)
    }

    pub async fn history_for(&self, workstream_id: &str) -> Vec<LivingHandoff> {
        self.handoffs
            .lock()
            .await
            .get(workstream_id)
            .cloned()
            .unwrap_or_default()
    }
}

fn normalize_cluster_key(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    lower
        .split_whitespace()
        .take(4)
        .collect::<Vec<_>>()
        .join("_")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect()
}

// ---------------------------------------------------------------------------
// Join Barrier: Topology-Aware Staging-to-Seal (including 3-Way Tournament 4-asset harvest)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TournamentCandidate {
    pub run_id: String,
    pub model: String,
    pub won: bool,
    pub taste_tag: String,
    pub dead_end_reason: Option<String>,
    pub boundary_gem: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TournamentHarvestReport {
    pub winner_run_id: String,
    pub taste_note_id: String,
    pub dead_end_note_ids: Vec<String>,
    pub gems: Vec<String>,
    pub win_rate_note_id: String,
    pub discarded_run_ids: Vec<String>,
}

/// Harvest all 4 assets BEFORE marking loser candidates discarded/deleting loser worktrees.
pub fn harvest_and_seal_tournament(
    store: &V2Store,
    project_id: &str,
    campaign_id: Option<&str>,
    group_id: &str,
    candidates: &[TournamentCandidate],
) -> Result<TournamentHarvestReport> {
    let winner = candidates
        .iter()
        .find(|c| c.won)
        .ok_or_else(|| anyhow::anyhow!("tournament has no winning candidate"))?;
    let now = Utc::now().to_rfc3339();
    let scope = format!("project:{project_id}");

    // 1. Taste/preference tag
    let taste_note_id = format!("note-taste-{}", uuid::Uuid::new_v4().simple());
    let loser_models: Vec<&str> = candidates
        .iter()
        .filter(|c| !c.won)
        .map(|c| c.model.as_str())
        .collect();
    store.upsert_note(
        project_id,
        &NoteRow {
            id: taste_note_id.clone(),
            scope: scope.clone(),
            run_id: Some(winner.run_id.clone()),
            kind: "decision".into(),
            subject: format!("tournament:{group_id}:taste"),
            body: format!(
                "Picked {} over [{}]: {}",
                winner.model,
                loser_models.join(", "),
                winner.taste_tag
            ),
            meta_json: json!({ "group_id": group_id, "winner": winner.model, "losers": loser_models }).to_string(),
            disposition: "active".into(),
            kripke: "true".into(),
            valid_to: None,
            superseded_by: None,
            expires_at: None,
            decay: 1.0,
            pinned: 0,
            cluster_key: None,
            source_event_id: format!("harvest-{group_id}"),
            created_at: now.clone(),
        },
    )?;

    // 2. Pinned dead-ends (Landauer principle) & 3. Boundary gems
    let mut dead_end_note_ids = Vec::new();
    let mut gems = Vec::new();
    for c in candidates.iter().filter(|c| !c.won) {
        if let Some(ref reason) = c.dead_end_reason {
            let nid = format!("note-dead-{}", uuid::Uuid::new_v4().simple());
            store.upsert_note(
                project_id,
                &NoteRow {
                    id: nid.clone(),
                    scope: scope.clone(),
                    run_id: Some(c.run_id.clone()),
                    kind: "dead_end".into(),
                    subject: format!("dead_end:{}:{}", group_id, c.model),
                    body: reason.clone(),
                    meta_json: json!({ "group_id": group_id, "loser_model": c.model }).to_string(),
                    disposition: "active".into(),
                    kripke: "true".into(),
                    valid_to: None,
                    superseded_by: None,
                    expires_at: None,
                    decay: 1.0,
                    pinned: 1,
                    cluster_key: Some(normalize_cluster_key(reason)),
                    source_event_id: format!("harvest-dead-{}", c.run_id),
                    created_at: now.clone(),
                },
            )?;
            dead_end_note_ids.push(nid);
        }
        if let Some(ref gem) = c.boundary_gem {
            gems.push(format!("[{}] {}", c.model, gem));
        }
    }

    // 4. Blind win-rate telemetry note
    let win_rate_note_id = format!("note-win-{}", uuid::Uuid::new_v4().simple());
    store.upsert_note(
        project_id,
        &NoteRow {
            id: win_rate_note_id.clone(),
            scope,
            run_id: Some(winner.run_id.clone()),
            kind: "fact".into(),
            subject: format!("win_rate:{group_id}"),
            body: format!("Blind win: {} (1/{} candidates)", winner.model, candidates.len()),
            meta_json: json!({ "group_id": group_id, "winner_model": winner.model, "total": candidates.len() }).to_string(),
            disposition: "active".into(),
            kripke: "true".into(),
            valid_to: None,
            superseded_by: None,
            expires_at: None,
            decay: 1.0,
            pinned: 0,
            cluster_key: None,
            source_event_id: format!("harvest-win-{group_id}"),
            created_at: now.clone(),
        },
    )?;

    // Emit winner tournament card carrying harvested gems BEFORE discarding losers.
    let summary = CardSummary {
        mailbox_folder: "inbox".into(),
        card_type: "tournament".into(),
        severity: "purple".into(),
        header: CardHeader {
            title: format!("Tournament {group_id}: {} won", winner.model),
            breadcrumb: format!("{} > Tournament > {group_id}", campaign_id.unwrap_or(project_id)),
            executor_model: winner.model.clone(),
            reviewer_model: None,
            difficulty: "medium".into(),
        },
        ten_second_box: TenSecondBox {
            done: format!("3-way tournament harvested; winner {}", winner.model),
            proof: format!("Harvested {} dead-end(s) and {} gem(s)", dead_end_note_ids.len(), gems.len()),
            unproven: vec![],
            silent_decisions: vec![format!("Taste: {}", winner.taste_tag)],
        },
        gates: CardGates {
            kripke: "true".into(),
            danger_flags: vec![],
            unchecked_paths: vec![],
            can_quick_approve: true,
        },
        compressed_milestones: vec![],
        attachments: CardAttachments {
            review_html_path: None,
            diff_ref: None,
            tournament_gems: gems.clone(),
            second_opinion: None,
        },
        actions: vec!["approve".into(), "reject".into(), "ask_second_model".into()],
    }
    .normalize();

    store.upsert_card(&CardRow {
        id: format!("card-tourn-{group_id}"),
        campaign_id: campaign_id.map(str::to_string),
        project_id: project_id.to_string(),
        run_id: Some(winner.run_id.clone()),
        mailbox_folder: "inbox".into(),
        card_type: "tournament".into(),
        severity: "purple".into(),
        title: summary.header.title.clone(),
        summary_json: serde_json::to_string(&summary)?,
        payload_json: json!({ "group_id": group_id, "gems": gems }).to_string(),
        kripke: "true".into(),
        danger_flags_json: "[]".into(),
        action_hash: None,
        is_read: 0,
        is_flagged: 0,
        remind_at: None,
        status: "inbox".into(),
        created_at: now.clone(),
        updated_at: now,
    })?;

    // Only NOW seal winner and mark losers discarded.
    store.seal_run(project_id, &winner.run_id, "sealed", "true")?;
    let mut discarded_run_ids = Vec::new();
    for c in candidates.iter().filter(|c| !c.won) {
        let _ = store.seal_run(project_id, &c.run_id, "discarded", "false");
        discarded_run_ids.push(c.run_id.clone());
    }

    Ok(TournamentHarvestReport {
        winner_run_id: winner.run_id.clone(),
        taste_note_id,
        dead_end_note_ids,
        gems,
        win_rate_note_id,
        discarded_run_ids,
    })
}

// ---------------------------------------------------------------------------
// 11 PM Sleep / Dreaming (proposal-only, never mutates lessons.md silently)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SleepCycleReport {
    pub decayed_count: usize,
    pub proposal_card_ids: Vec<String>,
}

pub fn run_sleep_cycle(store: &V2Store, project_id: &str, decay_factor: f64) -> Result<SleepCycleReport> {
    let scope = format!("project:{project_id}");
    let notes = store.list_notes(Some(&scope), None, true)?;
    let mut decayed_count = 0usize;
    let mut clusters: BTreeMap<String, Vec<NoteRow>> = BTreeMap::new();

    for n in notes {
        if n.pinned == 0 {
            let next_decay = (n.decay * decay_factor).max(0.05);
            store.decay_note(project_id, &n.id, next_decay)?;
            decayed_count += 1;
        }
        if matches!(n.kind.as_str(), "friction" | "grader_miss") {
            let key = n.cluster_key.clone().unwrap_or_else(|| normalize_cluster_key(&n.body));
            clusters.entry(key).or_default().push(n);
        }
    }

    let today = Utc::now().format("%Y-%m-%d").to_string();
    let now = Utc::now().to_rfc3339();
    let mut proposal_card_ids = Vec::new();
    for (cluster, items) in clusters {
        if items.len() < 2 {
            continue;
        }
        let seen = items.len();
        let sample = items[0].body.trim();
        let lesson_line = format!("- [collab] {sample} (seen: {seen}; last: {today}; repos: {project_id})");
        let card_id = format!("card-sleep-{cluster}");
        let summary = CardSummary {
            mailbox_folder: "ea_maintenance".into(),
            card_type: "sleep_proposal".into(),
            severity: "gray".into(),
            header: CardHeader {
                title: format!("Sleep proposal: {cluster} ({seen}x)"),
                breadcrumb: format!("EA Maintenance > Sleep Proposal > {cluster}"),
                executor_model: "0x-included".into(),
                reviewer_model: None,
                difficulty: "easy".into(),
            },
            ten_second_box: TenSecondBox {
                done: format!("Clustered {seen} recurring {cluster} signals"),
                proof: "Proposal only — lessons.md untouched until [A] approved".into(),
                unproven: vec![],
                silent_decisions: vec![],
            },
            gates: CardGates {
                kripke: "true".into(),
                danger_flags: vec![],
                unchecked_paths: vec![],
                can_quick_approve: true,
            },
            compressed_milestones: vec![],
            attachments: CardAttachments::default(),
            actions: vec!["approve".into(), "reject".into(), "remind_later".into()],
        }
        .normalize();

        store.upsert_card(&CardRow {
            id: card_id.clone(),
            campaign_id: None,
            project_id: project_id.to_string(),
            run_id: None,
            mailbox_folder: "ea_maintenance".into(),
            card_type: "sleep_proposal".into(),
            severity: "gray".into(),
            title: summary.header.title.clone(),
            summary_json: serde_json::to_string(&summary)?,
            payload_json: json!({ "lesson_line": lesson_line, "cluster_key": cluster, "seen": seen }).to_string(),
            kripke: "true".into(),
            danger_flags_json: "[]".into(),
            action_hash: None,
            is_read: 0,
            is_flagged: 0,
            remind_at: None,
            status: "inbox".into(),
            created_at: now.clone(),
            updated_at: now.clone(),
        })?;
        proposal_card_ids.push(card_id);
    }

    Ok(SleepCycleReport {
        decayed_count,
        proposal_card_ids,
    })
}

/// Only executed on explicit human `[A]` approval: appends native-format entry to `lessons.md`.
pub fn approve_sleep_proposal(store: &V2Store, card_id: &str, lessons_path: &Path) -> Result<String> {
    let card = store
        .get_card(card_id)?
        .ok_or_else(|| anyhow::anyhow!("sleep proposal card '{card_id}' not found"))?;
    let payload: serde_json::Value = serde_json::from_str(&card.payload_json)?;
    let lesson_line = payload
        .get("lesson_line")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing lesson_line in sleep proposal"))?
        .to_string();
    if let Some(parent) = lessons_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(lessons_path)?;
    writeln!(file, "{lesson_line}")?;
    file.sync_data()?;
    store.update_card(
        &card.project_id,
        card_id,
        Some("archive".into()),
        Some("approved".into()),
        Some(1),
        None,
        None,
        None,
        None,
    )?;
    Ok(lesson_line)
}

/// Read-only ZPD Daily Digest aggregation (never mutates repo).
pub fn generate_zpd_digest_card(store: &V2Store, project_id: &str) -> Result<CardRow> {
    let scope = format!("project:{project_id}");
    let notes = store.list_notes(Some(&scope), None, true)?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for n in &notes {
        if matches!(
            n.kind.as_str(),
            "friction" | "premise_overturned" | "dead_end" | "grader_miss"
        ) {
            *counts.entry(n.kind.clone()).or_insert(0) += 1;
        }
    }
    let total: usize = counts.values().sum();
    let breakdown = if counts.is_empty() {
        "no recurring pain points yet".to_string()
    } else {
        counts
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let now = Utc::now().to_rfc3339();
    let card_id = format!("card-zpd-{}", Utc::now().format("%Y%m%d"));
    let summary = CardSummary {
        mailbox_folder: "zpd_digest".into(),
        card_type: "zpd_digest".into(),
        severity: "gray".into(),
        header: CardHeader {
            title: format!("ZPD Daily Digest ({total} signals)"),
            breadcrumb: "ZPD Digest > Daily Synthesis".into(),
            executor_model: "claude-sonnet-4.5".into(),
            reviewer_model: None,
            difficulty: "medium".into(),
        },
        ten_second_box: TenSecondBox {
            done: format!("Read-only scan of {total} friction/dead-end/grader-miss notes"),
            proof: breakdown.clone(),
            unproven: vec!["Read-only digest; no repo changes performed".into()],
            silent_decisions: vec![],
        },
        gates: CardGates {
            kripke: "true".into(),
            danger_flags: vec![],
            unchecked_paths: vec![],
            can_quick_approve: true,
        },
        compressed_milestones: vec![],
        attachments: CardAttachments::default(),
        actions: vec!["approve".into(), "remind_later".into()],
    }
    .normalize();
    let card = CardRow {
        id: card_id,
        campaign_id: None,
        project_id: project_id.to_string(),
        run_id: None,
        mailbox_folder: "zpd_digest".into(),
        card_type: "zpd_digest".into(),
        severity: "gray".into(),
        title: summary.header.title.clone(),
        summary_json: serde_json::to_string(&summary)?,
        payload_json: json!({ "counts": counts, "total": total, "read_only": true }).to_string(),
        kripke: "true".into(),
        danger_flags_json: "[]".into(),
        action_hash: None,
        is_read: 0,
        is_flagged: 0,
        remind_at: None,
        status: "inbox".into(),
        created_at: now.clone(),
        updated_at: now,
    };
    store.upsert_card(&card)?;
    Ok(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::RunRow;

    fn seed_run(store: &V2Store, id: &str, group_id: &str, ws: &str) {
        store
            .upsert_run(&RunRow {
                id: id.into(),
                campaign_id: Some("camp-t".into()),
                project_id: "proj-x".into(),
                bot_id: Some("lead".into()),
                parent_id: None,
                group_id: group_id.into(),
                workstream_id: ws.into(),
                depends_json: "[]".into(),
                is_critical_path: 0,
                mode: "tournament".into(),
                role: "worker".into(),
                entry_point: "chat".into(),
                difficulty: "medium".into(),
                model: Some("claude-sonnet-4.5".into()),
                model_family: Some("anthropic".into()),
                copilot_session_id: None,
                skill: None,
                worktree_path: None,
                precedent_id: None,
                lifecycle: "staged".into(),
                kripke: "true".into(),
                friction_score: 0.0,
                handoff_json: "{}".into(),
                milestones_json: "[]".into(),
                unchecked_paths_json: "[]".into(),
                created_at: Utc::now().to_rfc3339(),
                sealed_at: None,
            })
            .unwrap();
    }

    #[tokio::test]
    async fn clerk_isolates_two_concurrent_workstreams_with_zero_crosstalk() {
        let dir = tempfile::tempdir().unwrap();
        let store = V2Store::open(dir.path()).unwrap();
        seed_run(&store, "r-a", "g-a", "ws:alpha");
        seed_run(&store, "r-b", "g-b", "ws:beta");
        let clerk = ClerkQueue::new(Arc::new(DeterministicClerkBackend::default()), 2);

        let ha = clerk
            .on_turn_boundary(
                &store,
                ClerkTurnDigest {
                    workstream_id: "ws:alpha".into(),
                    project_id: "proj-x".into(),
                    run_id: "r-a".into(),
                    summary: "alpha goal".into(),
                    clean_green: false,
                    new_completed: Some("alpha done".into()),
                    new_blocker: Some("alpha timeout".into()),
                    premise_changed: None,
                },
            )
            .await
            .unwrap();
        let hb = clerk
            .on_turn_boundary(
                &store,
                ClerkTurnDigest {
                    workstream_id: "ws:beta".into(),
                    project_id: "proj-x".into(),
                    run_id: "r-b".into(),
                    summary: "beta goal".into(),
                    clean_green: true,
                    new_completed: Some("beta done".into()),
                    new_blocker: None,
                    premise_changed: None,
                },
            )
            .await
            .unwrap();

        assert_eq!(ha.completed, vec!["alpha done"]);
        assert_eq!(hb.completed, vec!["beta done"]);
        assert!(hb.blockers.is_empty());
        assert!(!ha.blockers.is_empty());
        assert_eq!(clerk.model_name(), "0x-included");
    }

    #[test]
    fn tournament_harvests_4_assets_before_discarding_losers() {
        let dir = tempfile::tempdir().unwrap();
        let store = V2Store::open(dir.path()).unwrap();
        seed_run(&store, "t-win", "g-tourn", "ws:t");
        seed_run(&store, "t-l1", "g-tourn", "ws:t");
        seed_run(&store, "t-l2", "g-tourn", "ws:t");

        let report = harvest_and_seal_tournament(
            &store,
            "proj-x",
            Some("camp-t"),
            "g-tourn",
            &[
                TournamentCandidate {
                    run_id: "t-win".into(),
                    model: "claude-sonnet-4.5".into(),
                    won: true,
                    taste_tag: "minimal diff".into(),
                    dead_end_reason: None,
                    boundary_gem: None,
                },
                TournamentCandidate {
                    run_id: "t-l1".into(),
                    model: "gpt-5-codex".into(),
                    won: false,
                    taste_tag: "verbose".into(),
                    dead_end_reason: Some("OOM on streaming parse".into()),
                    boundary_gem: Some("Check empty UTF-8 BOM".into()),
                },
                TournamentCandidate {
                    run_id: "t-l2".into(),
                    model: "gemini-2.5-pro".into(),
                    won: false,
                    taste_tag: "over-abstracted".into(),
                    dead_end_reason: Some("breaks Win32 pipe EOF".into()),
                    boundary_gem: None,
                },
            ],
        )
        .unwrap();

        assert_eq!(report.winner_run_id, "t-win");
        assert_eq!(report.dead_end_note_ids.len(), 2);
        assert_eq!(report.gems.len(), 1);
        assert_eq!(report.discarded_run_ids.len(), 2);
        assert_eq!(store.get_run("t-win").unwrap().unwrap().lifecycle, "sealed");
        assert_eq!(store.get_run("t-l1").unwrap().unwrap().lifecycle, "discarded");

        let dead_ends = store.list_notes(Some("project:proj-x"), Some("dead_end"), true).unwrap();
        assert_eq!(dead_ends.len(), 2);
        assert!(dead_ends.iter().all(|n| n.pinned == 1));
    }

    #[test]
    fn sleep_proposal_writes_to_lessons_md_only_after_approval() {
        let dir = tempfile::tempdir().unwrap();
        let store = V2Store::open(dir.path()).unwrap();
        let lessons = dir.path().join("lessons.md");
        for i in 0..2 {
            store
                .upsert_note(
                    "proj-x",
                    &NoteRow {
                        id: format!("gm-{i}"),
                        scope: "project:proj-x".into(),
                        run_id: None,
                        kind: "grader_miss".into(),
                        subject: "retry jitter".into(),
                        body: "Always add jitter on pipe reconnect".into(),
                        meta_json: "{}".into(),
                        disposition: "active".into(),
                        kripke: "true".into(),
                        valid_to: None,
                        superseded_by: None,
                        expires_at: None,
                        decay: 1.0,
                        pinned: 0,
                        cluster_key: Some("retry_jitter".into()),
                        source_event_id: format!("ev-{i}"),
                        created_at: Utc::now().to_rfc3339(),
                    },
                )
                .unwrap();
        }
        let report = run_sleep_cycle(&store, "proj-x", 0.85).unwrap();
        assert_eq!(report.decayed_count, 2);
        assert_eq!(report.proposal_card_ids.len(), 1);
        assert!(!lessons.exists());

        let written = approve_sleep_proposal(&store, &report.proposal_card_ids[0], &lessons).unwrap();
        assert!(written.contains("Always add jitter on pipe reconnect"));
        assert!(fs::read_to_string(&lessons).unwrap().contains("[collab]"));
    }
}
