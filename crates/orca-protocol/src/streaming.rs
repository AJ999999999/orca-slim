use crate::{BotId, RpcNotification, WorkItemState};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

pub const TOPIC_PTY_OUTPUT: &str = "pty.output";
pub const TOPIC_ACP_EVENT: &str = "acp.event";
pub const TOPIC_ACP_PROMPT_REQUEST: &str = "acp.prompt_request";
pub const TOPIC_GIT_CHANGED: &str = "git.changed";
pub const TOPIC_FS_CHANGED: &str = "fs.changed";
pub const TOPIC_MAILBOX_EVENT: &str = "mailbox.event";
pub const TOPIC_WORK_ITEM_CHANGED: &str = "work_item.changed";
pub const TOPIC_WORK_ITEM_PROGRESS: &str = "work_item.progress";
pub const TOPIC_SCHEDULER_STATE: &str = "scheduler.state";
pub const TOPIC_MINDTREE_UPDATED: &str = "v2.mindtree.updated";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscriptionFilters {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pty_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub work_item_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubscribeParams {
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub filters: SubscriptionFilters,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsubscribeParams {
    #[serde(default)]
    pub topics: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtyOutputNotification {
    pub pty_id: String,
    pub seq: u64,
    pub data_b64: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screen_text: Option<String>,
    pub cols: u16,
    pub rows: u16,
    pub exited: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcpEventNotification {
    pub session_id: String,
    pub seq: i64,
    pub epoch: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    pub event: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AcpPromptRequestNotification {
    pub session_id: String,
    pub request_id: Value,
    /// `"permission"` | `"elicitation"`
    pub kind: String,
    pub method: String,
    pub params: Value,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitChangedNotification {
    pub worktree_id: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub dirty_count: usize,
    pub ahead: u32,
    pub behind: u32,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsChangedNotification {
    pub worktree_id: String,
    pub paths: Vec<String>,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MailboxEventNotification {
    pub run_id: String,
    pub seq: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_session_id: Option<String>,
    pub kind: String,
    pub body: Value,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkItemProgressNotification {
    pub work_item_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_id: Option<String>,
    pub owner_bot: BotId,
    pub phase: String,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    pub timestamp: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SchedulerStateNotification {
    pub active_agents: usize,
    pub review_wip: usize,
    pub queued_count: usize,
    pub pending_bg_jobs: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub estimated_rho: Option<f64>,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "topic", content = "payload")]
pub enum DaemonNotification {
    #[serde(rename = "pty.output")]
    PtyOutput(PtyOutputNotification),
    #[serde(rename = "acp.event")]
    AcpEvent(AcpEventNotification),
    #[serde(rename = "acp.prompt_request")]
    AcpPromptRequest(AcpPromptRequestNotification),
    #[serde(rename = "git.changed")]
    GitChanged(GitChangedNotification),
    #[serde(rename = "fs.changed")]
    FsChanged(FsChangedNotification),
    #[serde(rename = "mailbox.event")]
    MailboxEvent(MailboxEventNotification),
    #[serde(rename = "work_item.changed")]
    WorkItemChanged {
        work_item_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gate_id: Option<String>,
        app_id: String,
        owner_bot: BotId,
        state: WorkItemState,
    },
    #[serde(rename = "work_item.progress")]
    WorkItemProgress(WorkItemProgressNotification),
    #[serde(rename = "scheduler.state")]
    SchedulerState(SchedulerStateNotification),
    #[serde(rename = "v2.mindtree.updated")]
    MindTreeUpdated(crate::MindTreeUpdatedNotification),
}

impl DaemonNotification {
    pub fn topic(&self) -> &'static str {
        match self {
            Self::PtyOutput(_) => TOPIC_PTY_OUTPUT,
            Self::AcpEvent(_) => TOPIC_ACP_EVENT,
            Self::AcpPromptRequest(_) => TOPIC_ACP_PROMPT_REQUEST,
            Self::GitChanged(_) => TOPIC_GIT_CHANGED,
            Self::FsChanged(_) => TOPIC_FS_CHANGED,
            Self::MailboxEvent(_) => TOPIC_MAILBOX_EVENT,
            Self::WorkItemChanged { .. } => TOPIC_WORK_ITEM_CHANGED,
            Self::WorkItemProgress(_) => TOPIC_WORK_ITEM_PROGRESS,
            Self::SchedulerState(_) => TOPIC_SCHEDULER_STATE,
            Self::MindTreeUpdated(_) => TOPIC_MINDTREE_UPDATED,
        }
    }

    pub fn is_droppable(&self) -> bool {
        matches!(
            self,
            Self::PtyOutput(_) | Self::SchedulerState(_) | Self::WorkItemProgress(_)
        )
    }

    pub fn to_rpc_notification(&self) -> RpcNotification {
        let params = match self {
            Self::PtyOutput(p) => serde_json::to_value(p).unwrap_or(Value::Null),
            Self::AcpEvent(p) => serde_json::to_value(p).unwrap_or(Value::Null),
            Self::AcpPromptRequest(p) => serde_json::to_value(p).unwrap_or(Value::Null),
            Self::GitChanged(p) => serde_json::to_value(p).unwrap_or(Value::Null),
            Self::FsChanged(p) => serde_json::to_value(p).unwrap_or(Value::Null),
            Self::MailboxEvent(p) => serde_json::to_value(p).unwrap_or(Value::Null),
            Self::WorkItemChanged {
                work_item_id,
                gate_id,
                app_id,
                owner_bot,
                state,
            } => serde_json::json!({
                "work_item_id": work_item_id,
                "gate_id": gate_id,
                "app_id": app_id,
                "owner_bot": owner_bot,
                "state": state,
            }),
            Self::WorkItemProgress(p) => serde_json::to_value(p).unwrap_or(Value::Null),
            Self::SchedulerState(p) => serde_json::to_value(p).unwrap_or(Value::Null),
            Self::MindTreeUpdated(p) => serde_json::to_value(p).unwrap_or(Value::Null),
        };
        RpcNotification::new(self.topic(), params)
    }
}

#[derive(Debug, Clone, Default)]
pub struct SubscriptionFilter {
    pub topics: HashSet<String>,
    pub filters: SubscriptionFilters,
}

impl SubscriptionFilter {
    pub fn subscribe(&mut self, topics: Vec<String>, filters: SubscriptionFilters) {
        for topic in topics {
            match topic.as_str() {
                "pty.output" => self.filters.pty_ids = filters.pty_ids.clone(),
                "acp.event" | "acp.prompt_request" => {
                    self.filters.session_ids = filters.session_ids.clone();
                }
                "git.changed" | "fs.changed" => {
                    self.filters.worktree_ids = filters.worktree_ids.clone();
                }
                "mailbox.event" => self.filters.run_ids = filters.run_ids.clone(),
                "work_item.changed" | "work_item.progress" => {
                    self.filters.work_item_ids = filters.work_item_ids.clone();
                }
                _ => {}
            }
            self.topics.insert(topic);
        }
    }

    pub fn unsubscribe(&mut self, topics: &[String]) {
        if topics.is_empty() {
            self.topics.clear();
            self.filters = SubscriptionFilters::default();
            return;
        }
        for topic in topics {
            self.topics.remove(topic);
        }
        if !self.topics.contains("pty.output") {
            self.filters.pty_ids = None;
        }
        if !self.topics.contains("acp.event") && !self.topics.contains("acp.prompt_request") {
            self.filters.session_ids = None;
        }
        if !self.topics.contains("git.changed") && !self.topics.contains("fs.changed") {
            self.filters.worktree_ids = None;
        }
        if !self.topics.contains("mailbox.event") {
            self.filters.run_ids = None;
        }
        if !self.topics.contains("work_item.changed")
            && !self.topics.contains("work_item.progress")
        {
            self.filters.work_item_ids.clear();
        }
    }

    pub fn active_topics(&self) -> Vec<String> {
        let mut out: Vec<String> = self.topics.iter().cloned().collect();
        out.sort();
        out
    }

    pub fn matches(&self, notif: &DaemonNotification) -> bool {
        if !self.topics.contains(notif.topic()) {
            return false;
        }
        match notif {
            DaemonNotification::PtyOutput(p) => match_opt(&self.filters.pty_ids, &p.pty_id),
            DaemonNotification::AcpEvent(p) => match_opt(&self.filters.session_ids, &p.session_id),
            DaemonNotification::AcpPromptRequest(p) => {
                match_opt(&self.filters.session_ids, &p.session_id)
            }
            DaemonNotification::GitChanged(p) => {
                match_opt(&self.filters.worktree_ids, &p.worktree_id)
            }
            DaemonNotification::FsChanged(p) => {
                match_opt(&self.filters.worktree_ids, &p.worktree_id)
            }
            DaemonNotification::MailboxEvent(p) => match_opt(&self.filters.run_ids, &p.run_id),
            DaemonNotification::WorkItemChanged { work_item_id, .. } => {
                self.filters.work_item_ids.is_empty()
                    || self.filters.work_item_ids.iter().any(|x| x == work_item_id)
            }
            DaemonNotification::WorkItemProgress(p) => {
                self.filters.work_item_ids.is_empty()
                    || self.filters.work_item_ids.iter().any(|x| x == &p.work_item_id)
            }
            DaemonNotification::SchedulerState(_) => true,
            DaemonNotification::MindTreeUpdated(_) => true,
        }
    }
}

fn match_opt(allowed: &Option<Vec<String>>, id: &str) -> bool {
    match allowed {
        Some(list) if !list.is_empty() => list.iter().any(|x| x == id),
        _ => true,
    }
}
