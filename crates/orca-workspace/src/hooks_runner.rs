use crate::hooks::{build_setup_hook_env, load_orca_yaml};
use crate::{WorkspaceError, WorkspaceResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub const DEFAULT_HOOK_TIMEOUT_MS: u64 = 120_000;
pub const MAX_HOOK_OUTPUT_BYTES: usize = 256 * 1024; // 256 KiB

#[derive(Debug, Clone)]
pub struct HookRunOptions {
    pub repo_root: PathBuf,
    pub worktree_path: PathBuf,
    pub worktree_id: String,
    pub hook_name: String,
    /// Previously persisted SHA-256 hash approved by the user for this project.
    pub trusted_sha256: Option<String>,
    /// Pre-sealed environment (host + project vars, without caller `ORCA_*` secrets).
    pub extra_env: BTreeMap<String, String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookRunResult {
    pub hook: String,
    pub trust_sha256: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub timed_out: bool,
    pub duration_ms: u64,
}

fn read_bounded<R: Read + Send + 'static>(mut reader: R, limit: usize) -> thread::JoinHandle<(String, bool)> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut truncated = false;
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    if buf.len() < limit {
                        let remaining = limit - buf.len();
                        if n <= remaining {
                            buf.extend_from_slice(&chunk[..n]);
                        } else {
                            buf.extend_from_slice(&chunk[..remaining]);
                            truncated = true;
                        }
                    } else {
                        truncated = true;
                    }
                }
                Err(_) => break,
            }
        }
        (String::from_utf8_lossy(&buf).into_owned(), truncated)
    })
}

/// Executes an `orca.yaml` lifecycle hook (`setup`, `initialize`, `refresh`, `archive`).
/// Fail-closed: refuses execution if `orca.yaml` SHA-256 does not exactly match `opts.trusted_sha256`.
pub fn run_trusted_hook(opts: &HookRunOptions) -> WorkspaceResult<HookRunResult> {
    let loaded = load_orca_yaml(&opts.worktree_path, Some(&opts.repo_root))?.ok_or_else(|| {
        WorkspaceError::HookNotFound("orca.yaml not found in worktree or repo root".into())
    })?;

    if opts.trusted_sha256.as_deref() != Some(loaded.trust_sha256.as_str()) {
        return Err(WorkspaceError::UntrustedHook(format!(
            "orca.yaml SHA-256 {} is not trusted (expected {:?})",
            loaded.trust_sha256, opts.trusted_sha256
        )));
    }

    let script = match opts.hook_name.as_str() {
        "setup" => loaded.config.scripts.setup.as_deref(),
        "initialize" => loaded.config.scripts.initialize.as_deref(),
        "refresh" => loaded.config.scripts.refresh.as_deref(),
        "archive" => loaded.config.scripts.archive.as_deref(),
        "pre_review" => loaded.config.scripts.pre_review.as_deref(),
        other => {
            return Err(WorkspaceError::HookNotFound(format!(
                "unknown hook name: {other}"
            )))
        }
    }
    .ok_or_else(|| {
        WorkspaceError::HookNotFound(format!("hook '{}' is not defined in orca.yaml", opts.hook_name))
    })?;

    let mut env: BTreeMap<String, String> = if opts.extra_env.is_empty() {
        std::env::vars()
            .filter(|(k, _)| !k.to_ascii_uppercase().starts_with("ORCA_"))
            .collect()
    } else {
        opts.extra_env.clone()
    };
    for (k, v) in build_setup_hook_env(&opts.repo_root, &opts.worktree_path, &opts.worktree_id) {
        env.insert(k, v);
    }

    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", script]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    };

    cmd.current_dir(&opts.worktree_path)
        .env_clear()
        .envs(&env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let started = Instant::now();
    let timeout = Duration::from_millis(opts.timeout_ms.unwrap_or(DEFAULT_HOOK_TIMEOUT_MS));
    let mut child = cmd.spawn()?;

    let stdout_handle = child
        .stdout
        .take()
        .map(|r| read_bounded(r, MAX_HOOK_OUTPUT_BYTES));
    let stderr_handle = child
        .stderr
        .take()
        .map(|r| read_bounded(r, MAX_HOOK_OUTPUT_BYTES));

    let mut timed_out = false;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break Some(st);
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(15));
    };

    let (stdout, out_trunc) = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let (stderr, err_trunc) = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    let exit_code = status
        .and_then(|s| s.code())
        .unwrap_or(if timed_out { -1 } else { 1 });

    Ok(HookRunResult {
        hook: opts.hook_name.clone(),
        trust_sha256: loaded.trust_sha256,
        exit_code,
        stdout,
        stderr,
        truncated: out_trunc || err_trunc,
        timed_out,
        duration_ms: started.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn hook_runner_enforces_trust_and_invalidates_on_one_byte_edit() {
        let dir = tempdir().unwrap();
        let yaml_path = dir.path().join("orca.yaml");
        let script = if cfg!(windows) {
            "Write-Output $env:ORCA_WORKTREE_ID"
        } else {
            "echo $ORCA_WORKTREE_ID"
        };
        let initial_yaml = format!("scripts:\n  setup: \"{script}\"\n");
        fs::write(&yaml_path, &initial_yaml).unwrap();

        let loaded = load_orca_yaml(dir.path(), None).unwrap().unwrap();

        // 1. Untrusted -> must fail closed.
        let untrusted_opts = HookRunOptions {
            repo_root: dir.path().to_path_buf(),
            worktree_path: dir.path().to_path_buf(),
            worktree_id: "wt-hook-test".into(),
            hook_name: "setup".into(),
            trusted_sha256: None,
            extra_env: BTreeMap::new(),
            timeout_ms: Some(15_000),
        };
        let err = run_trusted_hook(&untrusted_opts).unwrap_err();
        assert!(matches!(err, WorkspaceError::UntrustedHook(_)));

        // 2. Trusted with exact SHA-256 -> succeeds and injects ORCA_WORKTREE_ID.
        let mut trusted_opts = untrusted_opts.clone();
        trusted_opts.trusted_sha256 = Some(loaded.trust_sha256.clone());
        let res = run_trusted_hook(&trusted_opts).unwrap();
        assert_eq!(res.exit_code, 0);
        assert!(!res.timed_out);
        assert!(
            res.stdout.contains("wt-hook-test"),
            "expected ORCA_WORKTREE_ID in stdout, got: {:?}",
            res.stdout
        );

        // 3. 1-byte edit to orca.yaml -> must immediately fail closed!
        fs::write(&yaml_path, format!("{initial_yaml} ")).unwrap();
        let err_after_edit = run_trusted_hook(&trusted_opts).unwrap_err();
        assert!(
            matches!(err_after_edit, WorkspaceError::UntrustedHook(_)),
            "1-byte edit must invalidate trust, got: {err_after_edit:?}"
        );
    }
}
