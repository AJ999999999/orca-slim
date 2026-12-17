pub mod config_resolver;
pub mod distiller;
pub mod env_sealer;
pub mod handoff;
pub mod prompt_ir;
pub mod skills;

pub use config_resolver::resolve_project_config;
pub use distiller::{distill_episode, DistilledInsight};
pub use env_sealer::{build_sealed_child_env, seal_shared_tool_env, ChildEnvRole, SealedEnvRequest};
pub use handoff::{clean_terminal_transcript, StructuredHandoffPacket};
pub use prompt_ir::{
    build_immutable_kernel, compile_prompt_ir, fence_quoted_text, sanitize_inline_untrusted,
    CacheTier, PromptBlock, TrustLevel,
};
pub use skills::{load_skill_index, SkillEntry, SkillIndex};
