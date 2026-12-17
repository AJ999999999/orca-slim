use orca_workspace::fs_ops::open_contained_regular_file;
use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const GLOBAL_SKILL_INDEX_MAX_CHARS: usize = 12_000;
pub const MAX_SKILL_HEADER_BYTES: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillEntry {
    pub name: String,
    pub path: PathBuf,
    pub summary: String,
}

#[derive(Debug, Clone, Default)]
pub struct SkillIndex {
    pub entries: Vec<SkillEntry>,
    pub rendered: String,
}

/// Scans `.agents/skills` and `.claude/skills` across `project_roots` with:
/// - Canonical-path deduplication (never object-reference identity)
/// - Disabled skill filtering
/// - Fair per-project char cap so one verbose project never starves siblings.
pub fn load_skill_index(
    project_roots: &[PathBuf],
    disabled_skills: &[String],
) -> SkillIndex {
    let disabled: HashSet<String> = disabled_skills
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let mut seen_roots = BTreeSet::new();
    let mut unique_roots = Vec::new();
    for root in project_roots {
        let canon = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if seen_roots.insert(canon.clone()) {
            unique_roots.push(canon);
        }
    }

    if unique_roots.is_empty() {
        return SkillIndex::default();
    }

    let per_project_budget = (GLOBAL_SKILL_INDEX_MAX_CHARS / unique_roots.len()).max(1000);
    let mut entries = Vec::new();
    let mut lines = Vec::new();
    let mut total_chars = 0usize;

    for root in &unique_roots {
        let mut proj_chars = 0usize;
        for rel_dir in [".agents/skills", ".claude/skills"] {
            let skills_dir = root.join(rel_dir);
            let Ok(read_dir) = fs::read_dir(&skills_dir) else {
                continue;
            };
            let mut dirs: Vec<PathBuf> = read_dir
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();

            for skill_dir in dirs {
                let Some(name) = skill_dir.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if disabled.contains(&name.to_ascii_lowercase()) {
                    continue;
                }
                let rel_skill = Path::new(rel_dir).join(name).join("SKILL.md");
                let Ok(header) = open_contained_regular_file(root, &rel_skill, MAX_SKILL_HEADER_BYTES)
                else {
                    continue;
                };
                let summary = extract_summary(&header);
                let line = format!("- {name}: {summary}");
                if proj_chars + line.len() > per_project_budget
                    || total_chars + line.len() > GLOBAL_SKILL_INDEX_MAX_CHARS
                {
                    break;
                }
                proj_chars += line.len() + 1;
                total_chars += line.len() + 1;
                lines.push(line);
                entries.push(SkillEntry {
                    name: name.to_string(),
                    path: root.join(rel_skill),
                    summary,
                });
            }
        }
    }

    SkillIndex {
        entries,
        rendered: lines.join("\n"),
    }
}

fn extract_summary(raw: &str) -> String {
    for line in raw.lines() {
        let t = line.trim();
        if let Some(desc) = t.strip_prefix("description:") {
            return desc.trim().trim_matches('"').trim_matches('\'').to_string();
        }
    }
    raw.lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && *l != "---")
        .unwrap_or("Skill")
        .chars()
        .take(120)
        .collect()
}
