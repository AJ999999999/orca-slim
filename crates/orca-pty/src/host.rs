use crate::scrollback::{write_scrollback_checkpoint, ScrollbackCheckpoint};
use crate::{PtyError, PtyResult};
use chrono::Utc;
use orca_protocol::{PtyOutputNotification, PtySessionInfo, PtySnapshot};
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;
use uuid::Uuid;

pub const DEFAULT_RING_BUFFER_BYTES: usize = 512 * 1024;
pub const DEFAULT_VT_SCROLLBACK_ROWS: usize = 1000;
pub const PTY_COALESCE_INTERVAL: Duration = Duration::from_millis(16);
pub const PTY_COALESCE_MAX_BYTES: usize = 16 * 1024;
pub const PTY_BROADCAST_CAPACITY: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Osc133Kind {
    PromptStart,
    CommandStart,
    CommandExecuted,
    CommandFinished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Osc133Event {
    pub kind: Osc133Kind,
    pub exit_code: Option<i32>,
}

/// Extract OSC 133 shell integration markers (`\x1b]133;A|B|C|D[;exit]\x07|\x1b\\`).
pub fn extract_osc133_markers(chunk: &[u8]) -> Vec<Osc133Event> {
    let mut events = Vec::new();
    let mut i = 0;
    while i + 6 <= chunk.len() {
        if chunk[i] == 0x1b && chunk[i + 1] == b']' && chunk[i + 2..].starts_with(b"133;") {
            let payload_start = i + 6;
            let mut end = None;
            let mut next_i = payload_start;
            let mut j = payload_start;
            while j < chunk.len() {
                if chunk[j] == 0x07 {
                    end = Some(j);
                    next_i = j + 1;
                    break;
                }
                if chunk[j] == 0x1b && j + 1 < chunk.len() && chunk[j + 1] == b'\\' {
                    end = Some(j);
                    next_i = j + 2;
                    break;
                }
                if j - payload_start > 128 {
                    break;
                }
                j += 1;
            }
            if let Some(payload_end) = end {
                let payload = String::from_utf8_lossy(&chunk[payload_start..payload_end]);
                let mut parts = payload.split(';');
                if let Some(tag) = parts.next() {
                    match tag {
                        "A" => events.push(Osc133Event {
                            kind: Osc133Kind::PromptStart,
                            exit_code: None,
                        }),
                        "B" => events.push(Osc133Event {
                            kind: Osc133Kind::CommandStart,
                            exit_code: None,
                        }),
                        "C" => events.push(Osc133Event {
                            kind: Osc133Kind::CommandExecuted,
                            exit_code: None,
                        }),
                        "D" => {
                            let exit_code = parts.next().and_then(|s| s.trim().parse::<i32>().ok());
                            events.push(Osc133Event {
                                kind: Osc133Kind::CommandFinished,
                                exit_code,
                            });
                        }
                        _ => {}
                    }
                }
                i = next_i;
                continue;
            }
        }
        i += 1;
    }
    events
}

#[derive(Debug, Clone)]
pub struct SpawnPtyOptions {
    pub worktree_id: Option<String>,
    pub cwd: PathBuf,
    pub shell: Option<String>,
    pub args: Vec<String>,
    pub cols: u16,
    pub rows: u16,
}

struct PtySharedState {
    parser: vt100::Parser,
    ring: VecDeque<u8>,
    cols: u16,
    rows: u16,
    exited: bool,
    exit_code: Option<u32>,
}

struct ManagedPty {
    id: String,
    worktree_id: Option<String>,
    cwd: String,
    shell: String,
    created_at: i64,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    child: Mutex<Box<dyn portable_pty::Child + Send + Sync>>,
    state: Arc<Mutex<PtySharedState>>,
}

pub struct PtyHost {
    scrollback_dir: PathBuf,
    sessions: Mutex<HashMap<String, Arc<ManagedPty>>>,
    output_tx: broadcast::Sender<PtyOutputNotification>,
}

impl PtyHost {
    pub fn new(scrollback_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&scrollback_dir);
        let (output_tx, _) = broadcast::channel(PTY_BROADCAST_CAPACITY);
        Self {
            scrollback_dir,
            sessions: Mutex::new(HashMap::new()),
            output_tx,
        }
    }

    /// Subscribe to coalesced (16ms / 16 KiB) `pty.output` notifications.
    /// Slow subscribers lag/drop frames rather than stalling PTY readers.
    pub fn subscribe_output(&self) -> broadcast::Receiver<PtyOutputNotification> {
        self.output_tx.subscribe()
    }

    pub fn spawn(&self, opts: SpawnPtyOptions) -> PtyResult<PtySessionInfo> {
        let pty_system = native_pty_system();
        let cols = opts.cols.max(20);
        let rows = opts.rows.max(5);
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| PtyError::Backend(e.to_string()))?;

        let shell = opts.shell.unwrap_or_else(default_shell);
        let mut cmd = build_pty_command(&shell, &opts.args);
        cmd.cwd(&opts.cwd);

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| PtyError::Backend(e.to_string()))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| PtyError::Backend(e.to_string()))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| PtyError::Backend(e.to_string()))?;

        let id = Uuid::new_v4().to_string();
        let created_at = Utc::now().timestamp_millis();
        let state = Arc::new(Mutex::new(PtySharedState {
            parser: vt100::Parser::new(rows, cols, DEFAULT_VT_SCROLLBACK_ROWS),
            ring: VecDeque::with_capacity(16 * 1024),
            cols,
            rows,
            exited: false,
            exit_code: None,
        }));

        // Coalescer thread batches raw chunks into 16ms / 16 KiB broadcast frames
        // so blocking `reader.read` never delays flushes and slow subscribers never stall reads.
        let (chunk_tx, chunk_rx) = mpsc::channel::<Vec<u8>>();
        let coal_state = Arc::clone(&state);
        let coal_tx = self.output_tx.clone();
        let coal_id = id.clone();
        std::thread::Builder::new()
            .name(format!("pty-coal-{}", &id[..8]))
            .spawn(move || {
                run_coalescer(coal_id, chunk_rx, coal_state, coal_tx);
            })
            .map_err(PtyError::Io)?;

        let reader_state = Arc::clone(&state);
        let sb_path = self.scrollback_dir.join(format!("{id}.bin"));
        std::thread::Builder::new()
            .name(format!("pty-read-{}", &id[..8]))
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let chunk = &buf[..n];
                            {
                                let mut st = reader_state.lock().expect("pty state poisoned");
                                st.parser.process(chunk);
                                for &b in chunk {
                                    if st.ring.len() >= DEFAULT_RING_BUFFER_BYTES {
                                        st.ring.pop_front();
                                    }
                                    st.ring.push_back(b);
                                }
                            }
                            let _ = chunk_tx.send(chunk.to_vec());
                        }
                        Err(_) => break,
                    }
                }
                let checkpoint = {
                    let mut st = reader_state.lock().expect("pty state poisoned");
                    st.exited = true;
                    ScrollbackCheckpoint {
                        cols: st.cols,
                        rows: st.rows,
                        raw_ansi: st.ring.iter().copied().collect(),
                    }
                };
                let _ = write_scrollback_checkpoint(&sb_path, &checkpoint);
                // Dropping chunk_tx signals coalescer to flush remaining bytes + exited=true.
                drop(chunk_tx);
            })
            .map_err(PtyError::Io)?;

        let info = PtySessionInfo {
            id: id.clone(),
            worktree_id: opts.worktree_id.clone(),
            cwd: opts.cwd.to_string_lossy().into_owned(),
            shell: shell.clone(),
            cols,
            rows,
            exited: false,
            exit_code: None,
            created_at,
        };

        let managed = Arc::new(ManagedPty {
            id: id.clone(),
            worktree_id: opts.worktree_id,
            cwd: info.cwd.clone(),
            shell,
            created_at,
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            child: Mutex::new(child),
            state,
        });

        self.sessions
            .lock()
            .expect("pty sessions lock poisoned")
            .insert(id, managed);

        Ok(info)
    }

    pub fn write(&self, id: &str, data: &[u8]) -> PtyResult<()> {
        let sess = self.get(id)?;
        let mut w = sess.writer.lock().expect("pty writer lock poisoned");
        w.write_all(data)?;
        w.flush()?;
        Ok(())
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> PtyResult<()> {
        let sess = self.get(id)?;
        let cols = cols.max(20);
        let rows = rows.max(5);
        sess.master
            .lock()
            .expect("pty master lock poisoned")
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| PtyError::Backend(e.to_string()))?;
        let mut st = sess.state.lock().expect("pty state poisoned");
        st.cols = cols;
        st.rows = rows;
        st.parser.set_size(rows, cols);
        Ok(())
    }

    pub fn snapshot(&self, id: &str) -> PtyResult<PtySnapshot> {
        let sess = self.get(id)?;
        let st = sess.state.lock().expect("pty state poisoned");
        Ok(PtySnapshot {
            id: sess.id.clone(),
            cols: st.cols,
            rows: st.rows,
            screen_text: st.parser.screen().contents(),
            raw_ansi_bytes: st.ring.len(),
            exited: st.exited,
        })
    }

    pub fn kill(&self, id: &str) -> PtyResult<bool> {
        let removed = self
            .sessions
            .lock()
            .expect("pty sessions lock poisoned")
            .remove(id);
        match removed {
            Some(sess) => {
                let _ = sess.child.lock().expect("pty child lock poisoned").kill();
                Ok(true)
            }
            None => Ok(false),
        }
    }

    pub fn list(&self) -> Vec<PtySessionInfo> {
        let sessions = self.sessions.lock().expect("pty sessions lock poisoned");
        sessions
            .values()
            .map(|s| {
                let st = s.state.lock().expect("pty state poisoned");
                PtySessionInfo {
                    id: s.id.clone(),
                    worktree_id: s.worktree_id.clone(),
                    cwd: s.cwd.clone(),
                    shell: s.shell.clone(),
                    cols: st.cols,
                    rows: st.rows,
                    exited: st.exited,
                    exit_code: st.exit_code,
                    created_at: s.created_at,
                }
            })
            .collect()
    }

    pub fn active_count(&self) -> usize {
        self.sessions
            .lock()
            .expect("pty sessions lock poisoned")
            .len()
    }

    fn get(&self, id: &str) -> PtyResult<Arc<ManagedPty>> {
        self.sessions
            .lock()
            .expect("pty sessions lock poisoned")
            .get(id)
            .cloned()
            .ok_or_else(|| PtyError::NotFound(id.to_string()))
    }
}

fn run_coalescer(
    pty_id: String,
    chunk_rx: mpsc::Receiver<Vec<u8>>,
    state: Arc<Mutex<PtySharedState>>,
    output_tx: broadcast::Sender<PtyOutputNotification>,
) {
    let mut seq: u64 = 0;
    let mut pending: Vec<u8> = Vec::with_capacity(PTY_COALESCE_MAX_BYTES);
    let mut first_buffered_at: Option<Instant> = None;

    let emit = |buf: &mut Vec<u8>, seq: &mut u64, force_exited: bool| {
        if buf.is_empty() && !force_exited {
            return;
        }
        *seq += 1;
        let (cols, rows, exited, exit_code) = {
            let st = state.lock().expect("pty state poisoned");
            (st.cols, st.rows, st.exited || force_exited, st.exit_code)
        };
        let notif = PtyOutputNotification {
            pty_id: pty_id.clone(),
            seq: *seq,
            data_b64: encode_base64(buf),
            screen_text: None,
            cols,
            rows,
            exited,
            exit_code,
        };
        buf.clear();
        let _ = output_tx.send(notif);
    };

    loop {
        let recv_res = if let Some(started) = first_buffered_at {
            let remaining = PTY_COALESCE_INTERVAL.saturating_sub(started.elapsed());
            chunk_rx.recv_timeout(remaining)
        } else {
            chunk_rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };

        match recv_res {
            Ok(bytes) => {
                if first_buffered_at.is_none() {
                    first_buffered_at = Some(Instant::now());
                }
                pending.extend_from_slice(&bytes);
                if pending.len() >= PTY_COALESCE_MAX_BYTES {
                    emit(&mut pending, &mut seq, false);
                    first_buffered_at = None;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                emit(&mut pending, &mut seq, false);
                first_buffered_at = None;
            }
            Err(RecvTimeoutError::Disconnected) => {
                emit(&mut pending, &mut seq, true);
                break;
            }
        }
    }
}

/// Standard RFC 4648 Base64 encoder (zero extra crate dependency).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn build_pty_command(program: &str, args: &[String]) -> CommandBuilder {
    #[cfg(windows)]
    {
        if !args.is_empty() {
            let resolved = resolve_windows_program(program);
            let lower = resolved.to_ascii_lowercase();
            if lower.ends_with(".cmd") || lower.ends_with(".bat") {
                let mut cmd = CommandBuilder::new("cmd.exe");
                cmd.arg("/d");
                cmd.arg("/s");
                cmd.arg("/c");
                cmd.arg(&resolved);
                for a in args {
                    cmd.arg(a);
                }
                return cmd;
            }
            let mut cmd = CommandBuilder::new(&resolved);
            for a in args {
                cmd.arg(a);
            }
            return cmd;
        }
    }
    let mut cmd = CommandBuilder::new(program);
    for a in args {
        cmd.arg(a);
    }
    cmd
}

#[cfg(windows)]
fn resolve_windows_program(bin: &str) -> String {
    let p = std::path::Path::new(bin);
    if p.components().count() > 1 || p.extension().is_some() {
        return bin.to_string();
    }
    let path_val = std::env::var("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path_val) {
        for ext in [".exe", ".cmd", ".bat"] {
            let candidate = dir.join(format!("{bin}{ext}"));
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    bin.to_string()
}

fn default_shell() -> String {
    #[cfg(windows)]
    {
        std::env::var("COMSPEC").unwrap_or_else(|_| "powershell.exe".to_string())
    }
    #[cfg(not(windows))]
    {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_encodes_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn coalescer_batches_chunks_and_slow_subscriber_never_stalls_sender() {
        let (output_tx, mut slow_rx) = broadcast::channel::<PtyOutputNotification>(4);
        let state = Arc::new(Mutex::new(PtySharedState {
            parser: vt100::Parser::new(24, 80, 100),
            ring: VecDeque::new(),
            cols: 80,
            rows: 24,
            exited: false,
            exit_code: None,
        }));
        let (chunk_tx, chunk_rx) = mpsc::channel();
        let coal_state = Arc::clone(&state);
        let coal_tx = output_tx.clone();
        let handle = std::thread::spawn(move || {
            run_coalescer("pty-1".into(), chunk_rx, coal_state, coal_tx);
        });

        // Blast 20 full 16 KiB chunks while slow_rx never drains -> must complete quickly without blocking!
        let start = Instant::now();
        let big = vec![b'A'; PTY_COALESCE_MAX_BYTES];
        for _ in 0..20 {
            chunk_tx.send(big.clone()).unwrap();
        }
        drop(chunk_tx);
        handle.join().unwrap();
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "coalescer stalled on slow subscriber"
        );

        // Slow subscriber receives Lagged rather than stalling the producer
        match slow_rx.try_recv() {
            Err(broadcast::error::TryRecvError::Lagged(skipped)) => assert!(skipped > 0),
            other => panic!("expected Lagged error for slow subscriber, got {other:?}"),
        }
    }

    #[test]
    fn extracts_osc133_markers_with_bel_and_st_terminators() {
        let stream = b"\x1b]133;A\x07PS> \x1b]133;B\x07cargo test\x1b]133;C\x1b\\ok\x1b]133;D;0\x07\x1b]133;D;2\x1b\\";
        let events = extract_osc133_markers(stream);
        assert_eq!(
            events,
            vec![
                Osc133Event { kind: Osc133Kind::PromptStart, exit_code: None },
                Osc133Event { kind: Osc133Kind::CommandStart, exit_code: None },
                Osc133Event { kind: Osc133Kind::CommandExecuted, exit_code: None },
                Osc133Event { kind: Osc133Kind::CommandFinished, exit_code: Some(0) },
                Osc133Event { kind: Osc133Kind::CommandFinished, exit_code: Some(2) },
            ]
        );
    }
}
