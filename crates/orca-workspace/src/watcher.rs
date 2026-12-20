use crate::git_ops::resolve_git_dirs;
use crate::WorkspaceResult;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const DEFAULT_WATCHER_DEBOUNCE_MS: u64 = 250;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitChangeEvent {
    pub worktree_id: String,
    pub path: PathBuf,
    pub timestamp_ms: i64,
}

/// Watches both the per-worktree gitdir (`HEAD`, `index`) and the shared commondir (`refs`),
/// debouncing bursts of filesystem events into clean change notifications.
pub struct GitCommonWatcher {
    _watcher: RecommendedWatcher,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Ignore read-only access events and transient `.lock` files (`index.lock`, `HEAD.lock`)
/// so read-only git probes never trigger a watcher feedback loop.
fn is_relevant_git_event(ev: &Event) -> bool {
    match ev.kind {
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) => {}
        _ => return false,
    }
    if ev.paths.is_empty() {
        return true;
    }
    ev.paths.iter().any(|p| {
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        !name.ends_with(".lock")
    })
}

impl GitCommonWatcher {
    pub fn start(worktree_path: &Path, tx: Sender<String>) -> WorkspaceResult<Self> {
        let wt_id = worktree_path.to_string_lossy().into_owned();
        let (ev_tx, ev_rx) = mpsc::channel::<GitChangeEvent>();
        let watcher = Self::start_debounced(
            wt_id,
            worktree_path,
            DEFAULT_WATCHER_DEBOUNCE_MS,
            ev_tx,
        )?;
        std::thread::spawn(move || {
            while let Ok(ev) = ev_rx.recv() {
                if tx.send(ev.worktree_id).is_err() {
                    break;
                }
            }
        });
        Ok(watcher)
    }

    pub fn start_debounced(
        worktree_id: String,
        worktree_path: &Path,
        debounce_ms: u64,
        tx: Sender<GitChangeEvent>,
    ) -> WorkspaceResult<Self> {
        let dirs = resolve_git_dirs(worktree_path)?;
        let (raw_tx, raw_rx) = mpsc::channel::<()>();

        let mut watcher = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            if let Ok(ev) = res {
                if is_relevant_git_event(&ev) {
                    let _ = raw_tx.send(());
                }
            }
        })
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;

        watcher
            .watch(&dirs.git_dir, RecursiveMode::NonRecursive)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;

        let refs_dir = dirs.common_dir.join("refs");
        if refs_dir.exists() {
            let _ = watcher.watch(&refs_dir, RecursiveMode::Recursive);
        }

        let wt_path = worktree_path.to_path_buf();
        let debounce = Duration::from_millis(debounce_ms.max(10));
        std::thread::spawn(move || {
            loop {
                match raw_rx.recv() {
                    Ok(()) => {
                        // Drain burst until quiet for `debounce`.
                        loop {
                            match raw_rx.recv_timeout(debounce) {
                                Ok(()) => continue,
                                Err(RecvTimeoutError::Timeout) => break,
                                Err(RecvTimeoutError::Disconnected) => return,
                            }
                        }
                        let ev = GitChangeEvent {
                            worktree_id: worktree_id.clone(),
                            path: wt_path.clone(),
                            timestamp_ms: now_ms(),
                        };
                        if tx.send(ev).is_err() {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
        });

        Ok(Self { _watcher: watcher })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_ops::run_git;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn debounced_watcher_coalesces_git_dir_changes() {
        let dir = tempdir().unwrap();
        run_git(dir.path(), &["init", "-b", "main"]).unwrap();
        run_git(dir.path(), &["config", "user.email", "test@orca.local"]).unwrap();
        run_git(dir.path(), &["config", "user.name", "Orca Test"]).unwrap();
        fs::write(dir.path().join("a.txt"), "1\n").unwrap();
        run_git(dir.path(), &["add", "a.txt"]).unwrap();
        run_git(dir.path(), &["commit", "-m", "init"]).unwrap();

        let (tx, rx) = mpsc::channel();
        let _watcher =
            GitCommonWatcher::start_debounced("wt-watch".into(), dir.path(), 100, tx).unwrap();

        // Trigger a git index update so git_dir changes.
        fs::write(dir.path().join("b.txt"), "2\n").unwrap();
        run_git(dir.path(), &["add", "b.txt"]).unwrap();

        let ev = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("expected debounced GitChangeEvent");
        assert_eq!(ev.worktree_id, "wt-watch");
    }
}
