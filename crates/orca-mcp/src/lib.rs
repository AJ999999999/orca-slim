pub mod host;
pub mod orca_work;
pub mod registry;

pub use host::{seal_mcp_child_env, SharedMcpHost, SharedMcpInstanceInfo};
pub use orca_protocol::{McpServerConfig, McpTransport};
pub use orca_work::{
    is_read_only_tool, orca_work_tool_specs, translate_orca_work_tool, OrcaWorkRpcCall,
    OrcaWorkToolSpec,
};
pub use registry::{compute_config_digest, McpRegistry, ResolvedMcpServer};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum McpError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid mcp server config: {0}")]
    InvalidConfig(String),
    #[error("mcp server not found: {0}")]
    NotFound(String),
}

pub type McpResult<T> = Result<T, McpError>;
