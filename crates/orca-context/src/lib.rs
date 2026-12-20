#[path = "adapters.readonly.untrusted.rs"]
pub mod adapters;
#[path = "bot_registry.trusted.rs"]
pub mod bot_registry;
pub mod config_resolver;
pub mod distiller;
pub mod env_sealer;
pub mod handoff;
pub mod prompt_ir;
pub mod skills;
pub mod sleep_dream;

pub use adapters::{
    gitlab_dedupe_key, jira_dedupe_key, openshift_dedupe_key, wrap_untrusted_external,
    GitLabPipeline, GitLabReadAdapter, JiraIssue, JiraReadAdapter, OpenShiftAlert,
    OpenShiftReadAdapter, DEFAULT_EXTERNAL_BLOCK_MAX_BYTES,
};
pub use bot_registry::{
    append_judgment_to_memory, build_bot_kernel_blocks, detect_model_upgrades, parse_model_version,
    save_bot_markdown_file, update_bot_pinned_model, AppDefinition, BotDefinition, BotRegistry,
    CampaignDefinition, DEFAULT_BOT_FILE_MAX_BYTES, MAX_BOT_MARKDOWN_LINES, MAX_MEMORY_FILE_BYTES,
    PERMANENT_BOTS,
};

pub use config_resolver::resolve_project_config;
pub use distiller::{distill_episode, DistilledInsight};
pub use env_sealer::{build_sealed_child_env, seal_shared_tool_env, ChildEnvRole, SealedEnvRequest};
pub use handoff::{clean_terminal_transcript, StructuredHandoffPacket};
pub use prompt_ir::{
    add_trusted_kernel_block, build_immutable_kernel, compile_prompt_ir, compile_scoped_context,
    fence_quoted_text, is_quota_error, next_fallback_model, sanitize_inline_untrusted, CacheTier,
    PromptBlock, ScopedContextBlock, TrustLevel, MAX_TRUSTED_KERNEL_BLOCK_BYTES,
};
pub use skills::{load_skill_index, SkillEntry, SkillIndex};
pub use sleep_dream::{
    consolidate_memory_entries, hook_deny_to_decision_gate, MemoryEntry, DEFAULT_MEMORY_DECAY_DAYS,
};
