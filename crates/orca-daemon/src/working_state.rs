use crate::dispatch::DaemonState;
use crate::ledger::LEDGER_WRITE_SCOPE;
use chrono::{DateTime, Utc};
use orca_storage::{CoreDb, ProjectStateCardRecord};
use orca_workspace::fs_ops::SelfWriteRegistry;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const STATE_CAPSULE_MAX_BYTES: usize = 1_400;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkingStateSnapshot {
    pub project_slug: String,
    pub project_name: String,
    pub registered_project_id: Option<String>,
    pub last_session_id: String,
    pub client_label: String,
    pub active_goal: Option<String>,
    pub verified_outputs: Vec<(String, u64)>,
    pub open_blockers: Vec<String>,
    pub resume_next_step: Option<String>,
    pub updated_at_ms: i64,
}

pub fn project_slug(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() || lower == '_' {
            out.push(lower);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "workspace".to_string()
    } else {
        trimmed
    }
}

pub fn state_md_path(ledger_dir: &Path, slug: &str) -> PathBuf {
    ledger_dir
        .join("projects")
        .join(project_slug(slug))
        .join("STATE.md")
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

fn one_line(s: &str, max_bytes: usize) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_utf8(collapsed.trim(), max_bytes)
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn render_state_markdown(snap: &WorkingStateSnapshot) -> String {
    let ts_iso = DateTime::<Utc>::from_timestamp_millis(snap.updated_at_ms)
        .map(|dt| dt.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| "unknown".into());
    let short_sid = &snap.last_session_id[..snap.last_session_id.len().min(8)];
    let mut md = String::new();
    md.push_str(&format!("# Working State — {}\n\n", snap.project_name));
    md.push_str(&format!(
        "- **Updated:** {ts_iso}\n- **Last Session:** `{short_sid}` ({})\n",
        snap.client_label
    ));
    if let Some(ref goal) = snap.active_goal {
        let clean = one_line(goal, 220);
        if !clean.is_empty() {
            md.push_str(&format!("- **Active Goal:** {clean}\n"));
        }
    }
    if !snap.verified_outputs.is_empty() {
        md.push_str("- **Verified Outputs on Disk:**\n");
        for (path, size) in snap.verified_outputs.iter().take(6) {
            md.push_str(&format!(
                "  - `{}` ({})\n",
                one_line(path, 160),
                format_bytes(*size)
            ));
        }
    }
    if !snap.open_blockers.is_empty() {
        md.push_str("- **Recent Blockers / Failures:**\n");
        for b in snap.open_blockers.iter().take(3) {
            let clean = one_line(b, 180);
            if !clean.is_empty() {
                md.push_str(&format!("  - {clean}\n"));
            }
        }
    }
    if let Some(ref next) = snap.resume_next_step {
        let clean = one_line(next, 220);
        if !clean.is_empty() {
            md.push_str(&format!("- **Resume Next Step:** {clean}\n"));
        }
    }
    truncate_utf8(&md, STATE_CAPSULE_MAX_BYTES)
}

fn write_atomic_file(target: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension(format!("md.tmp.{}", Uuid::new_v4().simple()));
    std::fs::write(&tmp, content).map_err(|e| e.to_string())?;
    if std::fs::rename(&tmp, target).is_err() {
        let res = std::fs::write(target, content);
        let _ = std::fs::remove_file(&tmp);
        res.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Atomically updates `<ledger_dir>/projects/<slug>/STATE.md` and mirrors the structured
/// summary to `project_state_cards` (for registered Orca projects, preserving locked owner notes).
pub fn persist_working_state(
    ledger_dir: &Path,
    self_writes: &SelfWriteRegistry,
    core_db: &CoreDb,
    snap: &WorkingStateSnapshot,
) -> Result<PathBuf, String> {
    let target = state_md_path(ledger_dir, &snap.project_slug);
    let rendered = render_state_markdown(snap);
    write_atomic_file(&target, &rendered)?;
    let rel = format!("projects/{}/STATE.md", project_slug(&snap.project_slug));
    self_writes.record_write(LEDGER_WRITE_SCOPE, &rel);

    if let Some(ref pid) = snap.registered_project_id {
        let existing = core_db.get_project_state_card(pid).ok().flatten();
        let status_line = snap
            .active_goal
            .as_deref()
            .map(|g| one_line(g, 160))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Active in session {}", &snap.last_session_id[..snap.last_session_id.len().min(8)]));
        let blocker = if snap.open_blockers.is_empty() {
            None
        } else {
            Some(one_line(&snap.open_blockers.join(" | "), 220))
        };
        let next_action = snap
            .resume_next_step
            .as_deref()
            .map(|s| one_line(s, 220))
            .filter(|s| !s.is_empty());
        let evidence_status = if !snap.verified_outputs.is_empty() {
            "verified"
        } else {
            "partial_verified"
        };
        let card = ProjectStateCardRecord {
            project_id: pid.clone(),
            status: status_line,
            zone: existing
                .as_ref()
                .map(|c| c.zone.clone())
                .unwrap_or_else(|| "ergodic_sandbox".into()),
            blocker_waiting_on: blocker,
            next_action,
            evidence_status: evidence_status.into(),
            follow_up_date: existing.as_ref().and_then(|c| c.follow_up_date.clone()),
            owner_note: existing.as_ref().and_then(|c| c.owner_note.clone()),
            owner_note_locked: existing
                .as_ref()
                .map(|c| c.owner_note_locked)
                .unwrap_or(true),
            updated_at: snap.updated_at_ms,
            app_tier: existing
                .as_ref()
                .map(|c| c.app_tier.clone())
                .unwrap_or_else(|| "C".into()),
            active_epoch_sha: existing.and_then(|c| c.active_epoch_sha),
        };
        let _ = core_db.upsert_project_state_card(&card, false);
    }

    Ok(target)
}

/// Reads the bounded Working State capsule (`STATE.md`) for prompt injection into interactive Chat.
pub fn read_project_state_capsule(
    ledger_dir: &Path,
    project_name: &str,
    registered_project_id: Option<&str>,
    core_db: &CoreDb,
) -> Option<String> {
    let path = state_md_path(ledger_dir, project_name);
    if let Ok(raw) = std::fs::read_to_string(&path) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return Some(truncate_utf8(trimmed, STATE_CAPSULE_MAX_BYTES));
        }
    }
    if let Some(pid) = registered_project_id {
        if let Ok(Some(card)) = core_db.get_project_state_card(pid) {
            let mut lines = vec![
                format!("# Working State — {project_name}"),
                format!("- **Status:** {}", one_line(&card.status, 180)),
            ];
            if let Some(ref b) = card.blocker_waiting_on {
                lines.push(format!("- **Blockers:** {}", one_line(b, 180)));
            }
            if let Some(ref n) = card.next_action {
                lines.push(format!("- **Next Step:** {}", one_line(n, 180)));
            }
            if let Some(ref note) = card.owner_note {
                lines.push(format!("- **Owner Note:** {}", one_line(note, 200)));
            }
            return Some(truncate_utf8(&lines.join("\n"), STATE_CAPSULE_MAX_BYTES));
        }
    }
    None
}

/// Builds a concise pre-compaction instruction carrying the project's current `STATE.md`
/// so Copilot's `session/compact` preserves verified output paths, active goals, and blockers.
pub fn build_compaction_preserve_instructions(
    state: &DaemonState,
    session_id: &str,
) -> Option<String> {
    let rec = state.core_db.get_agent_session(session_id).ok().flatten()?;
    let project = state.core_db.get_project(&rec.project_id).ok().flatten()?;

    // Refresh STATE.md from this session's recent journal events right before compaction.
    if let Ok(events) = state.core_db.list_journal_events(session_id, 0) {
        let mut first_goal: Option<String> = None;
        let mut last_user: Option<String> = None;
        let mut blockers: Vec<String> = Vec::new();
        let mut outputs: Vec<(String, u64)> = Vec::new();
        let mut seen_paths = std::collections::HashSet::new();

        for ev in &events {
            if ev.channel == orca_protocol::OrcaChannel::Analysis {
                continue;
            }
            if ev.event_type == "user.prompt" {
                if let Some(txt) = ev.payload.get("text").and_then(|v| v.as_str()) {
                    let clean = one_line(txt, 220);
                    if !clean.is_empty() && !clean.eq_ignore_ascii_case("resume") {
                        if first_goal.is_none() {
                            first_goal = Some(clean.clone());
                        }
                        last_user = Some(clean);
                    }
                }
            } else if ev.event_type == "acp.event"
                && ev.payload.get("type").and_then(|v| v.as_str()) == Some("tool_update")
            {
                let status = ev
                    .payload
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if matches!(status, "failed" | "error") {
                    let name = ev
                        .payload
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("tool");
                    if blockers.len() < 3 {
                        blockers.push(format!("Tool failed: {}", one_line(name, 120)));
                    }
                }
                if let Some(locs) = ev.payload.get("locations").and_then(|v| v.as_array()) {
                    for loc in locs {
                        if let Some(p) = loc.get("path").and_then(|v| v.as_str()) {
                            let pb = Path::new(p);
                            if pb.is_file() && seen_paths.insert(p.to_string()) {
                                if let Ok(meta) = std::fs::metadata(pb) {
                                    outputs.push((p.to_string(), meta.len()));
                                }
                            }
                        }
                    }
                }
            }
        }
        if first_goal.is_some() || !outputs.is_empty() {
            if outputs.len() > 6 {
                let start = outputs.len() - 6;
                outputs = outputs.split_off(start);
            }
            let snap = WorkingStateSnapshot {
                project_slug: project_slug(&project.name),
                project_name: project.name.clone(),
                registered_project_id: Some(project.id.clone()),
                last_session_id: rec
                    .native_session_id
                    .clone()
                    .unwrap_or_else(|| rec.id.clone()),
                client_label: format!("{}-acp", rec.agent_kind.as_str()),
                active_goal: first_goal,
                verified_outputs: outputs,
                open_blockers: blockers,
                resume_next_step: last_user,
                updated_at_ms: Utc::now().timestamp_millis(),
            };
            let _ = persist_working_state(
                &state.ledger_dir,
                &state.self_writes,
                &state.core_db,
                &snap,
            );
        }
    }

    let capsule = read_project_state_capsule(
        &state.ledger_dir,
        &project.name,
        Some(&project.id),
        &state.core_db,
    )?;
    Some(format!(
        "Preserve the following active project Working State (exact file paths, active goal, and open blockers) verbatim in the compacted summary:\n\n{capsule}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_protocol::{ProjectConfig, ProjectRecord};
    use tempfile::tempdir;

    #[test]
    fn persists_state_md_and_preserves_locked_owner_note() {
        let dir = tempdir().unwrap();
        let db = CoreDb::open_in_memory().unwrap();
        let self_writes = SelfWriteRegistry::new();
        db.upsert_project(&ProjectRecord {
            id: "p-local".into(),
            name: "localLLM".into(),
            root_path: "D:\\Workspace\\localLLM".into(),
            config: ProjectConfig::default(),
            updated_at: 100,
        })
        .unwrap();

        // Human locks an owner note on the state card first
        db.upsert_project_state_card(
            &ProjectStateCardRecord {
                project_id: "p-local".into(),
                status: "initial".into(),
                zone: "ergodic_sandbox".into(),
                blocker_waiting_on: None,
                next_action: None,
                evidence_status: "partial_verified".into(),
                follow_up_date: None,
                owner_note: Some("Never overwrite novel source files".into()),
                owner_note_locked: true,
                updated_at: 100,
                app_tier: "B".into(),
                active_epoch_sha: None,
            },
            true,
        )
        .unwrap();

        let snap = WorkingStateSnapshot {
            project_slug: project_slug("localLLM"),
            project_name: "localLLM".into(),
            registered_project_id: Some("p-local".into()),
            last_session_id: "742f6508-d400-4444".into(),
            client_label: "copilot-cli".into(),
            active_goal: Some("Extract complete world model from two novels".into()),
            verified_outputs: vec![("world_models/bibles/characters.md".into(), 48_120)],
            open_blockers: vec!["429 rate limit on auto-approval judge".into()],
            resume_next_step: Some("Resume synthesizing chapter 34-36 bible".into()),
            updated_at_ms: 1_766_750_000_000,
        };
        let path = persist_working_state(dir.path(), &self_writes, &db, &snap).unwrap();
        assert!(path.is_file());

        let capsule =
            read_project_state_capsule(dir.path(), "localLLM", Some("p-local"), &db).unwrap();
        assert!(capsule.contains("Extract complete world model"));
        assert!(capsule.contains("world_models/bibles/characters.md"));
        assert!(capsule.contains("429 rate limit"));

        // Verify locked owner_note and app_tier were preserved in SQLite
        let card = db.get_project_state_card("p-local").unwrap().unwrap();
        assert_eq!(
            card.owner_note.as_deref(),
            Some("Never overwrite novel source files")
        );
        assert_eq!(card.app_tier, "B");
        assert_eq!(card.evidence_status, "verified");
    }
}
