use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use tokio::sync::Mutex as AsyncMutex;

pub const PROJECT_MAIN_SETTING_PREFIX: &str = "project_main_session:";
pub const MAX_DYNAMIC_SKILLS_PER_TURN: usize = 2;
pub const MAX_DYNAMIC_SKILL_TOTAL_BYTES: usize = 4_500;
const MIN_DYNAMIC_SKILL_SCORE: i64 = 3;

static PROJECT_MAIN_LOCKS: OnceLock<StdMutex<HashMap<String, Arc<AsyncMutex<()>>>>> =
    OnceLock::new();

pub fn project_main_session_setting_key(project_id: &str) -> String {
    format!("{PROJECT_MAIN_SETTING_PREFIX}{project_id}")
}

/// Returns a per-project async mutex that serializes turns inside the project's shared Main Loop
/// session so concurrent dispatches never interleave `journal_events` or race on ACP prompt state.
pub fn project_main_lock(project_id: &str) -> Arc<AsyncMutex<()>> {
    let locks = PROJECT_MAIN_LOCKS.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut guard = locks.lock().expect("project_main_locks poisoned");
    Arc::clone(
        guard
            .entry(project_id.to_string())
            .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
    )
}

#[derive(Debug, Clone)]
pub struct DynamicSkillMatch {
    pub id: String,
    #[allow(dead_code)]
    pub name: String,
    #[allow(dead_code)]
    pub path: PathBuf,
    #[allow(dead_code)]
    pub score: i64,
    pub body: String,
}

#[derive(Debug, Default)]
struct ParsedSkillMeta {
    name: Option<String>,
    description: String,
    traits: Vec<String>,
    path_globs: Vec<String>,
    applies_when: String,
    status: Option<String>,
}

fn parse_inline_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim().trim_start_matches('[').trim_end_matches(']');
    trimmed
        .split(',')
        .map(|part| {
            part.trim()
                .trim_matches('"')
                .trim_matches('\'')
                .to_ascii_lowercase()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_skill_frontmatter(content: &str) -> (ParsedSkillMeta, &str) {
    let normalized = content.strip_prefix('\u{feff}').unwrap_or(content);
    let Some(rest) = normalized
        .strip_prefix("---\r\n")
        .or_else(|| normalized.strip_prefix("---\n"))
    else {
        return (ParsedSkillMeta::default(), normalized);
    };
    let end_idx = rest
        .find("\n---\r\n")
        .map(|i| (i, i + 6))
        .or_else(|| rest.find("\n---\n").map(|i| (i, i + 5)));
    let Some((front_end, body_start)) = end_idx else {
        return (ParsedSkillMeta::default(), normalized);
    };
    let front = &rest[..front_end];
    let body = rest[body_start..].trim();
    let mut meta = ParsedSkillMeta::default();
    for line in front.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let val = val.trim().trim_matches('"').trim_matches('\'');
        match key.as_str() {
            "name" => meta.name = Some(val.to_string()),
            "description" => meta.description = val.to_string(),
            "traits" => meta.traits = parse_inline_list(val),
            "path_globs" => meta.path_globs = parse_inline_list(val),
            "applies_when" => meta.applies_when = val.to_string(),
            "status" => meta.status = Some(val.to_ascii_lowercase()),
            _ => {}
        }
    }
    (meta, body)
}

fn tokenize_query(text: &str) -> HashSet<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "with", "that", "this", "from", "into", "when", "what", "why", "how",
        "are", "was", "were", "have", "has", "not", "but", "can", "will", "you", "your", "our",
        "use", "all", "new", "fix", "add", "run", "set", "get", "make", "also", "then", "only",
        "just", "now", "more", "very", "like", "need", "should", "would", "could", "does", "file",
        "files", "code", "task", "work", "repo", "app", "project",
    ];
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .filter(|tok| tok.len() >= 2 && !STOP.contains(tok))
        .flat_map(|tok| {
            let mut out = vec![tok.to_string()];
            if tok.contains('-') || tok.contains('_') {
                for part in tok.split(['-', '_']) {
                    if part.len() >= 3 && !STOP.contains(&part) {
                        out.push(part.to_string());
                    }
                }
            }
            out
        })
        .collect()
}

fn truncate_utf8_clean(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    const SUFFIX: &str = "\n… [truncated for turn skill budget]";
    let content_budget = max_bytes.saturating_sub(SUFFIX.len());
    if content_budget == 0 {
        return String::new();
    }
    let mut end = content_budget;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    // Prefer cutting at a newline boundary so we don't chop a markdown rule mid-line.
    if let Some(nl) = s[..end].rfind('\n') {
        if nl > end / 2 {
            end = nl;
        }
    }
    format!("{}{SUFFIX}", &s[..end])
}

fn collect_skill_files(skill_roots: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut seen_ids = HashSet::new();
    let mut out = Vec::new();
    for root in skill_roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|x| x.path()))
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        for dir in dirs {
            let Some(id) = dir.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let id_lower = id.to_ascii_lowercase();
            let skill_file = dir.join("SKILL.md");
            if skill_file.is_file() && seen_ids.insert(id_lower.clone()) {
                out.push((id_lower, skill_file));
            }
        }
    }
    out
}

/// Scans `.copilot/skills`, `skills`, and `extra_roots` for task-relevant `SKILL.md` files,
/// returning at most `max_skills` matches whose combined body fits within `max_total_bytes`.
#[cfg(test)]
pub fn select_dynamic_task_skills(
    project_root: &Path,
    worktree_root: &Path,
    extra_roots: &[PathBuf],
    disabled_skills: &[String],
    prompt: &str,
    max_skills: usize,
    max_total_bytes: usize,
) -> Vec<DynamicSkillMatch> {
    select_dynamic_task_skills_with_pins(
        project_root,
        worktree_root,
        extra_roots,
        disabled_skills,
        prompt,
        &[],
        max_skills,
        max_total_bytes,
    )
}

/// Same as `select_dynamic_task_skills`, but resolves explicitly pinned skill IDs/names first
/// (bypassing minimum auto-score and `disabled_skills`) before filling remaining slots automatically.
#[allow(clippy::too_many_arguments)] // https://doc.rust-lang.org/clippy/
pub fn select_dynamic_task_skills_with_pins(
    project_root: &Path,
    worktree_root: &Path,
    extra_roots: &[PathBuf],
    disabled_skills: &[String],
    prompt: &str,
    pinned_skills: &[String],
    max_skills: usize,
    max_total_bytes: usize,
) -> Vec<DynamicSkillMatch> {
    if (prompt.trim().is_empty() && pinned_skills.is_empty())
        || max_skills == 0
        || max_total_bytes == 0
    {
        return Vec::new();
    }
    let mut roots = vec![
        worktree_root.join(".copilot").join("skills"),
        worktree_root.join("skills"),
    ];
    if project_root != worktree_root {
        roots.push(project_root.join(".copilot").join("skills"));
        roots.push(project_root.join("skills"));
    }
    for extra in extra_roots {
        if !roots.iter().any(|r| r == extra) {
            roots.push(extra.clone());
        }
    }

    let disabled: HashSet<String> = disabled_skills
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let pinned_set: Vec<String> = pinned_skills
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let prompt_lower = prompt.to_ascii_lowercase();
    let query_tokens = tokenize_query(prompt);

    let mut pinned_matches: Vec<(usize, String, String, PathBuf, String)> = Vec::new();
    let mut pinned_ids = HashSet::new();
    let mut candidates: Vec<(i64, String, String, PathBuf, String)> = Vec::new();

    for (id, skill_file) in collect_skill_files(&roots) {
        let Ok(raw) = std::fs::read_to_string(&skill_file) else {
            continue;
        };
        let (meta, body) = parse_skill_frontmatter(&raw);
        let body_trimmed = body.trim();
        if body_trimmed.is_empty() {
            continue;
        }
        let resolved_name = meta.name.clone().unwrap_or_else(|| id.clone());
        let name_lower = resolved_name.to_ascii_lowercase();

        if let Some(pin_pos) = pinned_set
            .iter()
            .position(|p| p == &id || p == &name_lower)
        {
            if pinned_ids.insert(id.clone()) {
                pinned_matches.push((
                    pin_pos,
                    id,
                    resolved_name,
                    skill_file,
                    body_trimmed.to_string(),
                ));
            }
            continue;
        }

        if query_tokens.is_empty()
            || disabled.contains(&id)
            || matches!(id.as_str(), "critic" | "wrap")
        {
            continue;
        }
        if let Some(ref st) = meta.status {
            if matches!(st.as_str(), "retired" | "disabled" | "archived") {
                continue;
            }
        }

        let mut score = 0i64;
        if prompt_lower.contains(&id) {
            score += 6;
        }
        let id_tokens = tokenize_query(&id);
        for tok in &id_tokens {
            if query_tokens.contains(tok) {
                score += 2;
            }
        }
        for tr in &meta.traits {
            if query_tokens.contains(tr) || prompt_lower.contains(tr) {
                score += 3;
            }
        }
        for glob in &meta.path_globs {
            let ext_hint = glob.rsplit('.').next().unwrap_or("");
            if ext_hint.len() >= 2
                && ext_hint.chars().all(|c| c.is_ascii_alphanumeric())
                && prompt_lower.contains(&format!(".{ext_hint}"))
            {
                score += 3;
            }
            for seg in glob.split(['/', '\\', '*']) {
                let s = seg.trim();
                if s.len() >= 4 && prompt_lower.contains(s) {
                    score += 2;
                }
            }
        }
        let desc_tokens = tokenize_query(&format!("{} {}", meta.description, meta.applies_when));
        let mut desc_hits = 0i64;
        for tok in &query_tokens {
            if desc_tokens.contains(tok) {
                desc_hits += 1;
            }
        }
        score += desc_hits.min(6);

        if score >= MIN_DYNAMIC_SKILL_SCORE {
            candidates.push((
                score,
                id.clone(),
                meta.name.unwrap_or(id),
                skill_file,
                body_trimmed.to_string(),
            ));
        }
    }

    pinned_matches.sort_by_key(|(pos, _, _, _, _)| *pos);
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut ordered: Vec<(i64, String, String, PathBuf, String)> = pinned_matches
        .into_iter()
        .map(|(_, id, name, path, body)| (100, id, name, path, body))
        .collect();
    for cand in candidates {
        if ordered.len() >= max_skills {
            break;
        }
        if !pinned_ids.contains(&cand.1) {
            ordered.push(cand);
        }
    }

    let mut selected = Vec::new();
    let mut remaining_bytes = max_total_bytes;
    let count = max_skills.min(ordered.len());
    for (idx, (score, id, name, path, body)) in ordered.into_iter().take(count).enumerate() {
        if remaining_bytes < 120 {
            break;
        }
        let slots_left = count.saturating_sub(idx);
        let budget = remaining_bytes / slots_left.max(1);
        let clipped = truncate_utf8_clean(&body, budget);
        remaining_bytes = remaining_bytes.saturating_sub(clipped.len());
        selected.push(DynamicSkillMatch {
            id,
            name,
            path,
            score,
            body: clipped,
        });
    }
    selected
}

pub fn format_dynamic_skills_block(matches: &[DynamicSkillMatch]) -> Option<String> {
    if matches.is_empty() {
        return None;
    }
    let mut out = String::from("\n\n[Dynamic Task Skills — loaded for this task only]\n");
    for m in matches {
        out.push_str(&format!("\n### Skill: {}\n{}\n", m.id, m.body));
    }
    Some(out)
}

/// Extracts `(since_seq_exclusive, until_seq_inclusive)` ranges from a card payload.
/// Returns `None` for legacy cards without any journal range metadata.
pub fn extract_journal_ranges(payload: &serde_json::Value) -> Option<Vec<(i64, Option<i64>)>> {
    if let Some(arr) = payload.get("journal_ranges").and_then(serde_json::Value::as_array) {
        let mut ranges = Vec::new();
        for item in arr {
            if let Some(pair) = item.as_array() {
                if pair.len() == 2 {
                    if let (Some(since), Some(until)) = (pair[0].as_i64(), pair[1].as_i64()) {
                        ranges.push((since, Some(until)));
                    }
                }
            }
        }
        if !ranges.is_empty() {
            return Some(ranges);
        }
    }
    let has_since = payload.get("journal_since_seq").and_then(serde_json::Value::as_i64);
    let has_until = payload.get("journal_until_seq").and_then(serde_json::Value::as_i64);
    if has_since.is_some() || has_until.is_some() {
        return Some(vec![(has_since.unwrap_or(0), has_until)]);
    }
    None
}

/// Filters events belonging to any `(since_exclusive, until_inclusive)` range.
pub fn filter_events_by_ranges<T>(
    events: Vec<T>,
    ranges: &[(i64, Option<i64>)],
    seq_of: impl Fn(&T) -> i64,
) -> Vec<T> {
    events
        .into_iter()
        .filter(|ev| {
            let seq = seq_of(ev);
            ranges
                .iter()
                .any(|&(since, until)| seq > since && until.map_or(true, |u| seq <= u))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write_skill(root: &Path, id: &str, status: &str, traits: &str, desc: &str, body: &str) {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let content = format!(
            "---\nname: {id}\ndescription: {desc}\ntraits: [{traits}]\nstatus: {status}\n---\n\n{body}\n"
        );
        std::fs::write(dir.join("SKILL.md"), content).unwrap();
    }

    #[test]
    fn selects_top_relevant_skills_and_enforces_filters_and_budget() {
        let tmp = tempdir().unwrap();
        let skills_root = tmp.path().join("skills");
        write_skill(
            &skills_root,
            "frontend-design-system",
            "active",
            "ui, frontend, css, react, responsive",
            "CSS token enforcement and responsive layout rules",
            "Use tokens.css custom properties only.",
        );
        write_skill(
            &skills_root,
            "sre-diagnostics",
            "active",
            "sre, outage, latency, incident",
            "Diagnose production outages and latency spikes",
            "Check metrics before restarting services.",
        );
        write_skill(
            &skills_root,
            "api-review-pack",
            "active",
            "api, rest, openapi, frontend",
            "API contract review checklist",
            "Verify backwards compatibility.",
        );
        write_skill(
            &skills_root,
            "cicd-pipeline",
            "active",
            "ci, cd, deploy, ui",
            "Pipeline release rules",
            "Pin container digests.",
        );
        write_skill(
            &skills_root,
            "wrap",
            "active",
            "ui, css, frontend",
            "Interactive wrap skill",
            "Must never auto-load.",
        );
        write_skill(
            &skills_root,
            "critic",
            "active",
            "ui, css, frontend",
            "Explicit critic skill",
            "Must never auto-load.",
        );
        write_skill(
            &skills_root,
            "old-css-skill",
            "retired",
            "ui, css, frontend",
            "Deprecated frontend rules",
            "Should be skipped.",
        );
        write_skill(
            &skills_root,
            "disabled-css-skill",
            "active",
            "ui, css, frontend",
            "Disabled frontend rules",
            "Should be skipped.",
        );

        let hits = select_dynamic_task_skills(
            tmp.path(),
            tmp.path(),
            &[],
            &["disabled-css-skill".into()],
            "Fix the responsive css spacing and react layout in our frontend ui",
            MAX_DYNAMIC_SKILLS_PER_TURN,
            MAX_DYNAMIC_SKILL_TOTAL_BYTES,
        );
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id, "frontend-design-system");
        assert!(!hits.iter().any(|h| matches!(
            h.id.as_str(),
            "wrap" | "critic" | "old-css-skill" | "disabled-css-skill"
        )));

        let sre_hits = select_dynamic_task_skills(
            tmp.path(),
            tmp.path(),
            &[],
            &[],
            "Investigate production outage and high latency incident",
            MAX_DYNAMIC_SKILLS_PER_TURN,
            MAX_DYNAMIC_SKILL_TOTAL_BYTES,
        );
        assert!(!sre_hits.is_empty());
        assert_eq!(sre_hits[0].id, "sre-diagnostics");

        // Enforce strict byte cap
        let huge_dir = tmp.path().join("huge");
        let huge_skills = huge_dir.join("skills");
        let long_body = "rule line\n".repeat(1_000);
        write_skill(
            &huge_skills,
            "alpha-ui",
            "active",
            "ui, css",
            "UI rule alpha",
            &long_body,
        );
        write_skill(
            &huge_skills,
            "beta-ui",
            "active",
            "ui, css",
            "UI rule beta",
            &long_body,
        );
        let capped = select_dynamic_task_skills(
            &huge_dir,
            &huge_dir,
            &[],
            &[],
            "ui css update",
            2,
            1_200,
        );
        assert_eq!(capped.len(), 2);
        let total: usize = capped.iter().map(|m| m.body.len()).sum();
        assert!(total <= 1_400, "expected capped total near 1200, got {total}");
        assert!(format_dynamic_skills_block(&capped).is_some());
    }

    #[test]
    fn extracts_and_filters_disjoint_journal_ranges() {
        use serde_json::json;

        // Multi-range payload: initial turn (0, 10] + follow-up (20, 30], excluding interleaved Task B (11..=20)
        let multi = json!({
            "journal_since_seq": 0,
            "journal_until_seq": 30,
            "journal_ranges": [[0, 10], [20, 30]]
        });
        let ranges = extract_journal_ranges(&multi).unwrap();
        assert_eq!(ranges, vec![(0, Some(10)), (20, Some(30))]);
        let seqs: Vec<i64> = (1..=35).collect();
        let kept = filter_events_by_ranges(seqs, &ranges, |s| *s);
        let expected: Vec<i64> = (1..=10).chain(21..=30).collect();
        assert_eq!(kept, expected);

        // Single-range fallback
        let single = json!({ "journal_since_seq": 5, "journal_until_seq": 12 });
        assert_eq!(extract_journal_ranges(&single), Some(vec![(5, Some(12))]));
        assert_eq!(
            filter_events_by_ranges((1..=15).collect(), &extract_journal_ranges(&single).unwrap(), |s| *s),
            (6..=12).collect::<Vec<i64>>()
        );

        // Legacy payload without range metadata
        assert_eq!(extract_journal_ranges(&json!({})), None);
    }

    #[test]
    fn pinned_skills_load_without_token_match_and_respect_caps() {
        let tmp = tempfile::tempdir().unwrap();
        let skills_dir = tmp.path().join("skills");
        write_skill(
            &skills_dir,
            "issue-triage",
            "active",
            "jira, ticket",
            "Classify Jira tickets",
            "Check repro steps first.",
        );
        write_skill(
            &skills_dir,
            "sre-diagnostics",
            "active",
            "logs, pod",
            "Cluster diagnostics",
            "Inspect pod events first.",
        );
        write_skill(
            &skills_dir,
            "cicd-pipeline",
            "active",
            "deploy, ci",
            "Release pipeline",
            "Verify canary metrics.",
        );
        let hits = select_dynamic_task_skills_with_pins(
            tmp.path(),
            tmp.path(),
            &[],
            &["issue-triage".into()],
            "unrelated prompt wording",
            &["issue-triage".into(), "sre-diagnostics".into(), "cicd-pipeline".into()],
            2,
            1_000,
        );
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id, "issue-triage");
        assert_eq!(hits[1].id, "sre-diagnostics");
    }
}
