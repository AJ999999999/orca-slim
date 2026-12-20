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

/// Simple glob matcher supporting `*`, `?`, `**`, and `{a,b,c}` brace groups on `/` paths.
pub fn matches_glob_pattern(pattern: &str, rel_path: &str) -> bool {
    let norm_path = rel_path.replace('\\', "/");
    for expanded in expand_braces(&pattern.replace('\\', "/")) {
        if glob_match_chars(
            &expanded.chars().collect::<Vec<_>>(),
            &norm_path.chars().collect::<Vec<_>>(),
        ) {
            return true;
        }
    }
    false
}

fn expand_braces(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.to_string()];
    };
    let Some(rel_close) = pattern[open + 1..].find('}') else {
        return vec![pattern.to_string()];
    };
    let close = open + 1 + rel_close;
    let prefix = &pattern[..open];
    let suffix = &pattern[close + 1..];
    let mut out = Vec::new();
    for part in pattern[open + 1..close].split(',') {
        for tail in expand_braces(suffix) {
            out.push(format!("{prefix}{part}{tail}"));
        }
    }
    out
}

fn glob_match_chars(pat: &[char], text: &[char]) -> bool {
    if pat.is_empty() {
        return text.is_empty();
    }
    if pat[0] == '*' {
        if pat.len() >= 2 && pat[1] == '*' {
            let rest = if pat.len() >= 3 && pat[2] == '/' {
                &pat[3..]
            } else {
                &pat[2..]
            };
            // `**/` matches zero directories OR consumes one or more path characters.
            return (0..=text.len()).any(|skip| {
                (skip == 0 || text[skip - 1] == '/' || rest.as_ptr() == pat[2..].as_ptr())
                    && glob_match_chars(rest, &text[skip..])
            });
        }
        // Single `*` matches zero or more non-`/` characters.
        for skip in 0..=text.len() {
            if glob_match_chars(&pat[1..], &text[skip..]) {
                return true;
            }
            if skip < text.len() && text[skip] == '/' {
                break;
            }
        }
        return false;
    }
    if text.is_empty() {
        return false;
    }
    if (pat[0] == '?' && text[0] != '/') || pat[0] == text[0] {
        return glob_match_chars(&pat[1..], &text[1..]);
    }
    false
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
}
