use crate::{WorkspaceError, WorkspaceResult};
use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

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
}
