use std::collections::BTreeMap;

/// Remote-runtime selector keys that must ALWAYS be blanked (even in headless mode).
const REMOTE_SELECTOR_KEYS: &[&str] = &[
    "ORCA_REMOTE_HOST",
    "ORCA_RUNTIME_HOST",
    "ORCA_EXECUTION_HOST_ID",
    "ORCA_SSH_TARGET",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildEnvRole {
    /// Structured ACP agent session (Copilot or Antigravity).
    StructuredAgent,
    /// Shared host-level MCP or tool server (receives zero caller identity).
    SharedToolServer,
}

#[derive(Debug, Clone)]
pub struct SealedEnvRequest {
    pub base_env: BTreeMap<String, String>,
    pub project_env: BTreeMap<String, String>,
    pub extra_scrub_keys: Vec<String>,
    pub session_id: Option<String>,
    /// Optional headless Orca bot role (`"lead"`, `"worker"`, `"ea"`, `"critic"`, `"probe"`).
    /// Stamped as `ORCA_BOT_ROLE` only for `StructuredAgent` sessions; `None` for interactive chat.
    pub bot_role: Option<String>,
    pub role: ChildEnvRole,
    /// Explicit override for testing Windows case-folding on any OS.
    pub case_insensitive_keys: bool,
}

impl SealedEnvRequest {
    pub fn for_agent(
        base_env: BTreeMap<String, String>,
        project_env: BTreeMap<String, String>,
        session_id: impl Into<String>,
    ) -> Self {
        Self {
            base_env,
            project_env,
            extra_scrub_keys: Vec::new(),
            session_id: Some(session_id.into()),
            bot_role: None,
            role: ChildEnvRole::StructuredAgent,
            case_insensitive_keys: cfg!(windows),
        }
    }
}

fn norm_key(key: &str, ci: bool) -> String {
    if ci {
        key.to_ascii_uppercase()
    } else {
        key.to_string()
    }
}

fn is_orca_internal_key(upper_key: &str) -> bool {
    upper_key.starts_with("ORCA_")
}

/// Single-chokepoint allowlist environment sealer:
/// 1. Drops ALL `ORCA_*` identity/token variables by default (prefix deny, zero drifting denylists).
/// 2. Enforces case-folded matching on Windows for both stripping and overlaying.
/// 3. Unconditionally removes remote-selector keys (even in headless mode).
/// 4. Applies `project_env` WITHOUT allowing it to resurrect any `ORCA_*` or scrubbed key.
/// 5. Stamps ONLY the explicit allowlisted keys for `req.role`.
pub fn build_sealed_child_env(req: &SealedEnvRequest) -> BTreeMap<String, String> {
    let ci = req.case_insensitive_keys;
    let extra_scrub: Vec<String> = req
        .extra_scrub_keys
        .iter()
        .map(|k| norm_key(k, ci))
        .collect();
    let remote_scrub: Vec<String> = REMOTE_SELECTOR_KEYS
        .iter()
        .map(|k| norm_key(k, ci))
        .collect();

    let is_blocked = |k: &str| -> bool {
        let upper = k.to_ascii_uppercase();
        if is_orca_internal_key(&upper) {
            return true;
        }
        let nk = norm_key(k, ci);
        extra_scrub.contains(&nk) || remote_scrub.contains(&nk)
    };

    // Track canonical normalized key -> actual key so Win32 overlays never create duplicate-case entries.
    let mut index: BTreeMap<String, String> = BTreeMap::new();
    let mut out: BTreeMap<String, String> = BTreeMap::new();

    for (k, v) in &req.base_env {
        if is_blocked(k) {
            continue;
        }
        let nk = norm_key(k, ci);
        if let Some(prev) = index.insert(nk, k.clone()) {
            out.remove(&prev);
        }
        out.insert(k.clone(), v.clone());
    }

    for (k, v) in &req.project_env {
        if is_blocked(k) {
            continue;
        }
        let nk = norm_key(k, ci);
        if let Some(prev) = index.insert(nk, k.clone()) {
            out.remove(&prev);
        }
        out.insert(k.clone(), v.clone());
    }

    // Stamp ONLY role-allowlisted Orca keys AFTER project overlay.
    if req.role == ChildEnvRole::StructuredAgent {
        out.insert("ORCA_STRUCTURED_SESSION".into(), "1".into());
        if let Some(sid) = &req.session_id {
            out.insert("ORCA_AGENT_SESSION_ID".into(), sid.clone());
        }
        if let Some(role) = req.bot_role.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
            out.insert("ORCA_BOT_ROLE".into(), role.to_ascii_lowercase());
        }
    }

    out
}

/// Convenience helper for shared MCP / tool servers (strips all caller & Orca identity).
pub fn seal_shared_tool_env(
    base_env: BTreeMap<String, String>,
    extra_scrub_keys: Vec<String>,
) -> BTreeMap<String, String> {
    build_sealed_child_env(&SealedEnvRequest {
        base_env,
        project_env: BTreeMap::new(),
        extra_scrub_keys,
        session_id: None,
        bot_role: None,
        role: ChildEnvRole::SharedToolServer,
        case_insensitive_keys: cfg!(windows),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win32_case_folded_sealing_blocks_mixed_case_tokens_and_project_resurrection() {
        let mut base = BTreeMap::new();
        base.insert("PATH".into(), "C:\\Windows".into());
        base.insert("orca_bot_tools_token".into(), "secret-1".into());
        base.insert("ORCA_AGENT_SESSION_TOOL_TOKEN".into(), "secret-2".into());
        base.insert("ORCA_AGENT_SESSION_SPAWN_TOKEN".into(), "secret-3".into());
        base.insert("orca_remote_host".into(), "ssh:prod".into());
        base.insert("COPILOT_ALLOW_ALL".into(), "1".into());

        let mut proj = BTreeMap::new();
        proj.insert("orca_mcp_token".into(), "resurrected".into());
        proj.insert("ORCA_BOT_ROLE".into(), "critic".into());
        proj.insert("path".into(), "C:\\Custom".into());
        proj.insert("APP_MODE".into(), "dev".into());

        let sealed = build_sealed_child_env(&SealedEnvRequest {
            base_env: base,
            project_env: proj,
            extra_scrub_keys: vec!["copilot_allow_all".into()],
            session_id: Some("sess-42".into()),
            bot_role: Some("worker".into()),
            role: ChildEnvRole::StructuredAgent,
            case_insensitive_keys: true,
        });

        for (k, _) in &sealed {
            let up = k.to_ascii_uppercase();
            if up.starts_with("ORCA_") {
                assert!(
                    up == "ORCA_STRUCTURED_SESSION"
                        || up == "ORCA_AGENT_SESSION_ID"
                        || up == "ORCA_BOT_ROLE",
                    "unexpected ORCA_* key survived: {k}"
                );
            }
            assert_ne!(up, "COPILOT_ALLOW_ALL");
        }
        assert_eq!(sealed.get("ORCA_AGENT_SESSION_ID").map(String::as_str), Some("sess-42"));
        assert_eq!(sealed.get("ORCA_BOT_ROLE").map(String::as_str), Some("worker"));
        assert_eq!(sealed.get("APP_MODE").map(String::as_str), Some("dev"));
        // Win32 case-folded overlay replaced PATH cleanly without duplicating keys.
        let path_keys: Vec<_> = sealed
            .keys()
            .filter(|k| k.eq_ignore_ascii_case("PATH"))
            .collect();
        assert_eq!(path_keys.len(), 1);
        assert_eq!(sealed.get(path_keys[0]).map(String::as_str), Some("C:\\Custom"));
    }

    #[test]
    fn shared_tool_server_receives_zero_orca_identity() {
        let mut base = BTreeMap::new();
        base.insert("ORCA_AGENT_SESSION_ID".into(), "sess-1".into());
        base.insert("ORCA_AGENT_SESSION_TOOL_TOKEN".into(), "tok".into());
        base.insert("HOME".into(), "/home/dev".into());

        let sealed = seal_shared_tool_env(base, vec![]);
        assert!(sealed.keys().all(|k| !k.to_ascii_uppercase().starts_with("ORCA_")));
        assert_eq!(sealed.get("HOME").map(String::as_str), Some("/home/dev"));
    }
}
