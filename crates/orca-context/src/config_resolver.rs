use orca_protocol::ProjectConfig;
use std::collections::BTreeSet;

/// Complete 4-tier `ProjectConfig` inheritance merge:
/// `project_override > host_defaults > orca_yaml > built_in`.
/// Properly merges `env_vars`, `secret_connectors`, `symlink_paths`, `disabled_skills`,
/// and `instructions_path` without mutating any input tier.
pub fn resolve_project_config(
    built_in: Option<&ProjectConfig>,
    orca_yaml: Option<&ProjectConfig>,
    host_defaults: Option<&ProjectConfig>,
    project_override: Option<&ProjectConfig>,
) -> ProjectConfig {
    let mut out = ProjectConfig::default();
    let tiers = [built_in, orca_yaml, host_defaults, project_override];

    let mut symlink_set = BTreeSet::new();
    let mut disabled_set = BTreeSet::new();

    for tier in tiers.into_iter().flatten() {
        for (k, v) in &tier.env_vars {
            out.env_vars.insert(k.clone(), v.clone());
        }
        for (k, v) in &tier.secret_connectors {
            out.secret_connectors.insert(k.clone(), v.clone());
        }
        for p in &tier.symlink_paths {
            symlink_set.insert(p.clone());
        }
        for s in &tier.disabled_skills {
            disabled_set.insert(s.clone());
        }
        if let Some(ref instr) = tier.instructions_path {
            if !instr.trim().is_empty() {
                out.instructions_path = Some(instr.clone());
            }
        }
    }

    out.symlink_paths = symlink_set.into_iter().collect();
    out.disabled_skills = disabled_set.into_iter().collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_tier_merge_preserves_env_vars_and_secret_connectors_with_precedence() {
        let mut yaml = ProjectConfig::default();
        yaml.env_vars.insert("NODE_ENV".into(), "development".into());
        yaml.env_vars.insert("PORT".into(), "3000".into());
        yaml.secret_connectors.insert("API_KEY".into(), "op://vault/key".into());
        yaml.symlink_paths.push("node_modules".into());

        let mut host = ProjectConfig::default();
        host.env_vars.insert("PORT".into(), "4000".into());
        host.instructions_path = Some("AGENTS.md".into());

        let mut ov = ProjectConfig::default();
        ov.secret_connectors.insert("API_KEY".into(), "env://LOCAL_KEY".into());

        let resolved = resolve_project_config(None, Some(&yaml), Some(&host), Some(&ov));
        assert_eq!(resolved.env_vars.get("NODE_ENV").map(String::as_str), Some("development"));
        assert_eq!(resolved.env_vars.get("PORT").map(String::as_str), Some("4000"));
        assert_eq!(
            resolved.secret_connectors.get("API_KEY").map(String::as_str),
            Some("env://LOCAL_KEY")
        );
        assert_eq!(resolved.instructions_path.as_deref(), Some("AGENTS.md"));
        assert_eq!(resolved.symlink_paths, vec!["node_modules".to_string()]);
        // Original tiers remain untouched.
        assert_eq!(yaml.env_vars.get("PORT").map(String::as_str), Some("3000"));
    }
}
