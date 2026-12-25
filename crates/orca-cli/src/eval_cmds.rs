use clap::Subcommand;
use serde_json::{json, Value};

#[derive(Debug, Subcommand)]
pub enum EvalAction {
    Run,
    Report,
}

#[derive(Debug, Subcommand)]
pub enum WorkItemAction {
    Enqueue {
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        app_id: String,
        #[arg(long)]
        app_kind: String,
        #[arg(long)]
        owner_bot: String,
        #[arg(long)]
        dedupe_key: String,
        #[arg(long)]
        title: String,
        #[arg(long, default_value_t = 0)]
        priority: i32,
    },
    Claim {
        #[arg(long)]
        owner_id: String,
        #[arg(long)]
        owner_bot: Option<String>,
        #[arg(long, default_value_t = 300_000)]
        lease_ttl_ms: i64,
    },
    Transition {
        #[arg(long)]
        work_item_id: String,
        #[arg(long)]
        next_state: String,
        #[arg(long)]
        lease_owner: Option<String>,
        #[arg(long)]
        last_error: Option<String>,
        #[arg(long)]
        waiver_note: Option<String>,
    },
    Get {
        #[arg(long)]
        work_item_id: String,
    },
    List {
        #[arg(long)]
        app_id: Option<String>,
        #[arg(long)]
        state: Option<String>,
        #[arg(long)]
        owner_bot: Option<String>,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    PendingQuestions {
        #[arg(long)]
        owner_bot: Option<String>,
        #[arg(long)]
        work_item_id: Option<String>,
        #[arg(long, default_value_t = false)]
        all: bool,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    AnswerQuestion {
        #[arg(long)]
        id: String,
        #[arg(long)]
        answer: String,
        #[arg(long, default_value = "human")]
        answered_by: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum BotAction {
    List,
    Metrics {
        #[arg(long)]
        bot_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum ReviewAction {
    List {
        #[arg(long)]
        app_id: Option<String>,
        #[arg(long)]
        pending_only: bool,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    GetPack {
        #[arg(long)]
        gate_id: String,
    },
    Submit {
        #[arg(long)]
        gate_id: String,
        #[arg(long)]
        decision: String,
        #[arg(long)]
        selected_option_id: Option<String>,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        save_as_golden: bool,
    },
}

pub fn eval_action_to_rpc(action: EvalAction) -> (&'static str, Value) {
    match action {
        EvalAction::Run => ("eval.run", json!({})),
        EvalAction::Report => ("eval.report", json!({})),
    }
}

pub fn work_item_action_to_rpc(action: WorkItemAction) -> (&'static str, Value) {
    match action {
        WorkItemAction::Enqueue {
            id,
            app_id,
            app_kind,
            owner_bot,
            dedupe_key,
            title,
            priority,
        } => (
            "work_item.enqueue",
            json!({
                "id": id,
                "app_id": app_id,
                "app_kind": app_kind,
                "owner_bot": owner_bot,
                "dedupe_key": dedupe_key,
                "title": title,
                "priority": priority,
            }),
        ),
        WorkItemAction::Claim {
            owner_id,
            owner_bot,
            lease_ttl_ms,
        } => (
            "work_item.claim",
            json!({
                "owner_id": owner_id,
                "owner_bot": owner_bot,
                "lease_ttl_ms": lease_ttl_ms,
            }),
        ),
        WorkItemAction::Transition {
            work_item_id,
            next_state,
            lease_owner,
            last_error,
            waiver_note,
        } => (
            "work_item.transition",
            json!({
                "work_item_id": work_item_id,
                "next_state": next_state,
                "lease_owner": lease_owner,
                "last_error": last_error,
                "waiver_note": waiver_note,
            }),
        ),
        WorkItemAction::Get { work_item_id } => (
            "work_item.get",
            json!({ "work_item_id": work_item_id }),
        ),
        WorkItemAction::List {
            app_id,
            state,
            owner_bot,
            limit,
        } => (
            "work_item.list",
            json!({
                "app_id": app_id,
                "state": state,
                "owner_bot": owner_bot,
                "limit": limit,
            }),
        ),
        WorkItemAction::PendingQuestions {
            owner_bot,
            work_item_id,
            all,
            limit,
        } => (
            "question.list",
            json!({
                "pending_only": !all,
                "owner_bot": owner_bot,
                "work_item_id": work_item_id,
                "limit": limit,
            }),
        ),
        WorkItemAction::AnswerQuestion {
            id,
            answer,
            answered_by,
        } => (
            "question.answer",
            json!({
                "question_id": id,
                "answer": answer,
                "answered_by": answered_by,
            }),
        ),
    }
}

pub fn bot_action_to_rpc(action: BotAction) -> (&'static str, Value) {
    match action {
        BotAction::List => ("bot.list", json!({})),
        BotAction::Metrics { bot_id } => ("bot.metrics", json!({ "bot_id": bot_id })),
    }
}

pub fn review_action_to_rpc(action: ReviewAction) -> (&'static str, Value) {
    match action {
        ReviewAction::List {
            app_id,
            pending_only,
            limit,
        } => (
            "review.list",
            json!({
                "app_id": app_id,
                "pending_only": pending_only,
                "limit": limit,
            }),
        ),
        ReviewAction::GetPack { gate_id } => ("review.get_pack", json!({ "gate_id": gate_id })),
        ReviewAction::Submit {
            gate_id,
            decision,
            selected_option_id,
            note,
            save_as_golden,
        } => (
            "verdict.submit",
            json!({
                "gate_id": gate_id,
                "decision": decision,
                "selected_option_id": selected_option_id,
                "note": note,
                "save_as_golden": save_as_golden,
            }),
        ),
    }
}
