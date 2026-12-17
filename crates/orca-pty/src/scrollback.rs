use crate::{PtyError, PtyResult};
use std::fs;
use std::path::Path;

const MAGIC: &[u8; 8] = b"ORCA_SB1";
const HEADER_LEN: usize = 8 + 2 + 2 + 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrollbackCheckpoint {
    pub cols: u16,
    pub rows: u16,
    pub raw_ansi: Vec<u8>,
}

/// Encodes and atomically writes a compact binary LZ4 scrollback checkpoint
/// (`MAGIC || cols:u16 || rows:u16 || raw_len:u32 || lz4_block`).
pub fn write_scrollback_checkpoint(
    path: &Path,
    checkpoint: &ScrollbackCheckpoint,
) -> PtyResult<usize> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let compressed = lz4_flex::block::compress(&checkpoint.raw_ansi);
    let mut out = Vec::with_capacity(HEADER_LEN + compressed.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&checkpoint.cols.to_le_bytes());
    out.extend_from_slice(&checkpoint.rows.to_le_bytes());
    out.extend_from_slice(&(checkpoint.raw_ansi.len() as u32).to_le_bytes());
    out.extend_from_slice(&compressed);

    let tmp_path = path.with_extension("bin.tmp");
    fs::write(&tmp_path, &out)?;
    fs::rename(&tmp_path, path)?;
    Ok(out.len())
}

pub fn read_scrollback_checkpoint(path: &Path) -> PtyResult<ScrollbackCheckpoint> {
    let bytes = fs::read(path)?;
    if bytes.len() < HEADER_LEN || &bytes[0..8] != MAGIC {
        return Err(PtyError::InvalidCheckpoint("bad magic or truncated header".into()));
    }
    let cols = u16::from_le_bytes([bytes[8], bytes[9]]);
    let rows = u16::from_le_bytes([bytes[10], bytes[11]]);
    let raw_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
    let raw_ansi = lz4_flex::block::decompress(&bytes[HEADER_LEN..], raw_len)
        .map_err(|e| PtyError::InvalidCheckpoint(e.to_string()))?;
    Ok(ScrollbackCheckpoint {
        cols,
        rows,
        raw_ansi,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn binary_lz4_scrollback_checkpoint_round_trips_losslessly() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("scrollback").join("pty-1.bin");
        let payload = b"\x1b[32mhello orca slim\x1b[0m\r\n".repeat(400);
        let original = ScrollbackCheckpoint {
            cols: 120,
            rows: 36,
            raw_ansi: payload.clone(),
        };

        let written = write_scrollback_checkpoint(&file, &original).unwrap();
        assert!(written < payload.len(), "LZ4 should compress repetitive terminal output");

        let decoded = read_scrollback_checkpoint(&file).unwrap();
        assert_eq!(decoded, original);
    }
}
