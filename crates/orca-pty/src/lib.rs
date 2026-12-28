pub mod host;
pub mod scrollback;

pub use host::{extract_osc133_markers, Osc133Event, Osc133Kind, PtyHost, SpawnPtyOptions};
pub use scrollback::{read_scrollback_checkpoint, write_scrollback_checkpoint, ScrollbackCheckpoint};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PtyError {
    #[error("pty not found: {0}")]
    NotFound(String),
    #[error("pty backend error: {0}")]
    Backend(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid scrollback checkpoint: {0}")]
    InvalidCheckpoint(String),
}

pub type PtyResult<T> = Result<T, PtyError>;
