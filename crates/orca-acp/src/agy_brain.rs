use crate::transport::AcpEvent;
use crate::{AcpError, AcpResult};
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

const DEBOUNCE_WINDOW: Duration = Duration::from_millis(200);

/// Resolves the Antigravity `brain/` directory (`$AGY_BRAIN_DIR` or `~/.gemini/antigravity/brain`).
pub fn default_agy_brain_dir() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("AGY_BRAIN_DIR") {
        if !custom.trim().is_empty() {
            return Some(PathBuf::from(custom));
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    Some(
        PathBuf::from(home)
            .join(".gemini")
            .join("antigravity")
            .join("brain"),
    )
}

/// Watches `<brain_dir>/<native_session_id>/` with 200ms debouncing and emits
/// `AcpEvent::ChildSessionEvent` on artifact/task/status updates.
/// Dropping this handle stops both the filesystem watcher and debounce task.
pub struct AgyBrainObserver {
    _watcher: RecommendedWatcher,
    task: JoinHandle<()>,
}

impl Drop for AgyBrainObserver {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl AgyBrainObserver {
    pub fn start_default(
        native_session_id: String,
        events_tx: mpsc::UnboundedSender<AcpEvent>,
    ) -> AcpResult<Option<Self>> {
        let Some(root) = default_agy_brain_dir() else {
            return Ok(None);
        };
        if !root.exists() {
            let _ = std::fs::create_dir_all(&root);
        }
        Self::start(root, native_session_id, events_tx).map(Some)
    }

    pub fn start(
        brain_dir: PathBuf,
        native_session_id: String,
        events_tx: mpsc::UnboundedSender<AcpEvent>,
    ) -> AcpResult<Self> {
        let target_dir = brain_dir.join(&native_session_id);
        let watch_root = if target_dir.exists() {
            target_dir.clone()
        } else {
            let _ = std::fs::create_dir_all(&target_dir);
            target_dir.clone()
        };

        let (raw_tx, mut raw_rx) = mpsc::unbounded_channel::<PathBuf>();
        let target_prefix = target_dir.clone();

        let mut watcher = RecommendedWatcher::new(
            move |res: notify::Result<Event>| {
                if let Ok(event) = res {
                    for path in event.paths {
                        if path.starts_with(&target_prefix) && path != target_prefix {
                            let _ = raw_tx.send(path);
                        }
                    }
                }
            },
            Config::default(),
        )
        .map_err(|e| AcpError::Protocol(format!("failed to create agy brain watcher: {e}")))?;

        watcher
            .watch(&watch_root, RecursiveMode::Recursive)
            .map_err(|e| AcpError::Protocol(format!("failed to watch agy brain dir: {e}")))?;

        let child_id = native_session_id;
        let task = tokio::spawn(async move {
            let mut pending: HashMap<PathBuf, tokio::time::Instant> = HashMap::new();
            let mut tick = tokio::time::interval(Duration::from_millis(50));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                tokio::select! {
                    maybe_path = raw_rx.recv() => {
                        match maybe_path {
                            Some(path) => {
                                pending.insert(path, tokio::time::Instant::now());
                            }
                            None => break,
                        }
                    }
                    _ = tick.tick() => {
                        if pending.is_empty() {
                            continue;
                        }
                        let now = tokio::time::Instant::now();
                        let ready: Vec<PathBuf> = pending
                            .iter()
                            .filter_map(|(p, ts)| {
                                if now.duration_since(*ts) >= DEBOUNCE_WINDOW {
                                    Some(p.clone())
                                } else {
                                    None
                                }
                            })
                            .collect();
                        for path in ready {
                            pending.remove(&path);
                            if path.is_dir() {
                                continue;
                            }
                            let (kind, summary) = classify_brain_path(&path);
                            let _ = events_tx.send(AcpEvent::ChildSessionEvent {
                                child_id: child_id.clone(),
                                kind: kind.to_string(),
                                path: Some(path.to_string_lossy().into_owned()),
                                summary,
                            });
                        }
                    }
                }
            }
        });

        Ok(Self {
            _watcher: watcher,
            task,
        })
    }
}

fn classify_brain_path(path: &Path) -> (&'static str, String) {
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();

    if fname.eq_ignore_ascii_case("task.md") || fname.contains("step") {
        ("step", format!("Updated task/step file: {fname}"))
    } else if ext == "json" || fname.contains("status") {
        ("status", format!("Updated status file: {fname}"))
    } else {
        ("artifact", format!("Updated artifact: {fname}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[tokio::test]
    async fn agy_brain_observer_emits_child_session_event_on_file_change() {
        let dir = tempdir().unwrap();
        let native_id = "agy-sess-77".to_string();
        let (tx, mut rx) = mpsc::unbounded_channel();

        let observer = AgyBrainObserver::start(dir.path().to_path_buf(), native_id.clone(), tx)
            .expect("observer starts");

        let artifact = dir.path().join(&native_id).join("walkthrough.md");
        tokio::time::sleep(Duration::from_millis(100)).await;
        std::fs::write(&artifact, "# Walkthrough\nAll checks passed.\n").unwrap();

        let received = tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(ev) = rx.recv().await {
                if let AcpEvent::ChildSessionEvent {
                    child_id,
                    kind,
                    path,
                    ..
                } = ev
                {
                    if child_id == native_id && kind == "artifact" {
                        return Some((child_id, kind, path));
                    }
                }
            }
            None
        })
        .await
        .expect("timed out waiting for ChildSessionEvent")
        .expect("expected ChildSessionEvent");

        assert_eq!(received.0, "agy-sess-77");
        assert_eq!(received.1, "artifact");
        assert!(received
            .2
            .as_deref()
            .unwrap_or_default()
            .ends_with("walkthrough.md"));

        drop(observer);
    }
}
