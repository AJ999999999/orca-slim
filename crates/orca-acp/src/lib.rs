pub mod agy_brain;
pub mod compaction;
pub mod pool;
pub mod profiles;
pub mod transport;

pub use agy_brain::AgyBrainObserver;
pub use compaction::{CompactionAction, CompactionConfig, IdleCompactionController};
pub use pool::{
    PooledAcpTurn, SuspendedSessionEntry, SuspendedSessionRegistry, WarmAcpPool, WarmPoolKey,
    DEFAULT_SUSPENDED_TTL, DEFAULT_WARM_POOL_IDLE_TTL, DEFAULT_WARM_POOL_MAX_IDLE,
};
pub use profiles::{
    copilot_readonly_tools, copilot_strict_readonly_tools, profile_for, AcpProviderProfile,
    InstructionsDelivery, SteeringMode,
};
pub use transport::{
    discover_agent_capabilities, map_effort_to_supported, parse_session_capabilities,
    AcpConfigChoice, AcpEvent, AcpImageAttachment, AcpLaunchOptions, AcpModelOption, AcpPlanEntry,
    AcpSessionCapabilities, AcpToolLocation, AcpTransportSession, ORCA_PROMPT_BOUNDARY,
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum AcpError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("acp protocol error: {0}")]
    Protocol(String),
    #[error("storage error: {0}")]
    Storage(#[from] orca_storage::StorageError),
    #[error("workspace error: {0}")]
    Workspace(#[from] orca_workspace::WorkspaceError),
}

pub type AcpResult<T> = Result<T, AcpError>;
