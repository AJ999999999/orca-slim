use crate::fs_ops::open_contained_file_path;
use crate::{WorkspaceError, WorkspaceResult};
use orca_protocol::{EditorFormatterConfig, FormatResult};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const DEFAULT_FORMAT_TIMEOUT: Duration = Duration::from_secs(8);
const MAX_FORMAT_BYTES: usize = 4 * 1024 * 1024;

/// Tokenizes a command template without invoking a shell.
/// Matches Orca's `editorFormatterArgv`: quotes are parsed literally on Windows and with
/// backslash escaping on POSIX.
pub fn tokenize_command_template(command: &str, escape_backslashes: bool) -> WorkspaceResult<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = command.chars().peekable();
    let mut in_token = false;

    while let Some(ch) = chars.next() {
        if escape_backslashes && ch == '\\' && quote != Some('\'') {
            if let Some(next) = chars.next() {
                current.push(next);
                in_token = true;
                continue;
            }
            return Err(WorkspaceError::Formatter("dangling backslash escape in formatter command".into()));
        }

        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }

        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                in_token = true;
            }
            c if c.is_whitespace() => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            other => {
                current.push(other);
                in_token = true;
            }
        }
    }

    if quote.is_some() {
        return Err(WorkspaceError::Formatter("unterminated quote in formatter command".into()));
    }
    if in_token {
        tokens.push(current);
    }
    Ok(tokens)
}

/// Builds argv for a safe stdin/stdout formatter.
/// Substitutes `${file}` and `${relativeFile}` *after* tokenization so paths never become
/// shell syntax or re-parsed tokens, and refuses `--write` / `-w`.
pub fn build_formatter_argv(
    command: &str,
    file_path: &str,
    relative_path: &str,
    is_windows: bool,
) -> WorkspaceResult<Vec<String>> {
    let tokens = tokenize_command_template(command, !is_windows)?;
    if tokens.is_empty() || tokens[0].trim().is_empty() {
        return Err(WorkspaceError::Formatter(
            "Configure a formatter command in project settings.".into(),
        ));
    }
    if tokens.iter().any(|t| t == "--write" || t == "-w") {
        return Err(WorkspaceError::Formatter(
            "Use a stdin/stdout formatter command, without --write or -w.".into(),
        ));
    }

    Ok(tokens
        .into_iter()
        .map(|tok| {
            tok.replace("${file}", file_path)
                .replace("${relativeFile}", relative_path)
        })
        .collect())
}

const MAX_BRACE_EXPANSIONS: usize = 16;
const MAX_GLOB_PATTERN_CHARS: usize = 512;

/// Linear-time glob matcher supporting `*`, `?`, `**`, and bounded `{a,b,c}` brace groups on `/` paths.
/// Caps brace expansion at 16 variants and uses DP to prevent exponential backtracking or OOM DoS.
pub fn matches_glob_pattern(pattern: &str, rel_path: &str) -> bool {
    let norm_pat = pattern.replace('\\', "/");
    if norm_pat.chars().count() > MAX_GLOB_PATTERN_CHARS {
        return false;
    }
    let norm_path = rel_path.replace('\\', "/");
    let text_chars: Vec<char> = norm_path.chars().collect();
    for expanded in expand_braces_bounded(&norm_pat, MAX_BRACE_EXPANSIONS) {
        let pat_chars: Vec<char> = expanded.chars().collect();
        if glob_match_dp(&pat_chars, &text_chars) {
            return true;
        }
    }
    false
}

fn expand_braces_bounded(pattern: &str, max_results: usize) -> Vec<String> {
    let mut current = vec![pattern.to_string()];
    loop {
        let mut next = Vec::new();
        let mut expanded_any = false;
        for item in &current {
            if let Some(open) = item.find('{') {
                if let Some(rel_close) = item[open + 1..].find('}') {
                    let close = open + 1 + rel_close;
                    let prefix = &item[..open];
                    let suffix = &item[close + 1..];
                    expanded_any = true;
                    for part in item[open + 1..close].split(',') {
                        if next.len() >= max_results {
                            // Fail-closed on pathological brace bombs exceeding expansion cap.
                            return Vec::new();
                        }
                        next.push(format!("{prefix}{part}{suffix}"));
                    }
                    continue;
                }
            }
            if next.len() >= max_results {
                return Vec::new();
            }
            next.push(item.clone());
        }
        if !expanded_any {
            return current;
        }
        current = next;
    }
}

#[derive(Clone, Copy)]
enum GlobTok {
    Literal(char),
    AnySingleNonSlash,
    StarNonSlash,
    DoubleStar,
    DoubleStarSlash,
}

fn tokenize_glob(pat: &[char]) -> Vec<GlobTok> {
    let mut toks = Vec::with_capacity(pat.len());
    let mut i = 0;
    while i < pat.len() {
        if pat[i] == '*' {
            if i + 1 < pat.len() && pat[i + 1] == '*' {
                if i + 2 < pat.len() && pat[i + 2] == '/' {
                    toks.push(GlobTok::DoubleStarSlash);
                    i += 3;
                } else {
                    toks.push(GlobTok::DoubleStar);
                    i += 2;
                }
            } else {
                toks.push(GlobTok::StarNonSlash);
                i += 1;
            }
        } else if pat[i] == '?' {
            toks.push(GlobTok::AnySingleNonSlash);
            i += 1;
        } else {
            toks.push(GlobTok::Literal(pat[i]));
            i += 1;
        }
    }
    toks
}

/// $O(|pat| \cdot |text|)$ DP matcher — immune to catastrophic backtracking on `**/**/...`.
fn glob_match_dp(pat: &[char], text: &[char]) -> bool {
    let toks = tokenize_glob(pat);
    let m = toks.len();
    let n = text.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;

    for tok in toks.iter().take(m) {
        let mut next = vec![false; n + 1];
        match *tok {
            GlobTok::Literal(c) => {
                for j in 0..n {
                    if dp[j] && text[j] == c {
                        next[j + 1] = true;
                    }
                }
            }
            GlobTok::AnySingleNonSlash => {
                for j in 0..n {
                    if dp[j] && text[j] != '/' {
                        next[j + 1] = true;
                    }
                }
            }
            GlobTok::StarNonSlash => {
                let mut active = false;
                for j in 0..=n {
                    if dp[j] {
                        active = true;
                    }
                    if active {
                        next[j] = true;
                    }
                    if j < n && text[j] == '/' {
                        active = false;
                    }
                }
            }
            GlobTok::DoubleStar => {
                let mut active = false;
                for j in 0..=n {
                    if dp[j] {
                        active = true;
                    }
                    if active {
                        next[j] = true;
                    }
                }
            }
            GlobTok::DoubleStarSlash => {
                // Matches zero directories (`dp[j] -> next[j]`) OR any prefix ending in `/`.
                let mut seen_any = false;
                for j in 0..=n {
                    if dp[j] {
                        next[j] = true;
                        seen_any = true;
                    }
                    if seen_any && j > 0 && text[j - 1] == '/' {
                        next[j] = true;
                    }
                }
            }
        }
        dp = next;
    }
    dp[n]
}

/// Formats `content` using the project's configured stdin/stdout formatter when `rel_path`
/// matches one of `config.include` (or returns `FormatResult::Skipped`).
pub fn format_editor_text(
    worktree_path: &Path,
    rel_path: &str,
    content: &str,
    config: &EditorFormatterConfig,
) -> WorkspaceResult<FormatResult> {
    if config.command.trim().is_empty() {
        return Ok(FormatResult::Skipped);
    }
    if content.len() > MAX_FORMAT_BYTES {
        return Err(WorkspaceError::Formatter("file exceeds 4 MiB formatter limit".into()));
    }

    let norm_rel = rel_path.replace('\\', "/");
    if !config.include.is_empty()
        && !config
            .include
            .iter()
            .any(|g| matches_glob_pattern(g, &norm_rel))
    {
        return Ok(FormatResult::Skipped);
    }

    let resolved_path = open_contained_file_path(worktree_path, &norm_rel)?;
    let abs_str = resolved_path.to_string_lossy().into_owned();
    let argv = build_formatter_argv(&config.command, &abs_str, &norm_rel, cfg!(windows))?;

    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..])
        .current_dir(worktree_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| WorkspaceError::Formatter(format!("failed to spawn '{}': {e}", argv[0])))?;

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_handle = stdout_pipe.map(|mut out| {
        std::thread::spawn(move || read_capped_and_drain(&mut out, MAX_FORMAT_BYTES + 1))
    });
    let stderr_handle = stderr_pipe.map(|mut err| {
        std::thread::spawn(move || read_capped_and_drain(&mut err, 4096))
    });

    if let Some(mut stdin) = child.stdin.take() {
        let content_bytes = content.as_bytes().to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&content_bytes);
        });
    }

    let deadline = Instant::now() + DEFAULT_FORMAT_TIMEOUT;
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(WorkspaceError::Formatter("formatter timed out after 8s".into()));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    };

    let stdout_buf = stdout_handle
        .and_then(|h| h.join().ok())
        .transpose()?
        .unwrap_or_default();
    let stderr_buf = stderr_handle
        .and_then(|h| h.join().ok())
        .transpose()?
        .unwrap_or_default();

    if !status.success() {
        let msg = String::from_utf8_lossy(&stderr_buf).trim().to_string();
        return Err(WorkspaceError::Formatter(format!(
            "formatter exited with {}: {}",
            status.code().unwrap_or(-1),
            if msg.is_empty() { "unknown error" } else { &msg }
        )));
    }
    if stdout_buf.len() > MAX_FORMAT_BYTES {
        return Err(WorkspaceError::Formatter(
            "formatter output exceeded 4 MiB limit".into(),
        ));
    }
    let formatted = String::from_utf8_lossy(&stdout_buf).into_owned();
    Ok(FormatResult::Formatted { text: formatted })
}

fn read_capped_and_drain(reader: &mut impl Read, cap: usize) -> std::io::Result<Vec<u8>> {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = reader.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        if kept.len() < cap {
            let take = (cap - kept.len()).min(n);
            kept.extend_from_slice(&chunk[..take]);
        }
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_builder_refuses_write_flags_and_preserves_path_literals() {
        assert!(build_formatter_argv("prettier --write ${file}", "a.ts", "a.ts", false).is_err());
        assert!(build_formatter_argv("prettier -w ${file}", "a.ts", "a.ts", false).is_err());

        let argv = build_formatter_argv(
            "prettier --stdin-filepath \"${relativeFile}\"",
            "/repo/my file;rm.ts",
            "src/my file;rm.ts",
            false,
        )
        .unwrap();
        assert_eq!(
            argv,
            vec![
                "prettier",
                "--stdin-filepath",
                "src/my file;rm.ts",
            ]
        );
    }

    #[test]
    fn glob_matcher_supports_double_star_and_braces() {
        assert!(matches_glob_pattern(
            "**/*.{ts,tsx,rs}",
            "crates/orca-daemon/src/main.rs"
        ));
        assert!(matches_glob_pattern("**/*.{ts,tsx,rs}", "app.tsx"));
        assert!(!matches_glob_pattern("**/*.{ts,tsx,rs}", "README.md"));
        assert!(!matches_glob_pattern("*.ts", "src/app.ts"));
    }

    #[test]
    fn glob_matcher_bounds_pathological_braces_and_stars() {
        let start = std::time::Instant::now();
        let brace_bomb = "{a,b}".repeat(28);
        assert!(!matches_glob_pattern(&brace_bomb, "aaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
        let star_bomb = format!("{}z", "*a".repeat(30));
        let text = "a".repeat(80);
        assert!(!matches_glob_pattern(&star_bomb, &text));
        assert!(
            start.elapsed() < std::time::Duration::from_millis(200),
            "bounded glob matcher must finish in <200ms"
        );
    }
}
