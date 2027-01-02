use crate::dispatch::DaemonState;
use crate::dispatch_mcp::resolve_orca_cli_binary;
use crate::working_state::project_slug;
use chrono::Utc;
use orca_storage::{CoreDb, IndexDb, UpsertSkillInput};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const ORCA_SOUL_START: &str = "<!-- orca-soul:start -->";
pub const ORCA_SOUL_END: &str = "<!-- orca-soul:end -->";
pub const ORCA_REPO_MEM_START: &str = "<!-- orca-repo-memory:start -->";
pub const ORCA_REPO_MEM_END: &str = "<!-- orca-repo-memory:end -->";
const MAX_SOUL_RULES: usize = 12;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoMemoryPromotionReceipt {
    pub target_path: String,
    pub target_kind: String,
    pub rule_text: String,
    pub added: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SoulSyncReceipt {
    pub instructions_path: String,
    pub rule_id: String,
    pub total_rules: usize,
    pub synced_to_copilot: bool,
    pub pinned_in_ledger: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillActivateReceipt {
    pub skill_id: String,
    pub copilot_skill_path: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CopilotMcpSyncReceipt {
    pub config_path: String,
    pub command: String,
    pub endpoint: String,
    pub synced: bool,
}

pub fn resolve_copilot_home() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("COPILOT_HOME") {
        if !dir.trim().is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".copilot"))
}

fn write_atomic_file(target: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = target.with_extension(format!("tmp.{}", Uuid::new_v4().simple()));
    std::fs::write(&tmp, content).map_err(|e| e.to_string())?;
    if std::fs::rename(&tmp, target).is_err() {
        let res = std::fs::write(target, content);
        let _ = std::fs::remove_file(&tmp);
        res.map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

fn sanitize_rule_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Promotes a concise repo-scoped convention into either `<project_root>/AGENTS.md`
/// (bounded by `<!-- orca-repo-memory:start/end -->` markers, preserving all surrounding text)
/// or `<project_root>/.copilot/skills/<slug>/SKILL.md`.
pub fn promote_rule_to_repo(
    project_root: &Path,
    rule_text: &str,
    target_kind: &str,
    skill_slug: Option<&str>,
) -> Result<RepoMemoryPromotionReceipt, String> {
    let clean_rule = sanitize_rule_line(rule_text);
    if clean_rule.is_empty() {
        return Err("rule text cannot be empty".into());
    }
    let kind_norm = target_kind.trim().to_ascii_lowercase();
    if kind_norm == "skill" {
        let raw_slug = skill_slug
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&clean_rule);
        if raw_slug.contains("..") || raw_slug.contains('/') || raw_slug.contains('\\') {
            return Err(format!("invalid skill slug '{raw_slug}'"));
        }
        let slug = project_slug(raw_slug);
        if slug.is_empty() {
            return Err("could not derive a valid skill slug".into());
        }
        let skill_path = project_root
            .join(".copilot")
            .join("skills")
            .join(&slug)
            .join("SKILL.md");
        let content = format!(
            "---\nname: {slug}\ndescription: {}\ntraits: [project-convention]\nstatus: active\n---\n\n# Skill: `{slug}`\n\n## Rule\n- {clean_rule}\n",
            clean_rule.chars().take(120).collect::<String>()
        );
        write_atomic_file(&skill_path, &content)?;
        return Ok(RepoMemoryPromotionReceipt {
            target_path: skill_path.to_string_lossy().into_owned(),
            target_kind: "skill".into(),
            rule_text: clean_rule,
            added: true,
        });
    }

    let agents_path = project_root.join("AGENTS.md");
    let existing = std::fs::read_to_string(&agents_path).unwrap_or_default();
    let bullet = format!("- {clean_rule}");
    let (next_content, added) = if let (Some(s_idx), Some(e_idx)) = (
        existing.find(ORCA_REPO_MEM_START),
        existing.find(ORCA_REPO_MEM_END),
    ) {
        if e_idx >= s_idx {
            let inner_start = s_idx + ORCA_REPO_MEM_START.len();
            let inner = &existing[inner_start..e_idx];
            if inner.lines().any(|l| l.trim() == bullet) {
                (existing, false)
            } else {
                let mut lines: Vec<String> = inner
                    .lines()
                    .map(str::trim_end)
                    .filter(|l| !l.trim().is_empty())
                    .map(ToOwned::to_owned)
                    .collect();
                lines.push(bullet.clone());
                let rebuilt = format!(
                    "{}{ORCA_REPO_MEM_START}\n{}\n{ORCA_REPO_MEM_END}{}",
                    &existing[..s_idx],
                    lines.join("\n"),
                    &existing[e_idx + ORCA_REPO_MEM_END.len()..]
                );
                (rebuilt, true)
            }
        } else {
            (
                format!(
                    "{}\n\n## Orca Repo Memory\n{ORCA_REPO_MEM_START}\n{bullet}\n{ORCA_REPO_MEM_END}\n",
                    existing.trim_end()
                ),
                true,
            )
        }
    } else if existing.trim().is_empty() {
        (
            format!(
                "# Project Agent Rules\n\n## Orca Repo Memory\n{ORCA_REPO_MEM_START}\n{bullet}\n{ORCA_REPO_MEM_END}\n"
            ),
            true,
        )
    } else {
        (
            format!(
                "{}\n\n## Orca Repo Memory\n{ORCA_REPO_MEM_START}\n{bullet}\n{ORCA_REPO_MEM_END}\n",
                existing.trim_end()
            ),
            true,
        )
    };

    if added {
        write_atomic_file(&agents_path, &next_content)?;
    }
    Ok(RepoMemoryPromotionReceipt {
        target_path: agents_path.to_string_lossy().into_owned(),
        target_kind: "agents_md".into(),
        rule_text: clean_rule,
        added,
    })
}

/// Atomically appends/updates a human-approved Soul rule strictly inside the bounded
/// `<!-- orca-soul:start --> ... <!-- orca-soul:end -->` section of `copilot-instructions.md`,
/// never modifying a single character of the user's persona/instructions above it.
pub fn upsert_soul_rule_in_copilot_home(
    copilot_home: &Path,
    rule_id: &str,
    rule_text: &str,
) -> Result<(PathBuf, usize), String> {
    let clean_rule = sanitize_rule_line(rule_text);
    if clean_rule.is_empty() {
        return Err("soul rule text cannot be empty".into());
    }
    let clean_id = project_slug(rule_id);
    let instr_path = copilot_home.join("copilot-instructions.md");
    let existing = std::fs::read_to_string(&instr_path).unwrap_or_default();

    let mut rules: Vec<(String, String)> = Vec::new();
    let (prefix, suffix) = if let Some(start) = existing.find(ORCA_SOUL_START) {
        if let Some(end_rel) = existing[start..].find(ORCA_SOUL_END) {
            let block_body = &existing[start + ORCA_SOUL_START.len()..start + end_rel];
            for line in block_body.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("- [") {
                    if let Some((id_part, text_part)) = rest.split_once("] ") {
                        rules.push((id_part.trim().to_string(), text_part.trim().to_string()));
                    }
                }
            }
            let after = &existing[start + end_rel + ORCA_SOUL_END.len()..];
            (existing[..start].trim_end().to_string(), after.to_string())
        } else {
            (existing.trim_end().to_string(), String::new())
        }
    } else {
        (existing.trim_end().to_string(), String::new())
    };

    if let Some(existing_entry) = rules.iter_mut().find(|(id, _)| id == &clean_id) {
        existing_entry.1 = clean_rule;
    } else {
        rules.push((clean_id, clean_rule));
    }
    if rules.len() > MAX_SOUL_RULES {
        let drop_n = rules.len() - MAX_SOUL_RULES;
        rules.drain(0..drop_n);
    }

    let mut block = String::new();
    block.push_str(ORCA_SOUL_START);
    block.push_str("\n## Orca Learned Soul Rules (Human-Approved)\n");
    for (id, text) in &rules {
        block.push_str(&format!("- [{id}] {text}\n"));
    }
    block.push_str(ORCA_SOUL_END);

    let mut out = String::new();
    if !prefix.is_empty() {
        out.push_str(&prefix);
        out.push_str("\n\n");
    }
    out.push_str(&block);
    if !suffix.trim().is_empty() {
        out.push('\n');
        out.push_str(suffix.trim_start());
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }

    write_atomic_file(&instr_path, &out)?;
    Ok((instr_path, rules.len()))
}

/// Approves a Soul rule: syncs it into `~/.copilot/copilot-instructions.md` (`<!-- orca-soul -->`),
/// pins it in `~/.orca-slim/memory/lessons.md`, and promotes the backing `knowledge_entries` row.
pub fn approve_soul_rule(
    state: &DaemonState,
    knowledge_id: Option<&str>,
    rule_text_override: Option<&str>,
) -> Result<SoulSyncReceipt, String> {
    let now_ms = Utc::now().timestamp_millis();
    let mut effective_text = rule_text_override
        .map(sanitize_rule_line)
        .filter(|s| !s.is_empty());
    let mut rule_id = knowledge_id
        .map(project_slug)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("soul-{}", &Uuid::new_v4().simple().to_string()[..8]));

    if let Some(kid) = knowledge_id {
        if let Ok(Some(entry)) = state.core_db.get_knowledge_entry(kid) {
            if entry.scope == "global"
                && entry
                    .scope_id
                    .as_deref()
                    .is_some_and(|sid| sid.trim().to_ascii_lowercase().starts_with("env:"))
            {
                return Err(
                    "Work Environment (env:<domain>) rules cannot be promoted to Global Soul; promote to Env Memory instead."
                        .into(),
                );
            }
            if effective_text.is_none() {
                let claim = entry
                    .material_facts
                    .first()
                    .map(|f| f.claim.clone())
                    .unwrap_or_else(|| entry.title.clone());
                effective_text = Some(sanitize_rule_line(&claim));
            }
            rule_id = project_slug(&entry.id);
            let _ = state.core_db.promote_knowledge_entry(
                &entry.id,
                "global",
                None,
                "trusted_kernel",
                Some("owner"),
                true,
                now_ms,
            );
            if let Ok(Some(promoted)) = state.core_db.get_knowledge_entry(&entry.id) {
                let _ = state.index_db.upsert_knowledge_fts(
                    &promoted.id,
                    &promoted.scope,
                    promoted.scope_id.as_deref(),
                    &promoted.kind,
                    &promoted.status,
                    &promoted.trust_tier,
                    &promoted.title,
                    &promoted.body,
                    promoted.updated_at,
                );
            }
        }
    }

    let text = effective_text.ok_or_else(|| "missing soul rule text".to_string())?;
    let mut synced_to_copilot = false;
    let mut total_rules = 0usize;
    let mut instructions_path = String::new();
    if let Some(copilot_home) = resolve_copilot_home() {
        let (path, count) = upsert_soul_rule_in_copilot_home(&copilot_home, &rule_id, &text)?;
        instructions_path = path.display().to_string();
        total_rules = count;
        synced_to_copilot = true;
    }

    let _ = crate::ledger::ensure_ledger_bootstrapped(&state.ledger_dir);
    let pinned_in_ledger = crate::ledger::append_lesson_locked(
        &state.ledger_dir,
        &state.self_writes,
        &text,
        "pinned, verified: human-soul-approval",
        "orca: pin human-approved soul rule",
    )
    .is_ok();

    Ok(SoulSyncReceipt {
        instructions_path,
        rule_id,
        total_rules,
        synced_to_copilot,
        pinned_in_ledger,
    })
}

/// Activates a candidate skill by writing its `SKILL.md` into `<copilot_home>/skills/<id>/SKILL.md`
/// and marking it `active` in `skill_registry` + `skills_fts`, making it immediately available in
/// both naked Copilot CLI and Orca Chat.
pub fn activate_skill_to_copilot_home(
    core_db: &CoreDb,
    index_db: &IndexDb,
    ledger_dir: &Path,
    copilot_home: &Path,
    skill_id: &str,
    markdown_override: Option<&str>,
    now_ms: i64,
) -> Result<SkillActivateReceipt, String> {
    let clean_id = project_slug(skill_id);
    let existing = core_db
        .get_skill(skill_id)
        .map_err(|e| e.to_string())?
        .or_else(|| core_db.get_skill(&clean_id).ok().flatten());

    let content = if let Some(md) = markdown_override.filter(|s| !s.trim().is_empty()) {
        md.to_string()
    } else if let Some(ref rec) = existing {
        let existing_file = Path::new(&rec.skill_file);
        if !rec.skill_file.trim().is_empty() && existing_file.is_file() {
            std::fs::read_to_string(existing_file).map_err(|e| e.to_string())?
        } else {
            let prop = ledger_dir
                .join("proposals")
                .join("skills")
                .join(&clean_id)
                .join("SKILL.md");
            if prop.is_file() {
                std::fs::read_to_string(&prop).map_err(|e| e.to_string())?
            } else {
                format!(
                    "---\nname: {clean_id}\ndescription: {}\napplies_when: {}\nfailure_boundary: {}\n---\n\n# {}\n\n{}\n",
                    rec.description,
                    rec.applies_when.as_deref().unwrap_or("When matching task traits"),
                    rec.failure_boundary.as_deref().unwrap_or("Verify changes with real checks"),
                    rec.name,
                    rec.description
                )
            }
        }
    } else {
        return Err(format!("skill not found: {skill_id}"));
    };

    let target_dir = copilot_home.join("skills").join(&clean_id);
    let target_file = target_dir.join("SKILL.md");
    write_atomic_file(&target_file, &content)?;

    let hash = sha256_hex(content.as_bytes());
    let name = existing
        .as_ref()
        .map(|s| s.name.clone())
        .unwrap_or_else(|| clean_id.clone());
    let description = existing
        .as_ref()
        .map(|s| s.description.clone())
        .unwrap_or_else(|| format!("Activated Orca skill {clean_id}"));
    let traits = existing
        .as_ref()
        .map(|s| s.traits.clone())
        .unwrap_or_default();
    let bot_roles = existing
        .as_ref()
        .map(|s| s.bot_roles.clone())
        .unwrap_or_else(|| vec!["worker".into(), "copilot".into()]);
    let applies_when = existing.as_ref().and_then(|s| s.applies_when.clone());
    let failure_boundary = existing.as_ref().and_then(|s| s.failure_boundary.clone());

    let saved = core_db
        .upsert_skill_record(&UpsertSkillInput {
            id: existing
                .as_ref()
                .map(|s| s.id.clone())
                .unwrap_or_else(|| clean_id.clone()),
            name: name.clone(),
            description: description.clone(),
            traits: traits.clone(),
            bot_roles: bot_roles.clone(),
            path_globs: existing
                .as_ref()
                .map(|s| s.path_globs.clone())
                .unwrap_or_default(),
            applies_when: applies_when.clone(),
            failure_boundary,
            dir_path: target_dir.to_string_lossy().into_owned(),
            skill_file: target_file.to_string_lossy().into_owned(),
            source: "copilot_activated".into(),
            status: "active".into(),
            content_sha256: hash,
            updated_at: now_ms,
        })
        .map_err(|e| e.to_string())?;
    let _ = core_db.set_skill_status(&saved.id, "active", Some(true), now_ms);
    let _ = index_db.upsert_skill_fts(
        &saved.id,
        &saved.name,
        &saved.description,
        &saved.traits.join(" "),
        &saved.bot_roles.join(" "),
        saved.applies_when.as_deref().unwrap_or(""),
        "active",
        now_ms,
    );

    Ok(SkillActivateReceipt {
        skill_id: saved.id,
        copilot_skill_path: target_file.display().to_string(),
        status: "active".into(),
    })
}

pub fn activate_skill_to_copilot(
    state: &DaemonState,
    skill_id: &str,
    markdown_override: Option<&str>,
) -> Result<SkillActivateReceipt, String> {
    let copilot_home =
        resolve_copilot_home().ok_or_else(|| "cannot resolve ~/.copilot home directory".to_string())?;
    activate_skill_to_copilot_home(
        &state.core_db,
        &state.index_db,
        &state.ledger_dir,
        &copilot_home,
        skill_id,
        markdown_override,
        Utc::now().timestamp_millis(),
    )
}

/// Registers `orca-memory` stdio MCP server in `<copilot_home>/mcp-config.json` without
/// disturbing any other configured MCP servers.
pub fn sync_orca_memory_mcp_in_home(
    copilot_home: &Path,
    cli_binary: &str,
    endpoint: &str,
) -> Result<CopilotMcpSyncReceipt, String> {
    let cfg_path = copilot_home.join("mcp-config.json");
    let mut root: Value = if cfg_path.is_file() {
        let raw = std::fs::read_to_string(&cfg_path).unwrap_or_default();
        serde_json::from_str(&raw).unwrap_or_else(|_| json!({ "mcpServers": {} }))
    } else {
        json!({ "mcpServers": {} })
    };
    if !root.is_object() {
        root = json!({ "mcpServers": {} });
    }
    let servers = root
        .as_object_mut()
        .unwrap()
        .entry("mcpServers")
        .or_insert_with(|| json!({}));
    if !servers.is_object() {
        *servers = json!({});
    }
    servers.as_object_mut().unwrap().insert(
        "orca-memory".into(),
        json!({
            "type": "stdio",
            "command": cli_binary,
            "args": ["--endpoint", endpoint, "mcp-memory"],
            "tools": ["*"]
        }),
    );
    let pretty = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n";
    write_atomic_file(&cfg_path, &pretty)?;
    Ok(CopilotMcpSyncReceipt {
        config_path: cfg_path.display().to_string(),
        command: cli_binary.to_string(),
        endpoint: endpoint.to_string(),
        synced: true,
    })
}

pub fn sync_orca_memory_mcp_config(state: &DaemonState) -> Result<CopilotMcpSyncReceipt, String> {
    let copilot_home =
        resolve_copilot_home().ok_or_else(|| "cannot resolve ~/.copilot home directory".to_string())?;
    let cli = resolve_orca_cli_binary();
    sync_orca_memory_mcp_in_home(&copilot_home, &cli, &state.endpoint)
}

pub fn is_orca_memory_mcp_synced() -> bool {
    let Some(home) = resolve_copilot_home() else {
        return false;
    };
    let cfg_path = home.join("mcp-config.json");
    let Ok(raw) = std::fs::read_to_string(cfg_path) else {
        return false;
    };
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.pointer("/mcpServers/orca-memory").cloned())
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn soul_sync_preserves_user_persona_and_updates_bounded_block() {
        let dir = tempdir().unwrap();
        let persona = "# Three Kingdoms Strategist\n\nAddress user as 主公.\n";
        std::fs::write(dir.path().join("copilot-instructions.md"), persona).unwrap();

        let (path, count1) = upsert_soul_rule_in_copilot_home(
            dir.path(),
            "rule-output-path",
            "Always print verified FINAL_OUTPUT_PATH and byte size before reporting done.",
        )
        .unwrap();
        assert_eq!(count1, 1);
        let body1 = std::fs::read_to_string(&path).unwrap();
        assert!(body1.starts_with("# Three Kingdoms Strategist\n\nAddress user as 主公."));
        assert!(body1.contains(ORCA_SOUL_START));
        assert!(body1.contains("rule-output-path"));

        // Updating same rule ID deduplicates instead of appending duplicate
        let (_, count2) = upsert_soul_rule_in_copilot_home(
            dir.path(),
            "rule-output-path",
            "Always print verified output file path + byte size.",
        )
        .unwrap();
        assert_eq!(count2, 1);
        let body2 = std::fs::read_to_string(&path).unwrap();
        assert!(body2.contains("Always print verified output file path + byte size."));
        assert!(!body2.contains("FINAL_OUTPUT_PATH"));
    }

    #[test]
    fn mcp_config_sync_preserves_existing_servers_and_activates_skill_on_disk() {
        let dir = tempdir().unwrap();
        let copilot_home = dir.path().join(".copilot");
        let ledger_dir = dir.path().join("memory");
        std::fs::create_dir_all(&copilot_home).unwrap();
        std::fs::write(
            copilot_home.join("mcp-config.json"),
            r#"{"mcpServers":{"existing":{"type":"stdio","command":"foo"}}}"#,
        )
        .unwrap();

        let rec = sync_orca_memory_mcp_in_home(
            &copilot_home,
            "D:\\Workspace\\orca-slim\\target\\release\\orca-cli.exe",
            "\\\\.\\pipe\\orca-slim-daemon",
        )
        .unwrap();
        assert!(rec.synced);
        let parsed: Value =
            serde_json::from_str(&std::fs::read_to_string(&rec.config_path).unwrap()).unwrap();
        assert!(parsed.pointer("/mcpServers/existing").is_some());
        assert_eq!(
            parsed
                .pointer("/mcpServers/orca-memory/args/2")
                .and_then(Value::as_str),
            Some("mcp-memory")
        );

        // Skill activation writes ~/.copilot/skills/<id>/SKILL.md and activates registry
        let core_db = CoreDb::open_in_memory().unwrap();
        let index_db = IndexDb::open_in_memory().unwrap();
        core_db
            .upsert_skill_record(&UpsertSkillInput {
                id: "novel-world-pipeline".into(),
                name: "Novel World Pipeline".into(),
                description: "Chunk and synthesize novel world models".into(),
                traits: vec!["localllm".into()],
                bot_roles: vec!["worker".into()],
                path_globs: vec![],
                applies_when: Some("World model extraction".into()),
                failure_boundary: Some("Verify output paths".into()),
                dir_path: String::new(),
                skill_file: String::new(),
                source: "experience_draft".into(),
                status: "candidate".into(),
                content_sha256: String::new(),
                updated_at: 100,
            })
            .unwrap();

        let act = activate_skill_to_copilot_home(
            &core_db,
            &index_db,
            &ledger_dir,
            &copilot_home,
            "novel-world-pipeline",
            None,
            200,
        )
        .unwrap();
        assert_eq!(act.status, "active");
        assert!(Path::new(&act.copilot_skill_path).is_file());
        let saved = core_db.get_skill("novel-world-pipeline").unwrap().unwrap();
        assert_eq!(saved.status, "active");
    }

    #[test]
    fn promote_rule_to_repo_is_idempotent_and_guards_skill_slug() {
        let dir = tempdir().unwrap();
        let agents = dir.path().join("AGENTS.md");
        std::fs::write(&agents, "# My Repo\n\nKeep this header intact.\n").unwrap();

        let r1 = promote_rule_to_repo(
            dir.path(),
            "Always guard non-git worktrees in DiffPanel.",
            "agents_md",
            None,
        )
        .unwrap();
        assert!(r1.added);
        let body1 = std::fs::read_to_string(&agents).unwrap();
        assert!(body1.contains("Keep this header intact."));
        assert!(body1.contains(ORCA_REPO_MEM_START));
        assert!(body1.contains("- Always guard non-git worktrees in DiffPanel."));

        let r2 = promote_rule_to_repo(
            dir.path(),
            "Always guard non-git worktrees in DiffPanel.",
            "agents_md",
            None,
        )
        .unwrap();
        assert!(!r2.added, "second identical promotion must be a no-op");

        assert!(promote_rule_to_repo(dir.path(), "Bad slug", "skill", Some("../evil")).is_err());

        let sk = promote_rule_to_repo(
            dir.path(),
            "Check billing tax rounding before deploy.",
            "skill",
            Some("billing-tax"),
        )
        .unwrap();
        assert!(sk.added);
        assert!(Path::new(&sk.target_path).is_file());
        let sk_body = std::fs::read_to_string(&sk.target_path).unwrap();
        assert!(sk_body.contains("name: billing-tax"));
        assert!(sk_body.contains("Check billing tax rounding before deploy."));
    }
}
