pub mod bot_chats;
pub mod core_db;
pub mod diff_comments;
pub mod governance;
pub mod index_db;
pub mod mailbox;
pub mod skills;
pub mod work_items;
pub mod scheduler;

pub use bot_chats::{BotChatMessageRecord, BotChatThreadRecord, NewBotChatMessageInput};
pub use core_db::{CoreDb, NativeSyncCheckpoint, PendingJournalEvent};
pub use diff_comments::*;
pub use governance::{
    ActionOutboxRecord, AutonomyGrantRecord, BotScheduleRecord, DreamingTrialRecord,
    GovernanceEventRecord,
    GovernanceMetrics, KnowledgeEntryRecord, NewActionOutboxInput, NewKnowledgeEntryInput,
    ProjectStateCardRecord,
    WaiverRecord, WatchdogRunRecord, WorkdayBriefingRecord, DEFAULT_WAIVER_TTL_MS,
};
pub use index_db::{
    HarvestedSignalRecord, HarvesterCheckpoint, IndexDb, InsightRecord, KnowledgeFtsHit,
    PendingVaultMessage, SkillFtsHit, SynapticTagRecord, VaultHit, VaultPage, VaultStats,
    SYNAPTIC_TAG_TTL_MS,
};
pub use skills::{SkillHealthAlert, SkillRecord, UpsertSkillInput};
pub use mailbox::{
    compute_dispatch_nonce_hmac, DispatchBrief, DispatchCreated, MailboxMessageRecord, RunRecord,
    TaskRecord,
};
pub use work_items::{
    EnqueueWorkItemInput, NewPendingQuestionInput, ResultCacheEntry, TransitionWorkItemArgs,
    DEFAULT_MAX_ATTEMPTS,
};
pub use scheduler::{
    BackgroundJobRecord, LittlesLawCheck, PromotedTask, ReviewQueueTask, SchedulerCounts,
    SchedulerMetrics,
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("storage is paused for maintenance")]
    PausedForMaintenance,
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid enum value in database: {0}")]
    InvalidEnum(String),
    #[error("record not found: {0}")]
    NotFound(String),
}

pub type StorageResult<T> = Result<T, StorageError>;
