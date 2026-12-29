use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Authoritative Harmony-inspired role hierarchy for Orca PromptIR & envelopes.
/// Lower-trust roles (`Tool`, `UntrustedExternal`) can never override higher-trust instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrcaRole {
    System,
    Developer,
    User,
    Assistant,
    Tool,
    UntrustedExternal,
}

impl OrcaRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Developer => "developer",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
            Self::UntrustedExternal => "untrusted_external",
        }
    }
}

/// 3-channel emission discipline preventing internal reasoning from leaking into Flow Deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OrcaChannel {
    /// Internal reasoning/thinking (`auto_drop_analysis` candidate after a final message lands).
    Analysis,
    /// Tool calls, action preambles, plans, and async escalations (kept for `trajectory_harvester`).
    Commentary,
    /// User-facing or structured final outputs surfaced in Flow Deck.
    #[default]
    Final,
}

impl OrcaChannel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Analysis => "analysis",
            Self::Commentary => "commentary",
            Self::Final => "final",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "analysis" => Self::Analysis,
            "commentary" => Self::Commentary,
            _ => Self::Final,
        }
    }
}

/// Explicit routing target for an emitted `OrcaEnvelope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OrcaRecipient {
    #[default]
    Human,
    Helm,
    Critic,
    Outbox,
    Memory,
}

impl OrcaRecipient {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Helm => "helm",
            Self::Critic => "critic",
            Self::Outbox => "outbox",
            Self::Memory => "memory",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "helm" => Self::Helm,
            "critic" => Self::Critic,
            "outbox" => Self::Outbox,
            "memory" => Self::Memory,
            _ => Self::Human,
        }
    }
}

/// Canonical typed message envelope unifying PromptIR trust tiers, `journal_events`,
/// `StreamableCardParser`, and Flow Deck routing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrcaEnvelope {
    pub role: OrcaRole,
    pub channel: OrcaChannel,
    pub recipient: OrcaRecipient,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default)]
    pub droppable_after_final: bool,
    pub payload: String,
}

/// Deterministically classifies a journal event into `(channel, recipient, droppable_after_final)`.
pub fn classify_journal_event(event_type: &str, payload: &Value) -> (OrcaChannel, OrcaRecipient, bool) {
    match event_type {
        "acp.event" => {
            let ty = payload
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("");
            match ty {
                "thinking_delta" | "thought_delta" | "reasoning" => {
                    (OrcaChannel::Analysis, OrcaRecipient::Helm, true)
                }
                "tool_call" | "tool_update" | "plan" | "compaction_state"
                | "foreground_activity" => (OrcaChannel::Commentary, OrcaRecipient::Memory, false),
                "request_prompt" => (OrcaChannel::Commentary, OrcaRecipient::Human, false),
                "text_delta" | "message" => {
                    let ch = payload
                        .get("channel")
                        .and_then(Value::as_str)
                        .map(OrcaChannel::from_str_lossy)
                        .unwrap_or(OrcaChannel::Final);
                    let rec = payload
                        .get("recipient")
                        .and_then(Value::as_str)
                        .map(OrcaRecipient::from_str_lossy)
                        .unwrap_or(OrcaRecipient::Human);
                    let droppable = ch == OrcaChannel::Analysis;
                    (ch, rec, droppable)
                }
                _ => (OrcaChannel::Commentary, OrcaRecipient::Helm, false),
            }
        }
        "user.prompt" | "user.reply" => (OrcaChannel::Final, OrcaRecipient::Helm, false),
        "critic.verdict" => (OrcaChannel::Final, OrcaRecipient::Critic, false),
        "outbox.action" => (OrcaChannel::Commentary, OrcaRecipient::Outbox, false),
        _ => (OrcaChannel::Final, OrcaRecipient::Human, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn classifies_three_channels_and_droppable_analysis() {
        assert_eq!(
            classify_journal_event("acp.event", &json!({ "type": "thinking_delta", "text": "hmm" })),
            (OrcaChannel::Analysis, OrcaRecipient::Helm, true)
        );
        assert_eq!(
            classify_journal_event("acp.event", &json!({ "type": "tool_update", "name": "cargo" })),
            (OrcaChannel::Commentary, OrcaRecipient::Memory, false)
        );
        assert_eq!(
            classify_journal_event("acp.event", &json!({ "type": "request_prompt" })),
            (OrcaChannel::Commentary, OrcaRecipient::Human, false)
        );
        assert_eq!(
            classify_journal_event("acp.event", &json!({ "type": "text_delta", "text": "done" })),
            (OrcaChannel::Final, OrcaRecipient::Human, false)
        );
        assert_eq!(
            classify_journal_event(
                "acp.event",
                &json!({ "type": "message", "channel": "analysis", "recipient": "critic" })
            ),
            (OrcaChannel::Analysis, OrcaRecipient::Critic, true)
        );
        assert_eq!(
            classify_journal_event("user.prompt", &json!({ "text": "fix it" })),
            (OrcaChannel::Final, OrcaRecipient::Helm, false)
        );
        assert_eq!(
            classify_journal_event("critic.verdict", &json!({ "verdict": "holds" })),
            (OrcaChannel::Final, OrcaRecipient::Critic, false)
        );
        assert_eq!(
            classify_journal_event("outbox.action", &json!({ "target": "gitlab_mr" })),
            (OrcaChannel::Commentary, OrcaRecipient::Outbox, false)
        );
    }

    #[test]
    fn envelope_round_trips_snake_case_serde() {
        let env = OrcaEnvelope {
            role: OrcaRole::UntrustedExternal,
            channel: OrcaChannel::Commentary,
            recipient: OrcaRecipient::Outbox,
            content_type: Some("orca-card+json".into()),
            droppable_after_final: false,
            payload: "{\"kind\":\"outbox_action\"}".into(),
        };
        let raw = serde_json::to_string(&env).unwrap();
        assert!(raw.contains("\"untrusted_external\""));
        assert!(raw.contains("\"orca-card+json\""));
        let back: OrcaEnvelope = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, env);
    }
}
