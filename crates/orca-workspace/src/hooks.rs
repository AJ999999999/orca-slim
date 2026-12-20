use crate::fs_ops::open_contained_regular_file;
use crate::WorkspaceResult;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

pub const MAX_ORCA_YAML_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OrcaYamlScripts {
    pub setup: Option<String>,
    pub initialize: Option<String>,
    pub refresh: Option<String>,
    pub archive: Option<String>,
    pub pre_review: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OrcaYamlWorktreeConfig {
    #[serde(default, rename = "sharedDirectories")]
    pub shared_directories: Vec<String>,
    #[serde(default)]
    pub include: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OrcaYamlConfig {
    #[serde(default)]
    pub scripts: OrcaYamlScripts,
    #[serde(default)]
    pub worktree: OrcaYamlWorktreeConfig,
}

#[derive(Debug, Clone)]
pub struct LoadedOrcaYaml {
    pub config: OrcaYamlConfig,
    pub trust_sha256: String,
}

/// Loads `orca.yaml` from `worktree_path` (fallback `repo_root`) using the zero-TOCTOU
/// contained regular file reader and computes its SHA-256 trust hash.
pub fn load_orca_yaml(
    worktree_path: &Path,
    repo_root: Option<&Path>,
) -> WorkspaceResult<Option<LoadedOrcaYaml>> {
    let rel = Path::new("orca.yaml");
    let raw = match open_contained_regular_file(worktree_path, rel, MAX_ORCA_YAML_BYTES) {
        Ok(s) => Some(s),
        Err(crate::WorkspaceError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(root) = repo_root {
                match open_contained_regular_file(root, rel, MAX_ORCA_YAML_BYTES) {
                    Ok(s) => Some(s),
                    Err(crate::WorkspaceError::Io(e2))
                        if e2.kind() == std::io::ErrorKind::NotFound =>
                    {
                        None
                    }
                    Err(e2) => return Err(e2),
                }
            } else {
                None
            }
        }
        Err(e) => return Err(e),
    };

    match raw {
        Some(content) => {
            let mut hasher = Sha256::new();
            hasher.update(content.as_bytes());
            let trust_sha256 = hex::encode(hasher.finalize());
            let config: OrcaYamlConfig = serde_yaml::from_str(&content)?;
            Ok(Some(LoadedOrcaYaml {
                config,
                trust_sha256,
            }))
        }
        None => Ok(None),
    }
}

pub fn build_setup_hook_env(
    repo_root: &Path,
    worktree_path: &Path,
    worktree_id: &str,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert(
        "ORCA_ROOT_PATH".into(),
        repo_root.to_string_lossy().into_owned(),
    );
    env.insert(
        "ORCA_WORKTREE_PATH".into(),
        worktree_path.to_string_lossy().into_owned(),
    );
    env.insert("ORCA_WORKTREE_ID".into(), worktree_id.to_string());
    env
}
