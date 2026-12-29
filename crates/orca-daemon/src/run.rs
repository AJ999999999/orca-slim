use crate::store::KripkeState;
use anyhow::{anyhow, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Difficulty {
    Easy,
    Medium,
    Difficult,
}

impl Difficulty {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Easy => "easy",
            Self::Medium => "medium",
            Self::Difficult => "difficult",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "easy" => Self::Easy,
            "difficult" | "hard" | "high" => Self::Difficult,
            _ => Self::Medium,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ModelFamily {
    Anthropic,
    #[serde(rename = "openai")]
    OpenAi,
    Google,
    #[serde(rename = "deepseek")]
    DeepSeek,
    #[serde(rename = "minimax")]
    MiniMax,
    Kimi,
    Hunyuan,
    Local,
}

impl ModelFamily {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::Google => "google",
            Self::DeepSeek => "deepseek",
            Self::MiniMax => "minimax",
            Self::Kimi => "kimi",
            Self::Hunyuan => "hunyuan",
            Self::Local => "local",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "anthropic" | "claude" => Self::Anthropic,
            "openai" | "open_ai" | "gpt" | "codex" => Self::OpenAi,
            "google" | "gemini" => Self::Google,
            "deepseek" | "deep_seek" => Self::DeepSeek,
            "minimax" | "mini_max" => Self::MiniMax,
            "kimi" => Self::Kimi,
            "hunyuan" | "hy" => Self::Hunyuan,
            _ => Self::Local,
        }
    }
}

pub fn infer_model_family(model: &str) -> ModelFamily {
    match crate::store::infer_family_str(model) {
        "anthropic" => ModelFamily::Anthropic,
        "openai" => ModelFamily::OpenAi,
        "google" => ModelFamily::Google,
        "deepseek" => ModelFamily::DeepSeek,
        "minimax" => ModelFamily::MiniMax,
        "kimi" => ModelFamily::Kimi,
        "hunyuan" => ModelFamily::Hunyuan,
        _ => ModelFamily::Local,
    }
}

/// Extract `(major, minor, patch)` version tuple from any provider/Copilot model ID.
/// Examples:
/// - `gpt-6.1-sol` -> `(6, 1, 0)`
/// - `gpt-6.3` -> `(6, 3, 0)`
/// - `claude-sonnet-4.6` -> `(4, 6, 0)`
/// - `claude-opus-5` -> `(5, 0, 0)`
/// - `magpie/workbuddy-ai/deepseek-v4.1-flash` -> `(4, 1, 0)`
/// - `magpie/workbuddy-ai/hy4.1-flash` -> `(4, 1, 0)`
pub fn parse_semver_tuple(model_id: &str) -> (u32, u32, u32) {
    let slug = model_id.rsplit('/').next().unwrap_or(model_id).to_ascii_lowercase();
    let bytes = slug.as_bytes();
    let mut best = (0u32, 0u32, 0u32);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            // Skip digits immediately attached to a 4-digit year-like number or hex-like run.
            let mut nums = Vec::new();
            let mut cur = i;
            while cur < bytes.len() && nums.len() < 3 {
                let start = cur;
                while cur < bytes.len() && bytes[cur].is_ascii_digit() {
                    cur += 1;
                }
                if start == cur {
                    break;
                }
                if let Ok(n) = slug[start..cur].parse::<u32>() {
                    nums.push(n);
                }
                if cur + 1 < bytes.len() && bytes[cur] == b'.' && bytes[cur + 1].is_ascii_digit() {
                    cur += 1;
                } else {
                    break;
                }
            }
            if !nums.is_empty() && nums[0] < 100 {
                let cand = (
                    nums[0],
                    nums.get(1).copied().unwrap_or(0),
                    nums.get(2).copied().unwrap_or(0),
                );
                if cand > best {
                    best = cand;
                }
            }
            i = cur.max(i + 1);
            continue;
        }
        i += 1;
    }
    best
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveModelEntry {
    pub id: String,
    pub name: String,
    pub family: ModelFamily,
    pub version: (u32, u32, u32),
    pub is_auto: bool,
    pub is_paid: bool,
    pub is_regional: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedTierRoute {
    pub difficulty: Difficulty,
    pub executor_id: String,
    pub executor_name: String,
    pub executor_family: ModelFamily,
    pub reviewer_id: String,
    pub reviewer_name: String,
    pub reviewer_family: ModelFamily,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LiveModelCatalog {
    pub source: String,
    pub models: Vec<LiveModelEntry>,
    pub routes: BTreeMap<String, ResolvedTierRoute>,
    pub updated_at: String,
}

fn is_auto_model_id(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    lower == "auto" || lower.ends_with("/auto")
}

fn is_paid_model_id(id: &str) -> bool {
    id.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| t == "paid")
}

fn is_regional_model_id(id: &str) -> bool {
    id.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|t| matches!(t, "sg" | "eu" | "us" | "cn"))
}

fn is_fast_tier_model(entry: &LiveModelEntry) -> bool {
    let lower = entry.id.to_ascii_lowercase();
    lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| matches!(tok, "haiku" | "flash" | "mini" | "nano" | "fast"))
}

fn variant_bonus(entry: &LiveModelEntry) -> u8 {
    let lower = entry.id.to_ascii_lowercase();
    if lower.contains("sol") || lower.contains("codex") || lower.contains("pro") {
        2
    } else if lower.contains("opus") || lower.contains("sonnet") || lower.contains("minimax") {
        1
    } else {
        0
    }
}

fn pick_best<'a>(candidates: &[&'a LiveModelEntry]) -> Option<&'a LiveModelEntry> {
    candidates.iter().copied().max_by_key(|e| {
        (
            !e.is_paid,
            !e.is_regional,
            e.version,
            variant_bonus(e),
            std::cmp::Reverse(e.id.len()),
        )
    })
}

fn compact_display_name(entry: &LiveModelEntry) -> String {
    let base = entry.name.split('·').next().unwrap_or(&entry.name).trim();
    if !base.is_empty() && base.len() <= 32 {
        return base.to_string();
    }
    entry.id.rsplit('/').next().unwrap_or(&entry.id).to_string()
}

fn reviewer_preferences<'a>(cfg: &'a RoutingConfig, exec_family: ModelFamily) -> Vec<ModelFamily> {
    if let Some(list) = cfg.review_preferences.get(exec_family.as_str()) {
        if !list.is_empty() {
            return list
                .iter()
                .map(|s| ModelFamily::from_str_lossy(s))
                .filter(|f| *f != exec_family)
                .collect();
        }
    }
    let defaults: &[ModelFamily] = match exec_family {
        ModelFamily::Anthropic => &[ModelFamily::OpenAi, ModelFamily::Google, ModelFamily::DeepSeek, ModelFamily::MiniMax, ModelFamily::Kimi],
        ModelFamily::OpenAi => &[ModelFamily::Anthropic, ModelFamily::Google, ModelFamily::DeepSeek, ModelFamily::MiniMax, ModelFamily::Kimi],
        ModelFamily::Google => &[ModelFamily::Anthropic, ModelFamily::OpenAi, ModelFamily::DeepSeek, ModelFamily::MiniMax, ModelFamily::Kimi],
        ModelFamily::MiniMax => &[ModelFamily::DeepSeek, ModelFamily::Kimi, ModelFamily::OpenAi, ModelFamily::Anthropic, ModelFamily::Google],
        ModelFamily::DeepSeek => &[ModelFamily::MiniMax, ModelFamily::Kimi, ModelFamily::OpenAi, ModelFamily::Anthropic, ModelFamily::Google],
        ModelFamily::Kimi | ModelFamily::Hunyuan => &[ModelFamily::DeepSeek, ModelFamily::MiniMax, ModelFamily::OpenAi, ModelFamily::Anthropic, ModelFamily::Google],
        ModelFamily::Local => &[ModelFamily::OpenAi, ModelFamily::Anthropic, ModelFamily::DeepSeek, ModelFamily::MiniMax],
    };
    defaults.iter().copied().filter(|f| *f != exec_family).collect()
}

fn pick_selector_model<'a>(
    cfg: &RoutingConfig,
    concrete: &[&'a LiveModelEntry],
    selector: &str,
) -> Option<&'a LiveModelEntry> {
    let sel = selector.trim();
    if sel.is_empty() || sel.starts_with("auto") {
        return None;
    }
    if let Some((fam_s, sub)) = sel.split_once(':') {
        let fam = ModelFamily::from_str_lossy(fam_s);
        let sub_lower = sub.trim().to_ascii_lowercase();
        let filtered: Vec<&LiveModelEntry> = concrete
            .iter()
            .copied()
            .filter(|e| {
                e.family == fam
                    && (sub_lower.is_empty()
                        || sub_lower == "latest"
                        || e.id.to_ascii_lowercase().contains(&sub_lower))
            })
            .collect();
        return pick_best(&filtered);
    }
    if !cfg.auto_upgrade_latest {
        return concrete.iter().copied().find(|e| e.id == sel);
    }
    // Auto-upgrade pinned model ID to highest-version same-family model.
    let fam = infer_model_family(sel);
    let same_fam: Vec<&LiveModelEntry> = concrete.iter().copied().filter(|e| e.family == fam).collect();
    pick_best(&same_fam)
}

fn pick_tier_executor<'a>(
    cfg: &RoutingConfig,
    concrete: &[&'a LiveModelEntry],
    tier: Difficulty,
) -> Option<&'a LiveModelEntry> {
    if concrete.is_empty() {
        return None;
    }
    let selector = match tier {
        Difficulty::Easy => cfg.easy_model.trim(),
        Difficulty::Medium => cfg.medium_model.trim(),
        Difficulty::Difficult => cfg.difficult_model.trim(),
    };
    if let Some(hit) = pick_selector_model(cfg, concrete, selector) {
        return Some(hit);
    }

    // Dynamic Anthropic-first tier detection when Anthropic models exist in the live catalog.
    let anthropic: Vec<&LiveModelEntry> = concrete
        .iter()
        .copied()
        .filter(|e| e.family == ModelFamily::Anthropic)
        .collect();
    if !anthropic.is_empty() {
        let keyword = match tier {
            Difficulty::Easy => "haiku",
            Difficulty::Medium => "sonnet",
            Difficulty::Difficult => "opus",
        };
        let tier_hits: Vec<&LiveModelEntry> = anthropic
            .iter()
            .copied()
            .filter(|e| e.id.to_ascii_lowercase().contains(keyword))
            .collect();
        if let Some(best) = pick_best(&tier_hits) {
            return Some(best);
        }
        if let Some(best) = pick_best(&anthropic) {
            return Some(best);
        }
    }

    // Generic fallback for any live catalog (e.g. Magpie/WorkBuddy/OpenAI/Gemini).
    match tier {
        Difficulty::Easy => {
            let fast: Vec<&LiveModelEntry> = concrete.iter().copied().filter(|e| is_fast_tier_model(e)).collect();
            pick_best(&fast).or_else(|| pick_best(concrete))
        }
        Difficulty::Medium => {
            let balanced: Vec<&LiveModelEntry> = concrete.iter().copied().filter(|e| !is_fast_tier_model(e)).collect();
            pick_best(&balanced).or_else(|| pick_best(concrete))
        }
        Difficulty::Difficult => {
            let flagship: Vec<&LiveModelEntry> = concrete.iter().copied().filter(|e| !is_fast_tier_model(e)).collect();
            pick_best(&flagship).or_else(|| pick_best(concrete))
        }
    }
}

/// Build a live, version-aware catalog and Easy/Medium/Difficult orthogonal route table
/// directly from Copilot's advertised model list.
pub fn resolve_live_catalog(
    cfg: &RoutingConfig,
    raw_models: &[(String, String)],
    source: &str,
) -> LiveModelCatalog {
    let models: Vec<LiveModelEntry> = raw_models
        .iter()
        .map(|(id, name)| LiveModelEntry {
            id: id.clone(),
            name: if name.trim().is_empty() { id.clone() } else { name.clone() },
            family: infer_model_family(id),
            version: parse_semver_tuple(id),
            is_auto: is_auto_model_id(id),
            is_paid: is_paid_model_id(id),
            is_regional: is_regional_model_id(id),
        })
        .collect();
    let concrete: Vec<&LiveModelEntry> = models.iter().filter(|m| !m.is_auto).collect();
    let mut routes = BTreeMap::new();

    for tier in [Difficulty::Easy, Difficulty::Medium, Difficulty::Difficult] {
        let Some(exec) = pick_tier_executor(cfg, &concrete, tier) else {
            continue;
        };
        let rev_selector = match tier {
            Difficulty::Easy => cfg.easy_reviewer.as_str(),
            Difficulty::Medium => cfg.medium_reviewer.as_str(),
            Difficulty::Difficult => cfg.difficult_reviewer.as_str(),
        };
        let mut reviewer: Option<&LiveModelEntry> =
            pick_selector_model(cfg, &concrete, rev_selector).filter(|cand| cand.id != exec.id);
        if reviewer.is_none() {
            let prefs = reviewer_preferences(cfg, exec.family);
            for fam in prefs {
                let pool: Vec<&LiveModelEntry> = concrete.iter().copied().filter(|e| e.family == fam).collect();
                if let Some(best) = pick_best(&pool) {
                    reviewer = Some(best);
                    break;
                }
            }
        }
        if reviewer.is_none() {
            let other: Vec<&LiveModelEntry> = concrete
                .iter()
                .copied()
                .filter(|e| e.family != exec.family && e.id != exec.id)
                .collect();
            reviewer = pick_best(&other);
        }
        let rev = reviewer.unwrap_or(exec);
        routes.insert(
            tier.as_str().to_string(),
            ResolvedTierRoute {
                difficulty: tier,
                executor_id: exec.id.clone(),
                executor_name: compact_display_name(exec),
                executor_family: exec.family,
                reviewer_id: rev.id.clone(),
                reviewer_name: compact_display_name(rev),
                reviewer_family: rev.family,
            },
        );
    }

    LiveModelCatalog {
        source: source.to_string(),
        models,
        routes,
        updated_at: Utc::now().to_rfc3339(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutingConfig {
    pub easy_model: String,
    pub medium_model: String,
    pub difficult_model: String,
    pub easy_reviewer: String,
    pub medium_reviewer: String,
    pub difficult_reviewer: String,
    pub auto_upgrade_latest: bool,
    pub review_preferences: BTreeMap<String, Vec<String>>,
    pub reviewer_for_anthropic: String,
    pub reviewer_for_anthropic_difficult: String,
    pub reviewer_for_openai: String,
    pub reviewer_for_openai_difficult: String,
    pub reviewer_for_google: String,
    pub max_concurrent_worktrees: usize,
    pub clerk_concurrency: usize,
    pub sleep_hour_local: u32,
}

impl Default for RoutingConfig {
    fn default() -> Self {
        Self {
            easy_model: "auto:easy".into(),
            medium_model: "auto:medium".into(),
            difficult_model: "auto:difficult".into(),
            easy_reviewer: "auto".into(),
            medium_reviewer: "auto".into(),
            difficult_reviewer: "auto".into(),
            auto_upgrade_latest: true,
            review_preferences: BTreeMap::new(),
            reviewer_for_anthropic: "gpt-6.1-sol".into(),
            reviewer_for_anthropic_difficult: "gpt-6.1-sol".into(),
            reviewer_for_openai: "claude-sonnet-4.5".into(),
            reviewer_for_openai_difficult: "claude-opus-4.5".into(),
            reviewer_for_google: "claude-sonnet-4.5".into(),
            max_concurrent_worktrees: 4,
            clerk_concurrency: 2,
            sleep_hour_local: 23,
        }
    }
}

impl RoutingConfig {
    /// Load lightweight key=value TOML settings from `orca-daemon.toml` without extra dependencies.
    pub fn load_from_path(path: &Path) -> Self {
        let mut cfg = Self::default();
        let Ok(raw) = fs::read_to_string(path) else {
            return cfg;
        };
        let mut section = String::new();
        for line in raw.lines() {
            let trimmed = line.split('#').next().unwrap_or("").trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                section = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
                continue;
            }
            let Some((k, v)) = trimmed.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim().trim_matches('"').trim_matches('\'');
            match (section.as_str(), key) {
                ("routing", "easy") => cfg.easy_model = val.to_string(),
                ("routing", "medium") => cfg.medium_model = val.to_string(),
                ("routing", "difficult") => cfg.difficult_model = val.to_string(),
                ("routing", "easy_reviewer") => cfg.easy_reviewer = val.to_string(),
                ("routing", "medium_reviewer") => cfg.medium_reviewer = val.to_string(),
                ("routing", "difficult_reviewer") => cfg.difficult_reviewer = val.to_string(),
                ("routing", "auto_upgrade_latest") => {
                    cfg.auto_upgrade_latest = val.eq_ignore_ascii_case("true");
                }
                ("orthogonal_review", fam_key) => {
                    if val.contains(',') {
                        let list = val
                            .split(',')
                            .map(|s| s.trim().to_ascii_lowercase())
                            .filter(|s| !s.is_empty())
                            .collect();
                        cfg.review_preferences.insert(fam_key.to_ascii_lowercase(), list);
                    } else {
                        match fam_key {
                            "anthropic" => cfg.reviewer_for_anthropic = val.to_string(),
                            "anthropic_difficult" => cfg.reviewer_for_anthropic_difficult = val.to_string(),
                            "openai" => cfg.reviewer_for_openai = val.to_string(),
                            "openai_difficult" => cfg.reviewer_for_openai_difficult = val.to_string(),
                            "google" => cfg.reviewer_for_google = val.to_string(),
                            _ => {
                                cfg.review_preferences
                                    .insert(fam_key.to_ascii_lowercase(), vec![val.to_ascii_lowercase()]);
                            }
                        }
                    }
                }
                ("scheduler", "max_concurrent_worktrees") => {
                    if let Ok(n) = val.parse::<usize>() {
                        cfg.max_concurrent_worktrees = n.clamp(1, 16);
                    }
                }
                ("scheduler", "clerk_concurrency") => {
                    if let Ok(n) = val.parse::<usize>() {
                        cfg.clerk_concurrency = n.clamp(1, 2);
                    }
                }
                ("scheduler", "sleep_hour_local") => {
                    if let Ok(n) = val.parse::<u32>() {
                        cfg.sleep_hour_local = n.min(23);
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    /// Writes `[routing]` and `[orthogonal_review]` sections atomically while preserving
    /// leading comments and all other sections (e.g. `[scheduler]`, `[paths]`).
    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        let existing = fs::read_to_string(path).unwrap_or_default();
        let mut header_lines: Vec<String> = Vec::new();
        let mut preserved_sections: Vec<String> = Vec::new();
        let mut saw_any_section = false;
        let mut skip_current = false;

        for line in existing.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                saw_any_section = true;
                let sec = trimmed[1..trimmed.len() - 1].trim().to_ascii_lowercase();
                skip_current = sec == "routing" || sec == "orthogonal_review";
                if !skip_current {
                    preserved_sections.push(line.to_string());
                }
                continue;
            }
            if !saw_any_section {
                header_lines.push(line.to_string());
            } else if !skip_current {
                preserved_sections.push(line.to_string());
            }
        }

        let mut out = String::new();
        let header = header_lines.join("\n").trim_end().to_string();
        if !header.is_empty() {
            out.push_str(&header);
            out.push_str("\n\n");
        }
        out.push_str("[routing]\n");
        out.push_str(&format!("easy = \"{}\"\n", self.easy_model.trim()));
        out.push_str(&format!("medium = \"{}\"\n", self.medium_model.trim()));
        out.push_str(&format!("difficult = \"{}\"\n", self.difficult_model.trim()));
        out.push_str(&format!("easy_reviewer = \"{}\"\n", self.easy_reviewer.trim()));
        out.push_str(&format!("medium_reviewer = \"{}\"\n", self.medium_reviewer.trim()));
        out.push_str(&format!("difficult_reviewer = \"{}\"\n", self.difficult_reviewer.trim()));
        out.push_str(&format!("auto_upgrade_latest = {}\n", self.auto_upgrade_latest));

        out.push_str("\n[orthogonal_review]\n");
        let default_order = [
            ("anthropic", "openai,google,deepseek,minimax,kimi"),
            ("openai", "anthropic,google,deepseek,minimax,kimi"),
            ("google", "anthropic,openai,deepseek,minimax,kimi"),
            ("deepseek", "minimax,kimi,openai,anthropic,google"),
            ("minimax", "deepseek,kimi,openai,anthropic,google"),
            ("kimi", "deepseek,minimax,openai,anthropic,google"),
            ("hunyuan", "deepseek,minimax,openai,anthropic,google"),
            ("local", "openai,anthropic,deepseek,minimax"),
        ];
        let mut emitted = std::collections::HashSet::new();
        for (fam, fallback) in default_order {
            let val = self
                .review_preferences
                .get(fam)
                .filter(|v| !v.is_empty())
                .map(|v| v.join(","))
                .unwrap_or_else(|| fallback.to_string());
            out.push_str(&format!("{fam} = \"{val}\"\n"));
            emitted.insert(fam.to_string());
        }
        for (fam, list) in &self.review_preferences {
            if !emitted.contains(fam) && !list.is_empty() {
                out.push_str(&format!("{fam} = \"{}\"\n", list.join(",")));
            }
        }

        let tail = preserved_sections.join("\n").trim().to_string();
        if !tail.is_empty() {
            out.push('\n');
            out.push_str(&tail);
            out.push('\n');
        }

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, out)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

pub fn classify_difficulty(task_desc: &str, estimated_files: usize) -> Difficulty {
    let lower = task_desc.to_ascii_lowercase();
    let high_risk = [
        "schema",
        "migration",
        "auth",
        "security",
        "concurrency",
        "state machine",
        "architecture",
        "cross-service",
        "payment",
        "deadlock",
    ];
    if high_risk.iter().any(|kw| lower.contains(kw)) || estimated_files >= 6 {
        return Difficulty::Difficult;
    }
    if estimated_files <= 1
        && !lower.contains("refactor")
        && !lower.contains("multi-file")
    {
        return Difficulty::Easy;
    }
    Difficulty::Medium
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelRoute {
    pub difficulty: Difficulty,
    pub executor_model: String,
    pub executor_family: ModelFamily,
    pub reviewer_model: String,
    pub reviewer_family: ModelFamily,
}

pub fn resolve_execution_model(
    cfg: &RoutingConfig,
    explicit_difficulty: Option<Difficulty>,
    explicit_model_override: Option<&str>,
    task_desc: &str,
    estimated_files: usize,
) -> ModelRoute {
    let difficulty = explicit_difficulty.unwrap_or_else(|| classify_difficulty(task_desc, estimated_files));
    let executor_model = if let Some(ov) = explicit_model_override.filter(|s| !s.trim().is_empty()) {
        ov.trim().to_string()
    } else {
        match difficulty {
            Difficulty::Easy => {
                if cfg.easy_model.starts_with("auto") { "claude-haiku-4.5".into() } else { cfg.easy_model.clone() }
            }
            Difficulty::Medium => {
                if cfg.medium_model.starts_with("auto") { "claude-sonnet-4.5".into() } else { cfg.medium_model.clone() }
            }
            Difficulty::Difficult => {
                if cfg.difficult_model.starts_with("auto") { "claude-opus-4.5".into() } else { cfg.difficult_model.clone() }
            }
        }
    };
    let executor_family = infer_model_family(&executor_model);
    let (reviewer_model, reviewer_family) = select_orthogonal_reviewer(cfg, executor_family, difficulty);
    ModelRoute {
        difficulty,
        executor_model,
        executor_family,
        reviewer_model,
        reviewer_family,
    }
}

/// Strictly enforce `reviewer_family != executor_family` (Condorcet decorrelation).
pub fn select_orthogonal_reviewer(
    cfg: &RoutingConfig,
    executor_family: ModelFamily,
    difficulty: Difficulty,
) -> (String, ModelFamily) {
    let model = match (executor_family, difficulty) {
        (ModelFamily::Anthropic, Difficulty::Difficult) => cfg.reviewer_for_anthropic_difficult.clone(),
        (ModelFamily::Anthropic, _) => cfg.reviewer_for_anthropic.clone(),
        (ModelFamily::OpenAi, Difficulty::Difficult) => cfg.reviewer_for_openai_difficult.clone(),
        (ModelFamily::OpenAi, _) => cfg.reviewer_for_openai.clone(),
        (ModelFamily::Google, _) => cfg.reviewer_for_google.clone(),
        (ModelFamily::DeepSeek, _) => "minimax-m4".into(),
        (ModelFamily::MiniMax | ModelFamily::Kimi | ModelFamily::Hunyuan, _) => "deepseek-v4.1-flash".into(),
        (ModelFamily::Local, _) => cfg.reviewer_for_openai.clone(),
    };
    let mut rev_family = infer_model_family(&model);
    if rev_family == executor_family {
        let fallback = if executor_family == ModelFamily::Anthropic {
            "gpt-6.1-sol"
        } else {
            "claude-sonnet-4.5"
        };
        rev_family = infer_model_family(fallback);
        return (fallback.to_string(), rev_family);
    }
    (model, rev_family)
}

/// Zero-history, read-only `/critic` prompt containing only task goal, diff, receipt, and rules ref.
pub fn build_critic_prompt(
    task_goal: &str,
    git_diff: &str,
    verify_receipt_json: &str,
    unchecked_paths: &[String],
) -> String {
    format!(
        "ROLE: Independent cross-family Critic (ORCA_BOT_ROLE=critic, zero history, read-only).\n\
         RULES: Apply copilot-instructions.md. Do NOT rewrite code or assume unverified premises.\n\
         TASK GOAL:\n{task_goal}\n\n\
         GIT DIFF:\n{git_diff}\n\n\
         VERIFICATION RECEIPT:\n{verify_receipt_json}\n\
         UNCHECKED PATHS: {unchecked}\n\n\
         OUTPUT STRICT JSON: {{\"verdict\":\"holds|doubtful|wrong\",\"defects\":[{{\"file\":\"...\",\"line\":0,\"reason\":\"...\"}}],\"missed_by_primary\":false}}",
        unchecked = if unchecked_paths.is_empty() {
            "none".to_string()
        } else {
            unchecked_paths.join(", ")
        }
    )
}

// ---------------------------------------------------------------------------
// Two-Tier Milestone Compressor (0-LLM deterministic state machine)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RawToolEvent {
    ReadExplore {
        tool: String,
        target: String,
        duration_ms: u64,
    },
    FileEdit {
        path: String,
        lines_added: usize,
        lines_removed: usize,
    },
    VerifyCommand {
        command: String,
        passed: bool,
        fails_on_base_verified: bool,
    },
    CommandFailure {
        command: String,
        error_summary: String,
    },
    GuardIntercept {
        rule: String,
        reason: String,
    },
    StageComplete {
        stage: String,
        summary: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MilestoneEntry {
    ExploreBurst {
        count: usize,
        unique_files: usize,
        duration_ms: u64,
    },
    EditSummary {
        files_changed: usize,
        lines_added: usize,
        lines_removed: usize,
        paths: Vec<String>,
    },
    VerifyCycle {
        command: String,
        attempts: usize,
        final_status: String,
        fails_on_base_verified: bool,
    },
    Failure {
        command: String,
        error_summary: String,
    },
    GuardEvent {
        rule: String,
        reason: String,
    },
    Stage {
        stage: String,
        summary: String,
    },
}

pub struct MilestoneCompressor {
    milestones: Vec<MilestoneEntry>,
    explore_count: usize,
    explore_files: BTreeSet<String>,
    explore_ms: u64,
    edit_paths: BTreeSet<String>,
    edit_added: usize,
    edit_removed: usize,
    verify_cycles: BTreeMap<String, (usize, bool, bool)>,
}

impl Default for MilestoneCompressor {
    fn default() -> Self {
        Self::new()
    }
}

impl MilestoneCompressor {
    pub fn new() -> Self {
        Self {
            milestones: Vec::new(),
            explore_count: 0,
            explore_files: BTreeSet::new(),
            explore_ms: 0,
            edit_paths: BTreeSet::new(),
            edit_added: 0,
            edit_removed: 0,
            verify_cycles: BTreeMap::new(),
        }
    }

    fn flush_explore(&mut self) {
        if self.explore_count > 0 {
            self.milestones.push(MilestoneEntry::ExploreBurst {
                count: self.explore_count,
                unique_files: self.explore_files.len(),
                duration_ms: self.explore_ms,
            });
            self.explore_count = 0;
            self.explore_files.clear();
            self.explore_ms = 0;
        }
    }

    fn flush_edits(&mut self) {
        if !self.edit_paths.is_empty() {
            self.milestones.push(MilestoneEntry::EditSummary {
                files_changed: self.edit_paths.len(),
                lines_added: self.edit_added,
                lines_removed: self.edit_removed,
                paths: self.edit_paths.iter().cloned().collect(),
            });
            self.edit_paths.clear();
            self.edit_added = 0;
            self.edit_removed = 0;
        }
    }

    pub fn push(&mut self, event: RawToolEvent) {
        match event {
            RawToolEvent::ReadExplore { target, duration_ms, .. } => {
                self.explore_count += 1;
                self.explore_files.insert(target);
                self.explore_ms += duration_ms;
            }
            RawToolEvent::FileEdit {
                path,
                lines_added,
                lines_removed,
            } => {
                self.flush_explore();
                self.edit_paths.insert(path);
                self.edit_added += lines_added;
                self.edit_removed += lines_removed;
            }
            RawToolEvent::VerifyCommand {
                command,
                passed,
                fails_on_base_verified,
            } => {
                self.flush_explore();
                self.flush_edits();
                let entry = self.verify_cycles.entry(command).or_insert((0, false, false));
                entry.0 += 1;
                entry.1 = passed;
                entry.2 |= fails_on_base_verified;
            }
            RawToolEvent::CommandFailure {
                command,
                error_summary,
            } => {
                self.flush_explore();
                self.flush_edits();
                self.milestones.push(MilestoneEntry::Failure {
                    command,
                    error_summary,
                });
            }
            RawToolEvent::GuardIntercept { rule, reason } => {
                self.flush_explore();
                self.flush_edits();
                self.milestones.push(MilestoneEntry::GuardEvent { rule, reason });
            }
            RawToolEvent::StageComplete { stage, summary } => {
                self.flush_explore();
                self.flush_edits();
                self.milestones.push(MilestoneEntry::Stage { stage, summary });
            }
        }
    }

    pub fn finalize(mut self) -> Vec<MilestoneEntry> {
        self.flush_explore();
        self.flush_edits();
        for (cmd, (attempts, passed, fob)) in self.verify_cycles {
            self.milestones.push(MilestoneEntry::VerifyCycle {
                command: cmd,
                attempts,
                final_status: if passed { "ok".into() } else { "fail".into() },
                fails_on_base_verified: fob,
            });
        }
        self.milestones
    }

    pub fn to_compressed_cards(self) -> Vec<crate::store::CompressedMilestone> {
        self.finalize()
            .into_iter()
            .map(|m| match m {
                MilestoneEntry::ExploreBurst {
                    count,
                    unique_files,
                    ..
                } => crate::store::CompressedMilestone {
                    phase: "explore".into(),
                    label: format!("Explored {count} read call(s) across {unique_files} file(s)"),
                    raw_tool_count: count,
                    status: "ok".into(),
                },
                MilestoneEntry::EditSummary {
                    files_changed,
                    lines_added,
                    lines_removed,
                    ..
                } => crate::store::CompressedMilestone {
                    phase: "edit".into(),
                    label: format!("Edited {files_changed} file(s) (+{lines_added} / -{lines_removed})"),
                    raw_tool_count: files_changed,
                    status: "ok".into(),
                },
                MilestoneEntry::VerifyCycle {
                    command,
                    attempts,
                    final_status,
                    fails_on_base_verified,
                } => crate::store::CompressedMilestone {
                    phase: "verify".into(),
                    label: format!(
                        "{command} ({attempts}x){}",
                        if fails_on_base_verified { " [fails-on-base ok]" } else { "" }
                    ),
                    raw_tool_count: attempts,
                    status: final_status,
                },
                MilestoneEntry::Failure {
                    command,
                    error_summary,
                } => crate::store::CompressedMilestone {
                    phase: "error".into(),
                    label: format!("{command}: {error_summary}"),
                    raw_tool_count: 1,
                    status: "error".into(),
                },
                MilestoneEntry::GuardEvent { rule, reason } => crate::store::CompressedMilestone {
                    phase: "guard".into(),
                    label: format!("Guard [{rule}]: {reason}"),
                    raw_tool_count: 1,
                    status: "blocked".into(),
                },
                MilestoneEntry::Stage { stage, summary } => crate::store::CompressedMilestone {
                    phase: "stage".into(),
                    label: format!("{stage}: {summary}"),
                    raw_tool_count: 1,
                    status: "ok".into(),
                },
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Declarative Bot Registry (bots/{bot_id}/bot.toml + SOUL.md + MEMORY.md)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BotManifest {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub color: String,
    pub enabled: bool,
    pub trigger: String,
    pub mailbox_folder: String,
    pub default_difficulty: String,
    pub model_override: Option<String>,
    pub permission: String,
    pub allowed_skills: Vec<String>,
    pub allowed_mcps: Vec<String>,
    pub soul_md: String,
    pub memory_md: String,
}

impl BotManifest {
    pub fn permission_tier(&self) -> crate::gate::BotPermissionTier {
        crate::gate::BotPermissionTier::from_str_lossy(&self.permission)
    }

    pub fn to_toml(&self) -> String {
        let skills = self
            .allowed_skills
            .iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let mcps = self
            .allowed_mcps
            .iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let mut out = format!(
            "id = \"{}\"\nname = \"{}\"\nicon = \"{}\"\ncolor = \"{}\"\nenabled = {}\ntrigger = \"{}\"\nmailbox_folder = \"{}\"\ndefault_difficulty = \"{}\"\npermission = \"{}\"\nallowed_skills = [{}]\nallowed_mcps = [{}]\n",
            self.id,
            self.name,
            self.icon,
            self.color,
            self.enabled,
            self.trigger,
            self.mailbox_folder,
            self.default_difficulty,
            self.permission,
            skills,
            mcps
        );
        if let Some(ref ov) = self.model_override {
            out.push_str(&format!("model_override = \"{ov}\"\n"));
        }
        out
    }
}

pub struct BotRegistry {
    bots_dir: PathBuf,
    bots: BTreeMap<String, BotManifest>,
}

impl BotRegistry {
    pub fn load_from_dir(bots_dir: &Path) -> Self {
        let mut bots = BTreeMap::new();
        if let Ok(entries) = fs::read_dir(bots_dir) {
            for ent in entries.flatten() {
                let dir = ent.path();
                if !dir.is_dir() {
                    continue;
                }
                let toml_path = dir.join("bot.toml");
                if !toml_path.is_file() {
                    continue;
                }
                if let Ok(manifest) = parse_bot_dir(&dir) {
                    bots.insert(manifest.id.clone(), manifest);
                }
            }
        }
        Self {
            bots_dir: bots_dir.to_path_buf(),
            bots,
        }
    }

    pub fn list(&self) -> Vec<BotManifest> {
        self.bots.values().cloned().collect()
    }

    pub fn get(&self, bot_id: &str) -> Option<&BotManifest> {
        self.bots.get(bot_id)
    }

    /// Returns false when bot does not exist or is switched OFF (0 invocations guaranteed).
    pub fn should_dispatch(&self, bot_id: &str) -> bool {
        self.bots.get(bot_id).map(|b| b.enabled).unwrap_or(false)
    }

    pub fn set_enabled(&mut self, bot_id: &str, enabled: bool) -> Result<BotManifest> {
        let bot = self
            .bots
            .get_mut(bot_id)
            .ok_or_else(|| anyhow!("unknown bot '{bot_id}'"))?;
        bot.enabled = enabled;
        let dir = self.bots_dir.join(bot_id);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("bot.toml"), bot.to_toml())?;
        Ok(bot.clone())
    }

    pub fn save_bot(&mut self, manifest: BotManifest) -> Result<BotManifest> {
        if manifest.soul_md.lines().count() > 60 {
            return Err(anyhow!("SOUL.md exceeds 60-line budget"));
        }
        if manifest.memory_md.lines().count() > 60 {
            return Err(anyhow!("MEMORY.md exceeds 60-line budget"));
        }
        let dir = self.bots_dir.join(&manifest.id);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("bot.toml"), manifest.to_toml())?;
        fs::write(dir.join("SOUL.md"), &manifest.soul_md)?;
        fs::write(dir.join("MEMORY.md"), &manifest.memory_md)?;
        self.bots.insert(manifest.id.clone(), manifest.clone());
        Ok(manifest)
    }
}

fn parse_toml_string_array(raw: &str) -> Vec<String> {
    let trimmed = raw.trim().trim_start_matches('[').trim_end_matches(']');
    if trimmed.trim().is_empty() {
        return Vec::new();
    }
    trimmed
        .split(',')
        .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn parse_bot_dir(dir: &Path) -> Result<BotManifest> {
    let id_fallback = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("custom")
        .to_string();
    let raw = fs::read_to_string(dir.join("bot.toml"))?;
    let mut id = id_fallback.clone();
    let mut name = id_fallback.clone();
    let mut icon = "bot".to_string();
    let mut color = "blue".to_string();
    let mut enabled = true;
    let mut trigger = "chat".to_string();
    let mut mailbox_folder = "inbox".to_string();
    let mut default_difficulty = "medium".to_string();
    let mut model_override = None;
    let mut permission = "read-only".to_string();
    let mut allowed_skills = Vec::new();
    let mut allowed_mcps = Vec::new();

    for line in raw.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        let unq = val.trim_matches('"').trim_matches('\'');
        match key {
            "id" => id = unq.to_string(),
            "name" => name = unq.to_string(),
            "icon" => icon = unq.to_string(),
            "color" => color = unq.to_string(),
            "enabled" => enabled = unq.eq_ignore_ascii_case("true"),
            "trigger" => trigger = unq.to_string(),
            "mailbox_folder" => mailbox_folder = unq.to_string(),
            "default_difficulty" => default_difficulty = unq.to_string(),
            "model_override" => {
                if !unq.is_empty() {
                    model_override = Some(unq.to_string());
                }
            }
            "permission" => permission = unq.to_string(),
            "allowed_skills" => allowed_skills = parse_toml_string_array(val),
            "allowed_mcps" => allowed_mcps = parse_toml_string_array(val),
            _ => {}
        }
    }
    let soul_md = fs::read_to_string(dir.join("SOUL.md")).unwrap_or_default();
    let memory_md = fs::read_to_string(dir.join("MEMORY.md")).unwrap_or_default();
    Ok(BotManifest {
        id,
        name,
        icon,
        color,
        enabled,
        trigger,
        mailbox_folder,
        default_difficulty,
        model_override,
        permission,
        allowed_skills,
        allowed_mcps,
        soul_md,
        memory_md,
    })
}

// ---------------------------------------------------------------------------
// DAG Dependency Scheduler (Critical Path, Early Unlock, Localized Circuit Breaker)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DagNodeStatus {
    Pending,
    Ready,
    Running,
    Sealed,
    Paused,
    Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DagNode {
    pub id: String,
    pub label: String,
    pub depends_on: Vec<String>,
    pub est_minutes: u32,
    pub model: String,
    pub role: String,
    pub is_critical_path: bool,
    pub status: DagNodeStatus,
    pub kripke: KripkeState,
    pub consecutive_failures: u32,
    pub latest_milestone: String,
    pub steering_notes: Vec<String>,
}

pub struct DagScheduler {
    pub max_concurrent: usize,
    pub nodes: BTreeMap<String, DagNode>,
}

impl DagScheduler {
    pub fn new(max_concurrent: usize, initial_nodes: Vec<DagNode>) -> Result<Self> {
        let mut nodes = BTreeMap::new();
        for n in initial_nodes {
            nodes.insert(n.id.clone(), n);
        }
        let mut sched = Self {
            max_concurrent: max_concurrent.max(1),
            nodes,
        };
        sched.recompute_critical_path()?;
        sched.refresh_ready();
        Ok(sched)
    }

    pub fn recompute_critical_path(&mut self) -> Result<Vec<String>> {
        let mut indegree: HashMap<String, usize> = HashMap::new();
        let mut children: HashMap<String, Vec<String>> = HashMap::new();
        for (id, node) in &self.nodes {
            indegree.entry(id.clone()).or_insert(0);
            for dep in &node.depends_on {
                if !self.nodes.contains_key(dep) {
                    return Err(anyhow!("DAG node '{id}' depends on missing node '{dep}'"));
                }
                *indegree.entry(id.clone()).or_insert(0) += 1;
                children.entry(dep.clone()).or_default().push(id.clone());
            }
        }
        let mut queue: VecDeque<String> = indegree
            .iter()
            .filter(|(_, d)| **d == 0)
            .map(|(id, _)| id.clone())
            .collect();
        let mut topo = Vec::new();
        while let Some(u) = queue.pop_front() {
            topo.push(u.clone());
            if let Some(ch) = children.get(&u) {
                for v in ch {
                    let d = indegree.get_mut(v).unwrap();
                    *d -= 1;
                    if *d == 0 {
                        queue.push_back(v.clone());
                    }
                }
            }
        }
        if topo.len() != self.nodes.len() {
            return Err(anyhow!("DAG contains a cycle"));
        }

        let mut dist: HashMap<String, u32> = HashMap::new();
        let mut prev: HashMap<String, Option<String>> = HashMap::new();
        for id in &topo {
            let node = &self.nodes[id];
            let mut best = 0u32;
            let mut best_p = None;
            for dep in &node.depends_on {
                let cand = dist[dep];
                if cand > best {
                    best = cand;
                    best_p = Some(dep.clone());
                }
            }
            dist.insert(id.clone(), best + node.est_minutes.max(1));
            prev.insert(id.clone(), best_p);
        }

        let mut end = dist
            .iter()
            .max_by_key(|(_, d)| **d)
            .map(|(id, _)| id.clone());
        let mut critical = BTreeSet::new();
        while let Some(cur) = end {
            critical.insert(cur.clone());
            end = prev.get(&cur).and_then(|p| p.clone());
        }
        for (id, node) in &mut self.nodes {
            node.is_critical_path = critical.contains(id);
        }
        Ok(critical.into_iter().collect())
    }

    pub fn refresh_ready(&mut self) -> Vec<String> {
        let running = self
            .nodes
            .values()
            .filter(|n| n.status == DagNodeStatus::Running)
            .count();
        let mut available_slots = self.max_concurrent.saturating_sub(running);
        let sealed_ok: BTreeSet<String> = self
            .nodes
            .values()
            .filter(|n| n.status == DagNodeStatus::Sealed && n.kripke == KripkeState::True)
            .map(|n| n.id.clone())
            .collect();
        let mut newly_ready = Vec::new();
        for node in self.nodes.values_mut() {
            if matches!(node.status, DagNodeStatus::Pending | DagNodeStatus::Ready)
                && node.depends_on.iter().all(|d| sealed_ok.contains(d))
            {
                if node.status == DagNodeStatus::Pending {
                    node.status = DagNodeStatus::Ready;
                }
                if available_slots > 0 {
                    newly_ready.push(node.id.clone());
                    available_slots -= 1;
                }
            }
        }
        newly_ready
    }

    pub fn mark_sealed_true(&mut self, id: &str) -> Result<Vec<String>> {
        let node = self
            .nodes
            .get_mut(id)
            .ok_or_else(|| anyhow!("DAG node '{id}' not found"))?;
        node.status = DagNodeStatus::Sealed;
        node.kripke = KripkeState::True;
        node.latest_milestone = format!("Sealed at {}", Utc::now().format("%H:%M:%S"));
        Ok(self.refresh_ready())
    }

    /// Record a node failure; after 2 failures (or ungrounded), pause ONLY this node and its transitive downstream.
    pub fn record_failure(&mut self, id: &str, ungrounded: bool) -> Result<Vec<String>> {
        let should_trip = {
            let node = self
                .nodes
                .get_mut(id)
                .ok_or_else(|| anyhow!("DAG node '{id}' not found"))?;
            node.consecutive_failures += 1;
            if ungrounded {
                node.kripke = KripkeState::Ungrounded;
            } else {
                node.kripke = KripkeState::False;
            }
            ungrounded || node.consecutive_failures >= 2
        };
        if !should_trip {
            return Ok(vec![]);
        }
        self.pause_downstream(id, true)
    }

    pub fn pause_node(&mut self, id: &str) -> Result<()> {
        let node = self
            .nodes
            .get_mut(id)
            .ok_or_else(|| anyhow!("DAG node '{id}' not found"))?;
        node.status = DagNodeStatus::Paused;
        Ok(())
    }

    pub fn pause_downstream(&mut self, root_id: &str, include_root_as_blocked: bool) -> Result<Vec<String>> {
        if !self.nodes.contains_key(root_id) {
            return Err(anyhow!("DAG node '{root_id}' not found"));
        }
        let mut affected = Vec::new();
        let mut queue = VecDeque::new();
        queue.push_back(root_id.to_string());
        let mut seen = BTreeSet::new();
        while let Some(cur) = queue.pop_front() {
            if !seen.insert(cur.clone()) {
                continue;
            }
            if cur == root_id && include_root_as_blocked {
                if let Some(n) = self.nodes.get_mut(&cur) {
                    n.status = DagNodeStatus::Blocked;
                }
                affected.push(cur.clone());
            } else if cur != root_id {
                if let Some(n) = self.nodes.get_mut(&cur) {
                    if n.status != DagNodeStatus::Sealed {
                        n.status = DagNodeStatus::Paused;
                        affected.push(cur.clone());
                    }
                }
            }
            for (nid, node) in &self.nodes {
                if node.depends_on.contains(&cur) && !seen.contains(nid) {
                    queue.push_back(nid.clone());
                }
            }
        }
        Ok(affected)
    }

    pub fn steer_node(&mut self, id: &str, instruction: &str) -> Result<()> {
        let node = self
            .nodes
            .get_mut(id)
            .ok_or_else(|| anyhow!("DAG node '{id}' not found"))?;
        node.steering_notes.push(instruction.to_string());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Windows Job Object wrapper for Run-scoped child process cleanup
// ---------------------------------------------------------------------------

#[cfg(windows)]
pub struct RunJobObject {
    handle: isize,
}

#[cfg(windows)]
impl RunJobObject {
    pub fn create() -> Option<Self> {
        use std::ffi::c_void;
        use std::mem::size_of;

        const JOB_OBJECT_EXTENDED_LIMIT_INFO_CLASS: u32 = 9;
        const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;

        #[repr(C)]
        #[derive(Default)]
        struct BasicLimits {
            per_process_user_time: i64,
            per_job_user_time: i64,
            limit_flags: u32,
            min_working_set: usize,
            max_working_set: usize,
            active_process_limit: u32,
            affinity: usize,
            priority_class: u32,
            scheduling_class: u32,
        }
        #[repr(C)]
        #[derive(Default)]
        struct IoCounters {
            values: [u64; 6],
        }
        #[repr(C)]
        #[derive(Default)]
        struct ExtendedLimits {
            basic: BasicLimits,
            io: IoCounters,
            memory_limits: [usize; 4],
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn CreateJobObjectW(attr: *mut c_void, name: *const u16) -> *mut c_void;
            fn SetInformationJobObject(
                job: *mut c_void,
                info_class: u32,
                info: *const c_void,
                info_len: u32,
            ) -> i32;
            fn CloseHandle(h: *mut c_void) -> i32;
        }

        unsafe {
            let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut ext = ExtendedLimits::default();
            ext.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFO_CLASS,
                &ext as *const _ as *const c_void,
                size_of::<ExtendedLimits>() as u32,
            ) == 0
            {
                let _ = CloseHandle(job);
                return None;
            }
            Some(Self {
                handle: job as isize,
            })
        }
    }
}

#[cfg(windows)]
impl Drop for RunJobObject {
    fn drop(&mut self) {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
            fn CloseHandle(h: *mut c_void) -> i32;
        }
        unsafe {
            if self.handle != 0 {
                let h = self.handle as *mut c_void;
                let _ = TerminateJobObject(h, 1);
                let _ = CloseHandle(h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difficulty_routing_and_orthogonal_reviewer_decorrelation() {
        let cfg = RoutingConfig::default();
        let easy = resolve_execution_model(&cfg, Some(Difficulty::Easy), None, "typo", 1);
        let med = resolve_execution_model(&cfg, Some(Difficulty::Medium), None, "feature", 3);
        let hard = resolve_execution_model(&cfg, Some(Difficulty::Difficult), None, "auth schema", 5);

        assert!(easy.executor_model.contains("haiku"));
        assert!(med.executor_model.contains("sonnet"));
        assert!(hard.executor_model.contains("opus"));
        assert_eq!(easy.executor_family, ModelFamily::Anthropic);
        assert_eq!(easy.reviewer_family, ModelFamily::OpenAi);

        let openai_run = resolve_execution_model(&cfg, Some(Difficulty::Medium), Some("gpt-5-codex"), "task", 2);
        assert_eq!(openai_run.executor_family, ModelFamily::OpenAi);
        assert_eq!(openai_run.reviewer_family, ModelFamily::Anthropic);
    }

    #[test]
    fn live_catalog_maps_gpt_6_1_and_auto_upgrades_to_gpt_6_3() {
        let cfg = RoutingConfig::default();
        let cat_v1 = vec![
            ("auto".into(), "Auto".into()),
            ("claude-haiku-4.5".into(), "Claude Haiku 4.5".into()),
            ("claude-sonnet-4.5".into(), "Claude Sonnet 4.5".into()),
            ("claude-opus-4.5".into(), "Claude Opus 4.5".into()),
            ("gpt-5-codex".into(), "GPT-5 Codex".into()),
            ("gpt-6.1-sol".into(), "GPT-6.1 Sol".into()),
        ];
        let resolved_v1 = resolve_live_catalog(&cfg, &cat_v1, "copilot");
        assert_eq!(resolved_v1.routes["easy"].executor_id, "claude-haiku-4.5");
        assert_eq!(resolved_v1.routes["medium"].executor_id, "claude-sonnet-4.5");
        assert_eq!(resolved_v1.routes["difficult"].executor_id, "claude-opus-4.5");
        assert_eq!(resolved_v1.routes["medium"].reviewer_id, "gpt-6.1-sol");
        assert_eq!(resolved_v1.routes["difficult"].reviewer_id, "gpt-6.1-sol");

        // When Copilot upgrades gpt-6.1-sol -> gpt-6.3-sol, mapping auto-updates with zero config edits!
        let mut cat_v2 = cat_v1.clone();
        cat_v2.push(("gpt-6.3-sol".into(), "GPT-6.3 Sol".into()));
        let resolved_v2 = resolve_live_catalog(&cfg, &cat_v2, "copilot");
        assert_eq!(resolved_v2.routes["easy"].reviewer_id, "gpt-6.3-sol");
        assert_eq!(resolved_v2.routes["medium"].reviewer_id, "gpt-6.3-sol");
        assert_eq!(resolved_v2.routes["difficult"].reviewer_id, "gpt-6.3-sol");

        // Also handles bare `gpt-6.3` replacing `gpt-6.1-sol`
        let cat_v3: Vec<(String, String)> = cat_v1
            .into_iter()
            .filter(|(id, _)| id != "gpt-6.1-sol")
            .chain(std::iter::once(("gpt-6.3".into(), "GPT-6.3".into())))
            .collect();
        let resolved_v3 = resolve_live_catalog(&cfg, &cat_v3, "copilot");
        assert_eq!(resolved_v3.routes["medium"].reviewer_id, "gpt-6.3");
    }

    #[test]
    fn live_catalog_maps_magpie_workbuddy_models_orthogonally() {
        let cfg = RoutingConfig::default();
        let raw = vec![
            ("auto".into(), "Auto".into()),
            ("magpie/copilot/auto".into(), "Auto · Copilot".into()),
            ("magpie/workbuddy-ai/deepseek-v4.1-flash-sg".into(), "DeepSeek-V4.1-Flash (SG) · WorkBuddy AI".into()),
            ("magpie/workbuddy-ai/deepseek-v4.1-flash".into(), "DeepSeek V4.1 Flash · WorkBuddy AI".into()),
            ("magpie/workbuddy-ai/minimax-m4".into(), "MiniMax-M4 · WorkBuddy AI".into()),
            ("magpie/workbuddy-ai/kimi-k3.2-flash".into(), "Kimi K3.2 Flash · WorkBuddy AI".into()),
            ("magpie/workbuddy-ai/hy4.1-flash".into(), "Hy4.1 flash · WorkBuddy AI".into()),
            ("magpie/workbuddy-ai/hy4.1-flash-paid".into(), "Hy4.1 flash (PAID) · WorkBuddy AI".into()),
        ];
        let resolved = resolve_live_catalog(&cfg, &raw, "copilot");
        let easy = &resolved.routes["easy"];
        let medium = &resolved.routes["medium"];
        assert!(!easy.executor_id.contains("paid"));
        assert!(!easy.reviewer_id.contains("-sg"));
        assert_eq!(medium.executor_id, "magpie/workbuddy-ai/minimax-m4");
        assert_eq!(medium.reviewer_id, "magpie/workbuddy-ai/deepseek-v4.1-flash");
        assert_ne!(easy.executor_family, easy.reviewer_family);
        assert_ne!(medium.executor_family, medium.reviewer_family);
    }

    #[test]
    fn milestone_compressor_folds_200_reads_and_3_edits_under_6_entries() {
        let mut comp = MilestoneCompressor::new();
        for i in 0..200 {
            comp.push(RawToolEvent::ReadExplore {
                tool: if i % 2 == 0 { "view" } else { "grep" }.into(),
                target: format!("src/file_{}.rs", i % 20),
                duration_ms: 5,
            });
        }
        for i in 0..3 {
            comp.push(RawToolEvent::FileEdit {
                path: format!("src/mod_{i}.rs"),
                lines_added: 10,
                lines_removed: 2,
            });
        }
        comp.push(RawToolEvent::VerifyCommand {
            command: "cargo test".into(),
            passed: true,
            fails_on_base_verified: true,
        });
        let cards = comp.to_compressed_cards();
        assert!(cards.len() <= 6, "got {} milestones: {:?}", cards.len(), cards);
    }

    #[test]
    fn dag_8_node_early_unlock_and_localized_circuit_breaker() {
        let make = |id: &str, deps: &[&str], mins: u32| DagNode {
            id: id.into(),
            label: id.into(),
            depends_on: deps.iter().map(|s| (*s).to_string()).collect(),
            est_minutes: mins,
            model: "claude-sonnet-4.5".into(),
            role: "worker".into(),
            is_critical_path: false,
            status: DagNodeStatus::Pending,
            kripke: KripkeState::Ungrounded,
            consecutive_failures: 0,
            latest_milestone: "queued".into(),
            steering_notes: vec![],
        };
        let nodes = vec![
            make("W1", &[], 10),
            make("W2", &[], 18),
            make("W3", &[], 8),
            make("R1", &["W1"], 5),
            make("W4", &["R1"], 10),
            make("W5", &["W2"], 10),
            make("W6", &["W3"], 6),
            make("W8", &["W4", "W5", "W6"], 4),
        ];
        let mut dag = DagScheduler::new(4, nodes).unwrap();
        assert!(dag.nodes["W2"].is_critical_path);
        assert!(dag.nodes["W5"].is_critical_path);
        assert!(dag.nodes["W8"].is_critical_path);

        // Seal W1 -> R1 without waiting for W2/W3; W4 unlocks immediately!
        dag.mark_sealed_true("W1").unwrap();
        dag.mark_sealed_true("R1").unwrap();
        assert_eq!(dag.nodes["W4"].status, DagNodeStatus::Ready);

        // W2 fails twice -> only W2 (Blocked) and downstream W5/W8 (Paused) stop; W4 and W6 stay Ready!
        dag.record_failure("W2", false).unwrap();
        let paused = dag.record_failure("W2", false).unwrap();
        assert!(paused.contains(&"W2".to_string()));
        assert!(paused.contains(&"W5".to_string()));
        assert_eq!(dag.nodes["W2"].status, DagNodeStatus::Blocked);
        assert_eq!(dag.nodes["W5"].status, DagNodeStatus::Paused);
        assert_eq!(dag.nodes["W4"].status, DagNodeStatus::Ready);
        assert_eq!(dag.nodes["W3"].status, DagNodeStatus::Ready);
    }

    #[test]
    fn bot_registry_loads_custom_bot_and_respects_off_toggle() {
        let dir = tempfile::tempdir().unwrap();
        let mut reg = BotRegistry::load_from_dir(dir.path());
        let custom = BotManifest {
            id: "audit_bot".into(),
            name: "Audit Bot".into(),
            icon: "shield".into(),
            color: "gray".into(),
            enabled: false,
            trigger: "manual".into(),
            mailbox_folder: "ea_maintenance".into(),
            default_difficulty: "easy".into(),
            model_override: Some("0x-included".into()),
            permission: "read-only".into(),
            allowed_skills: vec!["investigate".into()],
            allowed_mcps: vec![],
            soul_md: "# Audit Bot\nRead-only auditor.\n".into(),
            memory_md: "# Memory\nNone yet.\n".into(),
        };
        reg.save_bot(custom).unwrap();
        let reloaded = BotRegistry::load_from_dir(dir.path());
        assert!(!reloaded.should_dispatch("audit_bot"));
        let mut reg2 = reloaded;
        reg2.set_enabled("audit_bot", true).unwrap();
        assert!(reg2.should_dispatch("audit_bot"));
    }

    #[test]
    fn deepseek_medium_difficult_reverses_minimax_on_workbuddy_catalog() {
        let models = vec![
            ("magpie/workbuddy-ai/hy4.1-flash".to_string(), "Hy4.1 flash · WorkBuddy AI".to_string()),
            ("magpie/workbuddy-ai/minimax-m4".to_string(), "MiniMax M4 · WorkBuddy AI".to_string()),
            ("magpie/workbuddy-ai/deepseek-v4.1-flash".to_string(), "DeepSeek V4.1 Flash · WorkBuddy AI".to_string()),
        ];

        // Default auto picks MiniMax -> DeepSeek on medium/difficult.
        let default_cat = resolve_live_catalog(&RoutingConfig::default(), &models, "copilot");
        let def_med = &default_cat.routes["medium"];
        assert_eq!(def_med.executor_family, ModelFamily::MiniMax);
        assert_eq!(def_med.reviewer_family, ModelFamily::DeepSeek);

        // Reversed routing picks DeepSeek -> MiniMax on medium & difficult.
        let mut reversed = RoutingConfig::default();
        reversed.medium_model = "deepseek:latest".into();
        reversed.difficult_model = "deepseek:latest".into();
        reversed.medium_reviewer = "minimax:latest".into();
        reversed.difficult_reviewer = "minimax:latest".into();
        let rev_cat = resolve_live_catalog(&reversed, &models, "copilot");
        assert_eq!(rev_cat.routes["medium"].executor_family, ModelFamily::DeepSeek);
        assert_eq!(rev_cat.routes["medium"].reviewer_family, ModelFamily::MiniMax);
        assert_eq!(rev_cat.routes["difficult"].executor_family, ModelFamily::DeepSeek);
        assert_eq!(rev_cat.routes["difficult"].reviewer_family, ModelFamily::MiniMax);
    }

    #[test]
    fn routing_config_save_preserves_other_sections_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("orca-daemon.toml");
        fs::write(
            &path,
            "# header comment\n\n[routing]\neasy = \"auto:easy\"\n\n[scheduler]\nmax_concurrent_worktrees = 6\n\n[paths]\nledger_lessons = \"C:/wiki/lessons.md\"\n",
        )
        .unwrap();

        let mut cfg = RoutingConfig::load_from_path(&path);
        cfg.medium_model = "deepseek:latest".into();
        cfg.medium_reviewer = "minimax:latest".into();
        cfg.save_to_path(&path).unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("# header comment"));
        assert!(raw.contains("max_concurrent_worktrees = 6"));
        assert!(raw.contains("ledger_lessons = \"C:/wiki/lessons.md\""));

        let reloaded = RoutingConfig::load_from_path(&path);
        assert_eq!(reloaded.medium_model, "deepseek:latest");
        assert_eq!(reloaded.medium_reviewer, "minimax:latest");
        assert_eq!(reloaded.max_concurrent_worktrees, 6);
    }

    #[test]
    fn model_family_serde_matches_as_str_and_accepts_legacy_underscores() {
        assert_eq!(serde_json::to_string(&ModelFamily::DeepSeek).unwrap(), "\"deepseek\"");
        assert_eq!(serde_json::to_string(&ModelFamily::MiniMax).unwrap(), "\"minimax\"");
        assert_eq!(serde_json::to_string(&ModelFamily::OpenAi).unwrap(), "\"openai\"");

        assert_eq!(ModelFamily::from_str_lossy("deepseek"), ModelFamily::DeepSeek);
        assert_eq!(ModelFamily::from_str_lossy("deep_seek"), ModelFamily::DeepSeek);
        assert_eq!(ModelFamily::from_str_lossy("minimax"), ModelFamily::MiniMax);
        assert_eq!(ModelFamily::from_str_lossy("mini_max"), ModelFamily::MiniMax);
        assert_eq!(ModelFamily::from_str_lossy("openai"), ModelFamily::OpenAi);
        assert_eq!(ModelFamily::from_str_lossy("open_ai"), ModelFamily::OpenAi);

        let models = vec![
            ("magpie/workbuddy-ai/minimax-m4".to_string(), "MiniMax M4".to_string()),
            ("magpie/workbuddy-ai/deepseek-v4.1-flash".to_string(), "DeepSeek V4.1 Flash".to_string()),
        ];
        let mut cfg = RoutingConfig::default();
        cfg.medium_model = "deepseek:latest".into();
        cfg.medium_reviewer = "minimax:latest".into();
        let cat = resolve_live_catalog(&cfg, &models, "copilot");
        assert_eq!(cat.routes["medium"].executor_family, ModelFamily::DeepSeek);
        assert_eq!(cat.routes["medium"].reviewer_family, ModelFamily::MiniMax);
    }
}
