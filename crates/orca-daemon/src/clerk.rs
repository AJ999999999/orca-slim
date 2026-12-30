use crate::store::{
    CardAttachments, CardGates, CardHeader, CardRow, CardSummary, NoteRow, TenSecondBox, V2Store,
};
use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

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
