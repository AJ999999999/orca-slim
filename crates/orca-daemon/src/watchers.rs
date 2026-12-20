use crate::events::EventBus;
use chrono::Utc;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use orca_protocol::{
    DaemonNotification, FsChangedNotification, GitChangedNotification, WorktreeKind,
};
use orca_storage::CoreDb;
use orca_workspace::fs_ops::SelfWriteRegistry;
use orca_workspace::git_diff::{git_status, GitStatusReport};
use orca_workspace::watcher::{GitChangeEvent, GitCommonWatcher, DEFAULT_WATCHER_DEBOUNCE_MS};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use tokio::sync::Mutex;
use tracing::{debug, info};

/// Computes the count of unique dirty/untracked/conflicted paths in a `GitStatusReport`.
fn count_dirty_paths(report: &GitStatusReport) -> usize {
    let mut paths: HashSet<&str> = HashSet::new();
    for entry in &report.staged {
        paths.insert(entry.path.as_str());
    }
    for entry in &report.unstaged {
        paths.insert(entry.path.as_str());
    }
    for entry in &report.conflicted {
        paths.insert(entry.path.as_str());
    }
    for entry in &report.untracked {
        paths.insert(entry.as_str());
    }
    paths.len()
}

/// Publishes a `git.changed` notification onto `EventBus` from an already-computed `GitStatusReport`.
pub fn publish_git_changed_from_report(
    event_bus: &EventBus,
    worktree_path: &str,
    report: &GitStatusReport,
) {
    event_bus.publish(DaemonNotification::GitChanged(GitChangedNotification {
        worktree_id: report.worktree_id.clone(),
        path: worktree_path.to_string(),
        branch: report.branch.clone(),
        dirty_count: count_dirty_paths(report),
        ahead: report.ahead,
        behind: report.behind,
        timestamp: Utc::now().timestamp_millis(),
    }));
}

/// Queries fresh `git_status` for a worktree (blocking) and publishes `git.changed` onto `EventBus`.
pub fn publish_git_changed_for_worktree(
    event_bus: &EventBus,
    worktree_id: &str,
    worktree_path: &Path,
) {
    let path_str = worktree_path.to_string_lossy().into_owned();
    match git_status(worktree_id, worktree_path) {
        Ok(report) => publish_git_changed_from_report(event_bus, &path_str, &report),
        Err(e) => {
            debug!("git_status fallback for git.changed on {worktree_id}: {e}");
            event_bus.publish(DaemonNotification::GitChanged(GitChangedNotification {
                worktree_id: worktree_id.to_string(),
                path: path_str,
                branch: None,
                dirty_count: 0,
                ahead: 0,
                behind: 0,
                timestamp: Utc::now().timestamp_millis(),
            }));
        }
    }
}

/// Manages active `GitCommonWatcher` instances keyed by `worktree_id` and bridges debounced
/// filesystem/git events into `DaemonNotification::GitChanged` broadcasts on `EventBus`.
pub struct WorktreeWatcherRegistry {
    watchers: Mutex<HashMap<String, GitCommonWatcher>>,
    fs_watchers: Mutex<HashMap<String, RecommendedWatcher>>,
}

impl Default for WorktreeWatcherRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl WorktreeWatcherRegistry {
    pub fn new() -> Self {
        Self {
            watchers: Mutex::new(HashMap::new()),
            fs_watchers: Mutex::new(HashMap::new()),
        }
    }

    /// Watches the working tree for external file edits, suppressing daemon self-writes
    /// via `SelfWriteRegistry` and ignoring noisy build directories / temp files.
    pub async fn watch_worktree_fs(
        &self,
        worktree_id: String,
        worktree_path: PathBuf,
        event_bus: EventBus,
        self_writes: Arc<SelfWriteRegistry>,
    ) -> bool {
        let mut guard = self.fs_watchers.lock().await;
        if guard.contains_key(&worktree_id) {
            return false;
        }
        let Ok(canonical_root) = std::fs::canonicalize(&worktree_path) else {
            return false;
        };
        let (raw_tx, raw_rx) = mpsc::channel::<Vec<String>>();
        let root_for_cb = canonical_root.clone();
        let watcher_res = notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
            let Ok(ev) = res else { return };
            match ev.kind {
                EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_) => {}
                _ => return,
            }
            let mut rels = Vec::new();
            for p in ev.paths {
                let Some(rel) = p
                    .strip_prefix(&root_for_cb)
                    .ok()
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                else {
                    continue;
                };
                if rel.is_empty()
                    || rel.starts_with(".git/")
                    || rel == ".git"
                    || rel.starts_with("node_modules/")
                    || rel.starts_with("target/")
                    || rel.starts_with("dist/")
                    || rel.contains("/.orca-tmp-")
                    || rel.starts_with(".orca-tmp-")
                {
                    continue;
                }
                rels.push(rel);
            }
            if !rels.is_empty() {
                let _ = raw_tx.send(rels);
            }
        });
        let Ok(mut watcher) = watcher_res else {
            return false;
        };
        if watcher
            .watch(&canonical_root, RecursiveMode::Recursive)
            .is_err()
        {
            return false;
        }
        let wt_id = worktree_id.clone();
        std::thread::spawn(move || {
            let debounce = Duration::from_millis(180);
            let mut batch: HashSet<String> = HashSet::new();
            loop {
                match raw_rx.recv() {
                    Ok(paths) => {
                        batch.extend(paths);
                        loop {
                            match raw_rx.recv_timeout(debounce) {
                                Ok(more) => batch.extend(more),
                                Err(mpsc::RecvTimeoutError::Timeout) => break,
                                Err(mpsc::RecvTimeoutError::Disconnected) => return,
                            }
                        }
                        let external: Vec<String> = batch
                            .drain()
                            .filter(|rel| !self_writes.is_recent_self_write(&wt_id, rel))
                            .collect();
                        if !external.is_empty() {
                            event_bus.publish(DaemonNotification::FsChanged(
                                FsChangedNotification {
                                    worktree_id: wt_id.clone(),
                                    paths: external,
                                    timestamp: Utc::now().timestamp_millis(),
                                },
                            ));
                        }
                    }
                    Err(_) => return,
                }
            }
        });
        guard.insert(worktree_id, watcher);
        true
    }

    pub async fn watch_worktree(
        &self,
        worktree_id: String,
        worktree_path: PathBuf,
        event_bus: EventBus,
    ) -> bool {
        self.watch_worktree_with_debounce(
            worktree_id,
            worktree_path,
            DEFAULT_WATCHER_DEBOUNCE_MS,
            event_bus,
        )
        .await
    }

    pub async fn watch_worktree_with_debounce(
        &self,
        worktree_id: String,
        worktree_path: PathBuf,
        debounce_ms: u64,
        event_bus: EventBus,
    ) -> bool {
        let mut guard = self.watchers.lock().await;
        if guard.contains_key(&worktree_id) {
            return false;
        }
        let (ev_tx, ev_rx) = mpsc::channel::<GitChangeEvent>();
        let watcher = match GitCommonWatcher::start_debounced(
            worktree_id.clone(),
            &worktree_path,
            debounce_ms,
            ev_tx,
        ) {
            Ok(w) => w,
            Err(e) => {
                debug!("skipping git watcher for {worktree_id}: {e}");
                return false;
            }
        };

        std::thread::spawn(move || {
            while let Ok(ev) = ev_rx.recv() {
                publish_git_changed_for_worktree(&event_bus, &ev.worktree_id, &ev.path);
            }
        });

        guard.insert(worktree_id, watcher);
        true
    }

    pub async fn unwatch_worktree(&self, worktree_id: &str) -> bool {
        self.fs_watchers.lock().await.remove(worktree_id);
        self.watchers.lock().await.remove(worktree_id).is_some()
    }

    pub async fn stop_all(&self) {
        self.fs_watchers.lock().await.clear();
        self.watchers.lock().await.clear();
    }

    /// Starts watchers for all active (non-archived) git worktrees persisted in `CoreDb`.
    pub async fn watch_all_registered(&self, core_db: &CoreDb, event_bus: EventBus) -> usize {
        let Ok(worktrees) = core_db.list_worktrees(None) else {
            return 0;
        };
        let mut started = 0;
        for wt in worktrees {
            if wt.archived_at.is_some() || wt.kind != WorktreeKind::GitWorktree {
                continue;
            }
            if self
                .watch_worktree(wt.id, PathBuf::from(wt.path), event_bus.clone())
                .await
            {
                started += 1;
            }
        }
        if started > 0 {
            info!("started git watcher(s) for {started} registered worktree(s)");
        }
        started
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orca_workspace::git_ops::run_git;
    use std::fs;
    use std::time::Duration;
    use tempfile::tempdir;

    #[tokio::test]
    async fn registry_watches_git_worktree_and_emits_git_changed_on_event_bus() {
        let dir = tempdir().unwrap();
        let repo = dir.path();
        run_git(repo, &["init", "-b", "main"]).unwrap();
        run_git(repo, &["config", "user.email", "test@orca.local"]).unwrap();
        run_git(repo, &["config", "user.name", "Orca Test"]).unwrap();
        fs::write(repo.join("a.txt"), "v1\n").unwrap();
        run_git(repo, &["add", "a.txt"]).unwrap();
        run_git(repo, &["commit", "-m", "init"]).unwrap();

        let bus = EventBus::new();
        let mut rx = bus.subscribe();
        let registry = WorktreeWatcherRegistry::new();

        assert!(
            registry
                .watch_worktree_with_debounce(
                    "wt-live".into(),
                    repo.to_path_buf(),
                    80,
                    bus.clone(),
                )
                .await
        );
        // Second call for the same worktree_id is idempotent.
        assert!(
            !registry
                .watch_worktree_with_debounce(
                    "wt-live".into(),
                    repo.to_path_buf(),
                    80,
                    bus.clone(),
                )
                .await
        );

        fs::write(repo.join("b.txt"), "hello\n").unwrap();
        run_git(repo, &["add", "b.txt"]).unwrap();

        let notif = tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if let Ok(DaemonNotification::GitChanged(gc)) = rx.recv().await {
                    if gc.worktree_id == "wt-live" {
                        return gc;
                    }
                }
            }
        })
        .await
        .expect("timed out waiting for git.changed notification");

        assert_eq!(notif.branch.as_deref(), Some("main"));
        assert!(notif.dirty_count >= 1);
        assert!(registry.unwatch_worktree("wt-live").await);
    }
}
