use orca_workspace::fs_ops::open_contained_regular_file;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const GLOBAL_SKILL_INDEX_MAX_CHARS: usize = 12_000;
pub const MAX_SKILL_HEADER_BYTES: usize = 2048;
pub const MAX_SKILL_FILE_BYTES: usize = 32 * 1024;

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillMetadata {
    pub id: String,
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub traits: Vec<String>,
    #[serde(default)]
    pub bot_roles: Vec<String>,
    #[serde(default)]
    pub path_globs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_when: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_boundary: Option<String>,
    pub status: String,
    pub source: String,
    pub dir_path: PathBuf,
    pub skill_file: PathBuf,
    pub content_sha256: String,
}

#[derive(Debug, Default, Deserialize)]
struct RawSkillFrontmatter {
    name: Option<String>,
    description: Option<String>,
    #[serde(default)]
    traits: Vec<String>,
    #[serde(default)]
    bot_roles: Vec<String>,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    path_globs: Vec<String>,
    applies_when: Option<String>,
    failure_boundary: Option<String>,
    status: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedSkillFrontmatter {
    pub name: String,
    pub description: String,
    pub traits: Vec<String>,
    pub bot_roles: Vec<String>,
    pub path_globs: Vec<String>,
    pub applies_when: Option<String>,
    pub failure_boundary: Option<String>,
    pub status: String,
}

/// Parses optional YAML `--- ... ---` frontmatter from a `SKILL.md` file, falling back
/// gracefully to legacy line-based description extraction when frontmatter is absent or partial.
pub fn parse_skill_frontmatter(raw: &str, fallback_name: &str) -> ParsedSkillFrontmatter {
    let mut parsed = RawSkillFrontmatter::default();
    let trimmed = raw.trim_start_matches('\u{feff}');
    if let Some(after_open) = trimmed
        .strip_prefix("---\n")
        .or_else(|| trimmed.strip_prefix("---\r\n"))
    {
        if let Some(end_idx) = after_open
            .find("\n---")
            .or_else(|| after_open.find("\r\n---"))
        {
            let yaml_block = &after_open[..end_idx];
            if let Ok(fm) = serde_yaml::from_str::<RawSkillFrontmatter>(yaml_block) {
                parsed = fm;
            }
        }
    }

    let name = parsed
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_name)
        .to_string();
    let description = parsed
        .description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or_else(|| extract_summary(raw));
    let mut bot_roles: Vec<String> = parsed
        .bot_roles
        .into_iter()
        .chain(parsed.roles)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    bot_roles.sort();
    bot_roles.dedup();

    let mut traits: Vec<String> = parsed
        .traits
        .into_iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    traits.sort();
    traits.dedup();

    let path_globs: Vec<String> = parsed
        .path_globs
        .into_iter()
        .map(|s| s.trim().replace('\\', "/"))
        .filter(|s| !s.is_empty())
        .collect();

    let status = match parsed
        .status
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("candidate") => "candidate".into(),
        Some("retired") => "retired".into(),
        _ => "active".into(),
    };

    ParsedSkillFrontmatter {
        name,
        description,
        traits,
        bot_roles,
        path_globs,
        applies_when: parsed
            .applies_when
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        failure_boundary: parsed
            .failure_boundary
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
        status,
    }
}

fn sanitize_skill_id(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "skill".into()
    } else {
        trimmed.chars().take(64).collect()
    }
}

fn scan_skill_collection(
    root: &Path,
    rel_base: &Path,
    source: &str,
    implied_role: Option<&str>,
    implied_trait: Option<&str>,
    seen: &mut HashMap<String, SkillMetadata>,
) {
    let dir = root.join(rel_base);
    let Ok(read_dir) = fs::read_dir(&dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.is_dir())
        .collect();
    children.sort();

    for skill_dir in children {
        let Some(folder_name) = skill_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if matches!(folder_name, "roles" | "stacks" | "library") && rel_base == Path::new("skills")
        {
            continue;
        }
        let rel_skill = rel_base.join(folder_name).join("SKILL.md");
        let Ok(raw) = open_contained_regular_file(root, &rel_skill, MAX_SKILL_FILE_BYTES) else {
            continue;
        };
        let mut fm = parse_skill_frontmatter(&raw, folder_name);
        if let Some(role) = implied_role {
            let r = role.to_ascii_lowercase();
            if !fm.bot_roles.iter().any(|x| x == &r) {
                fm.bot_roles.push(r);
            }
        }
        if let Some(tr) = implied_trait {
            let t = tr.to_ascii_lowercase();
            if !fm.traits.iter().any(|x| x == &t) {
                fm.traits.push(t);
            }
        }
        let id = sanitize_skill_id(folder_name);
        let sha = hex::encode(Sha256::digest(raw.as_bytes()));
        let canon_dir = fs::canonicalize(&skill_dir).unwrap_or(skill_dir);
        let canon_file = fs::canonicalize(root.join(&rel_skill))
            .unwrap_or_else(|_| root.join(&rel_skill));
        seen.entry(id.clone()).or_insert(SkillMetadata {
            id,
            name: fm.name,
            description: fm.description,
            traits: fm.traits,
            bot_roles: fm.bot_roles,
            path_globs: fm.path_globs,
            applies_when: fm.applies_when,
            failure_boundary: fm.failure_boundary,
            status: fm.status,
            source: source.to_string(),
            dir_path: canon_dir,
            skill_file: canon_file,
            content_sha256: sha,
        });
    }
}

/// Resolves the user's personal Copilot home (`$COPILOT_HOME` or `~/.copilot`) when present.
/// Returns `None` if disabled via `ORCA_DISABLE_PERSONAL_SKILLS=1` or when no `skills/` dir exists.
pub fn resolve_personal_copilot_home() -> Option<PathBuf> {
    if std::env::var("ORCA_DISABLE_PERSONAL_SKILLS")
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false)
    {
        return None;
    }
    let home = std::env::var("COPILOT_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .or_else(|_| std::env::var("USERPROFILE"))
                .ok()
                .filter(|s| !s.trim().is_empty())
                .map(|h| PathBuf::from(h).join(".copilot"))
        })?;
    if home.join("skills").is_dir() {
        Some(home)
    } else {
        None
    }
}

/// Discovers all structured skills across `config_root/skills/` (flat, `roles/<bot>/`,
/// `stacks/<trait>/`, `library/`) and any repo-local `.github/skills`, `.agents/skills`,
/// or `.claude/skills` directories, rejecting symlinks and path traversal via
/// `open_contained_regular_file`.
pub fn discover_skills(config_root: &Path, repo_roots: &[PathBuf]) -> Vec<SkillMetadata> {
    discover_skills_with_personal(config_root, repo_roots, None)
}

/// Same as `discover_skills`, additionally indexing the user's personal Copilot skills
/// under `<personal_copilot_home>/skills/` (source: `"personal"`).
pub fn discover_skills_with_personal(
    config_root: &Path,
    repo_roots: &[PathBuf],
    personal_copilot_home: Option<&Path>,
) -> Vec<SkillMetadata> {
    let mut seen: HashMap<String, SkillMetadata> = HashMap::new();

    if config_root.is_dir() {
        scan_skill_collection(config_root, Path::new("skills"), "global", None, None, &mut seen);
        scan_skill_collection(
            config_root,
            Path::new("skills/library"),
            "library",
            None,
            None,
            &mut seen,
        );

        if let Ok(role_dirs) = fs::read_dir(config_root.join("skills").join("roles")) {
            let mut roles: Vec<PathBuf> = role_dirs
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.is_dir())
                .collect();
            roles.sort();
            for rdir in roles {
                if let Some(role_name) = rdir.file_name().and_then(|n| n.to_str()) {
                    let rel = Path::new("skills/roles").join(role_name);
                    scan_skill_collection(config_root, &rel, "role", Some(role_name), None, &mut seen);
                }
            }
        }

        if let Ok(stack_dirs) = fs::read_dir(config_root.join("skills").join("stacks")) {
            let mut stacks: Vec<PathBuf> = stack_dirs
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.is_dir())
                .collect();
            stacks.sort();
            for sdir in stacks {
                if let Some(trait_name) = sdir.file_name().and_then(|n| n.to_str()) {
                    let rel = Path::new("skills/stacks").join(trait_name);
                    scan_skill_collection(
                        config_root,
                        &rel,
                        "stack",
                        None,
                        Some(trait_name),
                        &mut seen,
                    );
                }
            }
        }
    }

    if let Some(copilot_home) = personal_copilot_home {
        if copilot_home.join("skills").is_dir() {
            scan_skill_collection(
                copilot_home,
                Path::new("skills"),
                "personal",
                None,
                None,
                &mut seen,
            );
        }
    }

    let mut seen_roots = BTreeSet::new();
    for root in repo_roots {
        let canon = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        if !seen_roots.insert(canon.clone()) {
            continue;
        }
        for rel_dir in [".github/skills", ".agents/skills", ".claude/skills"] {
            scan_skill_collection(&canon, Path::new(rel_dir), "repo", None, None, &mut seen);
        }
    }

    let mut out: Vec<SkillMetadata> = seen.into_values().collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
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
        for rel_dir in [".github/skills", ".agents/skills", ".claude/skills"] {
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parse_frontmatter_and_discover_role_stack_and_repo_skills() {
        let dir = tempdir().unwrap();
        let cfg = dir.path().join("cfg");
        let repo = dir.path().join("repo");
        fs::create_dir_all(cfg.join("skills/roles/app/ui-check")).unwrap();
        fs::create_dir_all(cfg.join("skills/stacks/vue/pinia-guard")).unwrap();
        fs::create_dir_all(repo.join(".agents/skills/repo-local")).unwrap();

        fs::write(
            cfg.join("skills/roles/app/ui-check/SKILL.md"),
            "---\nname: UI Check\ndescription: Verify UI diffs\ntraits: [vue, playwright]\npath_globs: [\"**/*.tsx\"]\napplies_when: UI PRs\nfailure_boundary: Skip backend-only changes\n---\n# Body\n",
        )
        .unwrap();
        fs::write(
            cfg.join("skills/stacks/vue/pinia-guard/SKILL.md"),
            "---\ndescription: Safe Pinia stores\n---\n# Pinia\n",
        )
        .unwrap();
        fs::write(
            repo.join(".agents/skills/repo-local/SKILL.md"),
            "# Repo Local\nRun custom repo tests.\n",
        )
        .unwrap();

        let found = discover_skills(&cfg, &[repo]);
        assert_eq!(found.len(), 3);
        let ui = found.iter().find(|s| s.id == "ui-check").unwrap();
        assert_eq!(ui.name, "UI Check");
        assert!(ui.bot_roles.contains(&"app".to_string()));
        assert!(ui.traits.contains(&"vue".to_string()));
        assert_eq!(ui.path_globs, vec!["**/*.tsx"]);
        assert_eq!(ui.failure_boundary.as_deref(), Some("Skip backend-only changes"));

        let pinia = found.iter().find(|s| s.id == "pinia-guard").unwrap();
        assert!(pinia.traits.contains(&"vue".to_string()));
        assert_eq!(pinia.source, "stack");

        let local = found.iter().find(|s| s.id == "repo-local").unwrap();
        assert_eq!(local.source, "repo");

        // Personal ~/.copilot/skills + repo .github/skills also unify cleanly.
        let copilot_home = dir.path().join("copilot-home");
        fs::create_dir_all(copilot_home.join("skills/investigate")).unwrap();
        fs::write(
            copilot_home.join("skills/investigate/SKILL.md"),
            "---\nname: investigate\ndescription: Forensic read-only investigation\n---\n# Investigate\n",
        )
        .unwrap();
        let repo_gh = dir.path().join("repo-gh");
        fs::create_dir_all(repo_gh.join(".github/skills/gh-deploy")).unwrap();
        fs::write(
            repo_gh.join(".github/skills/gh-deploy/SKILL.md"),
            "---\nname: gh-deploy\ndescription: Repo GitHub skill\n---\n# GH Deploy\n",
        )
        .unwrap();
        let unified = discover_skills_with_personal(&cfg, &[repo_gh], Some(&copilot_home));
        let inv = unified.iter().find(|s| s.id == "investigate").unwrap();
        assert_eq!(inv.source, "personal");
        let gh = unified.iter().find(|s| s.id == "gh-deploy").unwrap();
        assert_eq!(gh.source, "repo");
    }
}
