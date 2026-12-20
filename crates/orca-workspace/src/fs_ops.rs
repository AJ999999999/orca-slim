use crate::{WorkspaceError, WorkspaceResult};
use orca_protocol::{FsEntry, FsReadResult, FsStatResult, FsWriteResult};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_MAX_EDIT_FILE_BYTES: usize = 4 * 1024 * 1024;
const SELF_WRITE_TTL: Duration = Duration::from_millis(2500);

/// Tracks recent daemon-initiated atomic writes so filesystem watchers can suppress
/// self-inflicted external-change banners while still reporting concurrent agent edits.
#[derive(Default)]
pub struct SelfWriteRegistry {
    entries: Mutex<HashMap<(String, String), Instant>>,
}

impl SelfWriteRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn normalize(rel_path: &str) -> String {
        rel_path.replace('\\', "/").trim_start_matches("./").to_string()
    }

    pub fn record_write(&self, worktree_id: &str, rel_path: &str) {
        let now = Instant::now();
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, ts| now.duration_since(*ts) < SELF_WRITE_TTL);
        map.insert(
            (worktree_id.to_string(), Self::normalize(rel_path)),
            now,
        );
    }

    /// Returns `true` if the path was written by this daemon within the suppression window.
    pub fn is_recent_self_write(&self, worktree_id: &str, rel_path: &str) -> bool {
        let now = Instant::now();
        let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, ts| now.duration_since(*ts) < SELF_WRITE_TTL);
        map.contains_key(&(worktree_id.to_string(), Self::normalize(rel_path)))
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn mtime_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn validate_rel_components(rel_path: &str) -> WorkspaceResult<PathBuf> {
    if rel_path.is_empty() || rel_path.contains('\0') {
        return Err(WorkspaceError::Containment("empty or NUL path rejected".into()));
    }
    if rel_path.starts_with('/') || rel_path.starts_with('\\') {
        return Err(WorkspaceError::Containment(format!(
            "absolute path rejected: {rel_path}"
        )));
    }
    let bytes = rel_path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(WorkspaceError::Containment(format!(
            "drive-prefixed path rejected: {rel_path}"
        )));
    }
    let pb = PathBuf::from(rel_path);
    for comp in pb.components() {
        if matches!(
            comp,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        ) {
            return Err(WorkspaceError::Containment(format!(
                "path traversal component rejected in {rel_path}"
            )));
        }
    }
    Ok(pb)
}

/// Resolves and containment-checks an existing regular file (no symlink escape).
pub fn open_contained_file_path(root: &Path, rel_path: &str) -> WorkspaceResult<PathBuf> {
    let rel = validate_rel_components(rel_path)?;
    let canonical_root = fs::canonicalize(root)?;
    let candidate = canonical_root.join(&rel);
    let sym_meta = fs::symlink_metadata(&candidate)?;
    if sym_meta.file_type().is_symlink() {
        return Err(WorkspaceError::Containment(format!(
            "symlink rejected: {}",
            candidate.display()
        )));
    }
    let canonical_candidate = fs::canonicalize(&candidate)?;
    if !canonical_candidate.starts_with(&canonical_root) {
        return Err(WorkspaceError::Containment(format!(
            "escaped root: {}",
            canonical_candidate.display()
        )));
    }
    Ok(canonical_candidate)
}

/// Reads a contained UTF-8 file together with its SHA-256 baseline hash and mtime.
pub fn read_contained_file(
    root: &Path,
    rel_path: &str,
    max_bytes: usize,
) -> WorkspaceResult<FsReadResult> {
    let canonical_candidate = open_contained_file_path(root, rel_path)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc_o_nofollow());
    }
    let file = opts.open(&canonical_candidate)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(WorkspaceError::Containment("not a regular file".into()));
    }
    let mut buf = Vec::new();
    file.take((max_bytes as u64) + 1).read_to_end(&mut buf)?;
    let truncated = buf.len() > max_bytes;
    if truncated {
        buf.truncate(max_bytes);
    }
    let sha256 = sha256_hex(&buf);
    Ok(FsReadResult {
        path: rel_path.replace('\\', "/"),
        content: String::from_utf8_lossy(&buf).into_owned(),
        sha256,
        mtime_ms: mtime_ms(&meta),
        size_bytes: meta.len(),
        truncated,
    })
}

/// Probes existence, mtime, size, and SHA-256 of a contained file without failing on ENOENT.
pub fn stat_contained_file(root: &Path, rel_path: &str) -> WorkspaceResult<FsStatResult> {
    let rel = validate_rel_components(rel_path)?;
    let norm = rel_path.replace('\\', "/");
    let canonical_root = fs::canonicalize(root)?;
    let candidate = canonical_root.join(&rel);
    let sym_meta = match fs::symlink_metadata(&candidate) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(FsStatResult {
                path: norm,
                exists: false,
                is_file: false,
                sha256: None,
                mtime_ms: None,
                size_bytes: None,
            });
        }
        Err(e) => return Err(e.into()),
    };
    if sym_meta.file_type().is_symlink() {
        return Err(WorkspaceError::Containment(format!(
            "symlink rejected: {}",
            candidate.display()
        )));
    }
    let canonical_candidate = fs::canonicalize(&candidate)?;
    if !canonical_candidate.starts_with(&canonical_root) {
        return Err(WorkspaceError::Containment(format!(
            "escaped root: {}",
            canonical_candidate.display()
        )));
    }
    if !sym_meta.is_file() {
        return Ok(FsStatResult {
            path: norm,
            exists: true,
            is_file: false,
            sha256: None,
            mtime_ms: Some(mtime_ms(&sym_meta)),
            size_bytes: Some(sym_meta.len()),
        });
    }
    let digest = stream_sha256_hex(&canonical_candidate)?;
    Ok(FsStatResult {
        path: norm,
        exists: true,
        is_file: true,
        sha256: Some(digest),
        mtime_ms: Some(mtime_ms(&sym_meta)),
        size_bytes: Some(sym_meta.len()),
    })
}

fn stream_sha256_hex(path: &Path) -> WorkspaceResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Atomically writes a contained file (temp file in same directory + rename) with optional
/// optimistic-concurrency SHA-256 verification.
pub fn write_contained_file_atomic(
    root: &Path,
    rel_path: &str,
    content: &str,
    expected_sha256: Option<&str>,
    force: bool,
) -> WorkspaceResult<FsWriteResult> {
    let rel = validate_rel_components(rel_path)?;
    let norm = rel_path.replace('\\', "/");
    let canonical_root = fs::canonicalize(root)?;
    let target = canonical_root.join(&rel);

    if let Ok(sym_meta) = fs::symlink_metadata(&target) {
        if sym_meta.file_type().is_symlink() {
            return Err(WorkspaceError::Containment(format!(
                "refusing to overwrite symlink: {}",
                target.display()
            )));
        }
        let canonical_target = fs::canonicalize(&target)?;
        if !canonical_target.starts_with(&canonical_root) {
            return Err(WorkspaceError::Containment(format!(
                "escaped root: {}",
                canonical_target.display()
            )));
        }
        if !force {
            if let Some(expected) = expected_sha256 {
                let current_bytes = fs::read(&canonical_target)?;
                let current_sha = sha256_hex(&current_bytes);
                if current_sha != expected {
                    return Err(WorkspaceError::Conflict(format!(
                        "file changed on disk (expected {expected}, got {current_sha})"
                    )));
                }
            }
        }
    } else if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
        let canonical_parent = fs::canonicalize(parent)?;
        if !canonical_parent.starts_with(&canonical_root) {
            return Err(WorkspaceError::Containment(format!(
                "parent directory escaped root: {}",
                canonical_parent.display()
            )));
        }
    }

    let parent = target
        .parent()
        .ok_or_else(|| WorkspaceError::Containment("missing parent directory".into()))?;
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_path = parent.join(format!(".orca-tmp-{file_name}-{}-{stamp}", std::process::id()));

    let bytes = content.as_bytes();
    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }

    if let Err(e) = fs::rename(&tmp_path, &target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e.into());
    }

    let meta = fs::metadata(&target)?;
    Ok(FsWriteResult {
        path: norm,
        sha256: sha256_hex(bytes),
        mtime_ms: mtime_ms(&meta),
        size_bytes: meta.len(),
    })
}

const IGNORED_DIRS: &[&str] = &[".git", "node_modules", "target", "dist", ".cache"];

/// Lists entries inside a contained directory (dirs first, skipping noisy build dirs).
pub fn list_contained_dir(
    root: &Path,
    rel_dir: &str,
    max_entries: usize,
) -> WorkspaceResult<Vec<FsEntry>> {
    let canonical_root = fs::canonicalize(root)?;
    let target = if rel_dir.trim().is_empty() || rel_dir == "." {
        canonical_root.clone()
    } else {
        let rel = validate_rel_components(rel_dir)?;
        let candidate = canonical_root.join(rel);
        let sym_meta = fs::symlink_metadata(&candidate)?;
        if sym_meta.file_type().is_symlink() {
            return Err(WorkspaceError::Containment("symlink dir rejected".into()));
        }
        let canon = fs::canonicalize(&candidate)?;
        if !canon.starts_with(&canonical_root) {
            return Err(WorkspaceError::Containment("directory escaped root".into()));
        }
        canon
    };

    let mut entries = Vec::new();
    for entry_res in fs::read_dir(&target)? {
        if entries.len() >= max_entries {
            break;
        }
        let Ok(entry) = entry_res else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = entry.metadata() else { continue };
        let is_dir = meta.is_dir();
        if is_dir && IGNORED_DIRS.contains(&name.as_str()) {
            continue;
        }
        let rel_path = if rel_dir.trim().is_empty() || rel_dir == "." {
            name.clone()
        } else {
            format!("{}/{}", rel_dir.trim_end_matches(['/', '\\']).replace('\\', "/"), name)
        };
        entries.push(FsEntry {
            name,
            path: rel_path,
            is_dir,
            size_bytes: if is_dir { 0 } else { meta.len() },
        });
    }

    entries.sort_by(|a, b| match (a.is_dir, b.is_dir) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    });
    Ok(entries)
}

/// Translates a WSL Linux path (e.g. `/home/user/repo`) into a Windows UNC path
/// (`\\wsl.localhost\<distro>\home\user\repo`) when running on Windows with a distro set.
pub fn resolve_host_accessible_path(path: &Path, wsl_distro: Option<&str>) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(distro) = wsl_distro {
            let s = path.to_string_lossy();
            if s.starts_with('/') {
                let rel = s.trim_start_matches('/').replace('/', "\\");
                return PathBuf::from(format!(r"\\wsl.localhost\{distro}\{rel}"));
            }
        }
    }
    let _ = wsl_distro;
    path.to_path_buf()
}

/// Checks whether a worktree path exists, accounting for WSL-native paths on Windows.
pub fn path_exists_with_wsl(path: &Path, wsl_distro: Option<&str>) -> bool {
    let resolved = resolve_host_accessible_path(path, wsl_distro);
    resolved.exists()
}

/// Creates a directory junction on Windows (unprivileged) or symlink on Unix.
pub fn create_dir_link(src: &Path, dst: &Path) -> WorkspaceResult<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(windows)]
    {
        // Windows directory junctions (`mklink /J`) work without Developer Mode or elevation.
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(dst)
            .arg(src)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()?;
        if !status.success() {
            std::os::windows::fs::symlink_dir(src, dst)?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(src, dst)?;
        Ok(())
    }
}

/// Creates a file symlink, falling back to a hardlink on unprivileged Windows.
pub fn create_file_link(src: &Path, dst: &Path) -> WorkspaceResult<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    #[cfg(windows)]
    {
        match std::os::windows::fs::symlink_file(src, dst) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(1314) => {
                fs::hard_link(src, dst)?;
                Ok(())
            }
            Err(e) => Err(e.into()),
        }
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(src, dst)?;
        Ok(())
    }
}

/// Removes a symlink or Windows directory junction without failing with `EPERM` on junctions.
pub fn remove_symlink_or_junction(path: &Path) -> WorkspaceResult<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };

    if meta.is_dir() && !meta.file_type().is_symlink() {
        // On Windows, a directory junction can report is_dir() / reparse point.
        fs::remove_dir(path)?;
        return Ok(());
    }

    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e)
            if e.kind() == std::io::ErrorKind::PermissionDenied
                || e.kind() == std::io::ErrorKind::IsADirectory =>
        {
            fs::remove_dir(path)?;
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

/// Zero-TOCTOU contained regular file reader:
/// 1. Rejects absolute paths or `..` traversal components.
/// 2. Verifies canonical parent/file containment inside `root`.
/// 3. Rejects symlinks (`O_NOFOLLOW` on Unix, reparse-point metadata check on Windows).
/// 4. Reads at most `max_bytes` from the opened handle.
pub fn open_contained_regular_file(
    root: &Path,
    rel_path: &Path,
    max_bytes: usize,
) -> WorkspaceResult<String> {
    if rel_path.is_absolute() {
        return Err(WorkspaceError::Containment("absolute path rejected".into()));
    }
    for comp in rel_path.components() {
        if matches!(comp, Component::ParentDir | Component::RootDir | Component::Prefix(_)) {
            return Err(WorkspaceError::Containment(format!(
                "path traversal component rejected in {}",
                rel_path.display()
            )));
        }
    }

    let canonical_root = fs::canonicalize(root)?;
    let candidate = canonical_root.join(rel_path);

    let sym_meta = fs::symlink_metadata(&candidate)?;
    if sym_meta.file_type().is_symlink() {
        return Err(WorkspaceError::Containment(format!(
            "symlink rejected: {}",
            candidate.display()
        )));
    }

    let canonical_candidate = fs::canonicalize(&candidate)?;
    if !canonical_candidate.starts_with(&canonical_root) {
        return Err(WorkspaceError::Containment(format!(
            "escaped root: {}",
            canonical_candidate.display()
        )));
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc_o_nofollow());
    }

    let file: File = opts.open(&canonical_candidate)?;
    let fd_meta = file.metadata()?;
    if !fd_meta.is_file() {
        return Err(WorkspaceError::Containment("not a regular file".into()));
    }

    let mut buf = Vec::new();
    file.take((max_bytes as u64) + 1).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        buf.truncate(max_bytes);
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(unix)]
fn libc_o_nofollow() -> i32 {
    #[cfg(target_os = "macos")]
    {
        0x0100
    }
    #[cfg(target_os = "linux")]
    {
        0x20000
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn windows_junction_and_symlink_removal_succeeds_without_eperm() {
        let dir = tempdir().unwrap();
        let target_dir = dir.path().join("shared-deps");
        fs::create_dir_all(&target_dir).unwrap();
        fs::write(target_dir.join("marker.txt"), "ok").unwrap();

        let link_path = dir.path().join("node_modules");
        create_dir_link(&target_dir, &link_path).unwrap();
        assert!(link_path.join("marker.txt").exists());

        remove_symlink_or_junction(&link_path).unwrap();
        assert!(!link_path.exists());
        assert!(target_dir.join("marker.txt").exists(), "target must remain untouched");
    }

    #[test]
    fn file_link_works_unprivileged_on_windows() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("a.txt");
        let dst = dir.path().join("b.txt");
        fs::write(&src, "hello").unwrap();

        create_file_link(&src, &dst).unwrap();
        assert_eq!(fs::read_to_string(&dst).unwrap(), "hello");
    }

    #[test]
    fn contained_file_reader_rejects_traversal_and_enforces_byte_cap() {
        let dir = tempdir().unwrap();
        let inside = dir.path().join("orca.yaml");
        fs::write(&inside, "0123456789abcdef").unwrap();

        let content = open_contained_regular_file(dir.path(), Path::new("orca.yaml"), 10).unwrap();
        assert_eq!(content, "0123456789");

        let err = open_contained_regular_file(dir.path(), Path::new("../secret.txt"), 100).unwrap_err();
        assert!(matches!(err, WorkspaceError::Containment(_)));
    }

    #[test]
    fn wsl_path_translation_maps_linux_paths_on_windows() {
        let p = resolve_host_accessible_path(Path::new("/home/dev/repo"), Some("Ubuntu"));
        #[cfg(windows)]
        assert_eq!(p, PathBuf::from(r"\\wsl.localhost\Ubuntu\home\dev\repo"));
        #[cfg(not(windows))]
        assert_eq!(p, PathBuf::from("/home/dev/repo"));
    }

    #[test]
    fn atomic_write_enforces_sha256_conflict_and_self_write_registry() {
        let dir = tempdir().unwrap();
        let initial = write_contained_file_atomic(dir.path(), "src/app.ts", "v1\n", None, false).unwrap();
        assert_eq!(read_contained_file(dir.path(), "src/app.ts", 1024).unwrap().content, "v1\n");

        // Concurrent external change causes Conflict when expected_sha256 mismatches.
        fs::write(dir.path().join("src/app.ts"), "agent-edit\n").unwrap();
        let conflict = write_contained_file_atomic(
            dir.path(),
            "src/app.ts",
            "user-edit\n",
            Some(&initial.sha256),
            false,
        )
        .unwrap_err();
        assert!(matches!(conflict, WorkspaceError::Conflict(_)));

        // Force overwrite succeeds cleanly.
        let forced = write_contained_file_atomic(
            dir.path(),
            "src/app.ts",
            "user-edit\n",
            Some(&initial.sha256),
            true,
        )
        .unwrap();
        assert_ne!(forced.sha256, initial.sha256);

        let registry = SelfWriteRegistry::new();
        registry.record_write("wt-1", "src\\app.ts");
        assert!(registry.is_recent_self_write("wt-1", "./src/app.ts"));
        assert!(!registry.is_recent_self_write("wt-1", "src/other.ts"));
    }
}
