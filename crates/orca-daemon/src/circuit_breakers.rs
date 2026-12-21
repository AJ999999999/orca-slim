use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

pub struct CircuitBreakerContext<'a> {
    pub run_dir: &'a Path,
    pub app_tier: &'a str,
    pub planned_files: &'a [String],
    pub changed_files: &'a [String],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CircuitBreakerTrip {
    pub breaker: &'static str,
    pub detail: String,
}

fn normalize_rel(path: &str) -> String {
    path.replace('\\', "/")
}

fn has_auth_token(path: &str) -> bool {
    path.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|token| matches!(token.to_ascii_lowercase().as_str(), "auth" | "oauth" | "jwt" | "sso"))
}

fn is_shared_contract(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower.contains("shared_contract") || lower.contains("shared-contract") {
        return true;
    }
    if lower.ends_with(".proto")
        || lower.ends_with(".graphql")
        || lower.contains("openapi")
    {
        return true;
    }
    lower
        .split('/')
        .any(|segment| matches!(segment, "contracts" | "contract"))
}

fn is_auth_or_shared_contract(path: &str) -> bool {
    has_auth_token(path) || is_shared_contract(path)
}

fn is_dependency_file(path: &str) -> bool {
    let name = path
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase();
    name.ends_with(".csproj")
        || name == "packages.config"
        || name == "package.json"
        || name == "pyproject.toml"
}

fn parse_inventory_callers(value: &Value) -> Result<HashSet<String>, String> {
    let callers = value
        .get("callers")
        .and_then(Value::as_array)
        .ok_or_else(|| "inventory.json is missing a callers array".to_string())?;
    let mut paths = HashSet::new();
    for entry in callers {
        let path = match entry {
            Value::String(path) => Some(path.as_str()),
            Value::Object(obj) => obj.get("path").and_then(Value::as_str),
            _ => None,
        };
        let path = path.ok_or_else(|| "inventory caller entry is missing path".to_string())?;
        paths.insert(normalize_rel(path));
    }
    Ok(paths)
}

fn is_doc_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md")
        || lower.ends_with(".txt")
        || lower.ends_with(".rst")
        || lower.starts_with("docs/")
}

fn is_planned_target(path: &str, planned_files: &[String]) -> bool {
    planned_files
        .iter()
        .any(|planned| normalize_rel(planned) == path)
}

fn inventory_spillover(ctx: &CircuitBreakerContext<'_>) -> Option<CircuitBreakerTrip> {
    if !ctx.app_tier.eq_ignore_ascii_case("A") {
        return None;
    }
    let touches_sensitive = ctx
        .changed_files
        .iter()
        .any(|path| is_auth_or_shared_contract(&normalize_rel(path)));
    if !touches_sensitive {
        return None;
    }

    let inventory_path = ctx.run_dir.join("inventory.json");
    let bytes = match std::fs::read(&inventory_path) {
        Ok(bytes) => bytes,
        Err(_) => {
            return Some(CircuitBreakerTrip {
                breaker: "inventory_spillover",
                detail: format!(
                    "Tier-A auth/shared_contract change requires runs inventory.json at {}",
                    inventory_path.display()
                ),
            });
        }
    };
    let value: Value = match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(err) => {
            return Some(CircuitBreakerTrip {
                breaker: "inventory_spillover",
                detail: format!("inventory.json is not valid JSON: {err}"),
            });
        }
    };
    let callers = match parse_inventory_callers(&value) {
        Ok(callers) => callers,
        Err(err) => {
            return Some(CircuitBreakerTrip {
                breaker: "inventory_spillover",
                detail: err,
            });
        }
    };

    let mut outside: Vec<String> = Vec::new();
    for path in ctx.changed_files {
        let normalized = normalize_rel(path);
        if is_planned_target(&normalized, ctx.planned_files) {
            continue;
        }
        if callers.contains(&normalized) {
            continue;
        }
        if crate::eval_toolchain::is_test_file(&normalized) || is_doc_file(&normalized) {
            continue;
        }
        outside.push(normalized);
    }
    if !outside.is_empty() {
        outside.sort();
        return Some(CircuitBreakerTrip {
            breaker: "inventory_spillover",
            detail: format!(
                "Tier-A auth/shared_contract change edited callers outside the census: {}",
                outside.join(", ")
            ),
        });
    }
    None
}

fn blast_radius(ctx: &CircuitBreakerContext<'_>) -> Option<CircuitBreakerTrip> {
    if !ctx.planned_files.is_empty()
        && ctx.changed_files.len() > ctx.planned_files.len() * 2
    {
        return Some(CircuitBreakerTrip {
            breaker: "blast_radius",
            detail: format!(
                "changed {} files, exceeding 2x planned files ({})",
                ctx.changed_files.len(),
                ctx.planned_files.len()
            ),
        });
    }
    let tier = ctx.app_tier.to_ascii_uppercase();
    if matches!(tier.as_str(), "B" | "C") {
        let mut deps: Vec<String> = ctx
            .changed_files
            .iter()
            .filter(|path| is_dependency_file(&normalize_rel(path)))
            .map(|path| normalize_rel(path))
            .collect();
        if !deps.is_empty() {
            deps.sort();
            return Some(CircuitBreakerTrip {
                breaker: "blast_radius",
                detail: format!(
                    "Tier-{tier} work modified dependency/project files: {}",
                    deps.join(", ")
                ),
            });
        }
    }
    None
}

pub fn evaluate(ctx: &CircuitBreakerContext<'_>) -> Option<CircuitBreakerTrip> {
    if let Some(trip) = inventory_spillover(ctx) {
        return Some(trip);
    }
    blast_radius(ctx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tier_a_auth_change_requires_inventory_and_rejects_uncensused_callers() {
        let dir = tempdir().unwrap();
        let run_dir = dir.path();
        let changed = strings(&["src/auth/service.py", "src/auth/caller_b.py"]);
        let planned = strings(&["src/auth/service.py"]);
        let ctx = CircuitBreakerContext {
            run_dir,
            app_tier: "A",
            planned_files: &planned,
            changed_files: &changed,
        };
        let trip = evaluate(&ctx).expect("missing inventory should trip");
        assert_eq!(trip.breaker, "inventory_spillover");
        assert!(trip.detail.contains("inventory.json"));

        std::fs::write(
            run_dir.join("inventory.json"),
            r#"{"callers":[{"path":"src/auth/caller_a.py"}]}"#,
        )
        .unwrap();
        let trip = evaluate(&ctx).expect("uncensused caller should trip");
        assert!(trip.detail.contains("src/auth/caller_b.py"));

        std::fs::write(
            run_dir.join("inventory.json"),
            r#"{"callers":[{"path":"src/auth/caller_a.py"},{"path":"src/auth/caller_b.py"}]}"#,
        )
        .unwrap();
        assert!(evaluate(&ctx).is_none());
    }

    #[test]
    fn auth_named_caller_outside_planned_and_census_trips_inventory_spillover() {
        let dir = tempdir().unwrap();
        let changed = strings(&["src/auth/service.py", "src/auth/oauth_callback.py"]);
        let planned = strings(&["src/auth/service.py"]);
        std::fs::write(
            dir.path().join("inventory.json"),
            r#"{"callers":[{"path":"src/auth/caller_a.py"}]}"#,
        )
        .unwrap();
        let ctx = CircuitBreakerContext {
            run_dir: dir.path(),
            app_tier: "A",
            planned_files: &planned,
            changed_files: &changed,
        };
        let trip = evaluate(&ctx).expect("auth-named caller outside census should trip");
        assert_eq!(trip.breaker, "inventory_spillover");
        assert!(trip.detail.contains("src/auth/oauth_callback.py"));
    }

    #[test]
    fn blast_radius_breaches_on_planned_files_and_tier_bc_dependency_edits() {
        let dir = tempdir().unwrap();
        let changed = strings(&["src/a.py", "src/b.py", "src/c.py"]);
        let planned_one = strings(&["src/a.py"]);
        let ctx = CircuitBreakerContext {
            run_dir: dir.path(),
            app_tier: "A",
            planned_files: &planned_one,
            changed_files: &changed,
        };
        let trip = evaluate(&ctx).expect("3 files > 2x1 planned");
        assert_eq!(trip.breaker, "blast_radius");
        assert!(trip.detail.contains("2x planned"));

        let changed = strings(&["src/a.py", "package.json"]);
        let planned_two = strings(&["src/a.py", "package.json"]);
        let ctx = CircuitBreakerContext {
            run_dir: dir.path(),
            app_tier: "C",
            planned_files: &planned_two,
            changed_files: &changed,
        };
        let trip = evaluate(&ctx).expect("tier C dependency edit should trip");
        assert!(trip.detail.contains("package.json"));

        let ctx = CircuitBreakerContext {
            run_dir: dir.path(),
            app_tier: "A",
            planned_files: &planned_two,
            changed_files: &changed,
        };
        assert!(evaluate(&ctx).is_none());
    }
}
