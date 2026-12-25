use crate::{CoreDb, StorageResult};
use rusqlite::{params, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const BOT_CHATS_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS bot_chat_threads (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK(kind IN ('bot', 'group', 'fork')),
  title TEXT,
  members_json TEXT NOT NULL DEFAULT '[]',
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS bot_chat_messages (
  id TEXT PRIMARY KEY,
  chat_id TEXT NOT NULL REFERENCES bot_chat_threads(id) ON DELETE CASCADE,
  role TEXT NOT NULL CHECK(role IN ('user', 'assistant', 'system')),
  author_bot TEXT,
  text TEXT NOT NULL,
  mentions_json TEXT NOT NULL DEFAULT '[]',
  work_item_id TEXT,
  gate_id TEXT,
  outbox_id TEXT,
  meta_json TEXT,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_bot_chat_messages_chat_created
  ON bot_chat_messages(chat_id, created_at ASC);
CREATE INDEX IF NOT EXISTS idx_bot_chat_messages_work_item
  ON bot_chat_messages(work_item_id) WHERE work_item_id IS NOT NULL;
"#;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotChatThreadRecord {
    pub id: String,
    pub kind: String,
    pub title: Option<String>,
    pub members: Vec<String>,
    pub message_count: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotChatMessageRecord {
    pub id: String,
    pub chat_id: String,
    pub role: String,
    pub author_bot: Option<String>,
    pub text: String,
    pub mentions: Vec<String>,
    pub work_item_id: Option<String>,
    pub gate_id: Option<String>,
    pub outbox_id: Option<String>,
    pub meta: Option<Value>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewBotChatMessageInput {
    pub id: String,
    pub chat_id: String,
    pub role: String,
    pub author_bot: Option<String>,
    pub text: String,
    pub mentions: Vec<String>,
    pub work_item_id: Option<String>,
    pub gate_id: Option<String>,
    pub outbox_id: Option<String>,
    pub meta: Option<Value>,
    pub created_at: i64,
}

fn infer_thread_kind(chat_id: &str) -> &'static str {
    if chat_id.starts_with("group:") {
        "group"
    } else if chat_id.starts_with("fork:") {
        "fork"
    } else {
        "bot"
    }
}

fn row_to_message(row: &rusqlite::Row<'_>) -> rusqlite::Result<BotChatMessageRecord> {
    let mentions_json: String = row.get(5)?;
    let meta_json: Option<String> = row.get(9)?;
    Ok(BotChatMessageRecord {
        id: row.get(0)?,
        chat_id: row.get(1)?,
        role: row.get(2)?,
        author_bot: row.get(3)?,
        text: row.get(4)?,
        mentions: serde_json::from_str(&mentions_json).unwrap_or_default(),
        work_item_id: row.get(6)?,
        gate_id: row.get(7)?,
        outbox_id: row.get(8)?,
        meta: meta_json.and_then(|s| serde_json::from_str(&s).ok()),
        created_at: row.get(10)?,
    })
}

impl CoreDb {
    pub fn upsert_bot_chat_thread(
        &self,
        id: &str,
        kind: Option<&str>,
        title: Option<&str>,
        members: &[String],
        now_ms: i64,
    ) -> StorageResult<()> {
        self.assert_active()?;
        let effective_kind = kind.unwrap_or_else(|| infer_thread_kind(id));
        let members_json = serde_json::to_string(members)?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO bot_chat_threads (id, kind, title, members_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
               title = COALESCE(excluded.title, bot_chat_threads.title),
               members_json = CASE WHEN excluded.members_json != '[]' THEN excluded.members_json ELSE bot_chat_threads.members_json END,
               updated_at = MAX(bot_chat_threads.updated_at, excluded.updated_at)",
            params![id, effective_kind, title, members_json, now_ms],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_bot_chat_threads(&self) -> StorageResult<Vec<BotChatThreadRecord>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT t.id, t.kind, t.title, t.members_json,
                    (SELECT COUNT(*) FROM bot_chat_messages m WHERE m.chat_id = t.id) AS msg_cnt,
                    t.updated_at
             FROM bot_chat_threads t
             ORDER BY t.updated_at DESC, t.id ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let members_json: String = row.get(3)?;
                Ok(BotChatThreadRecord {
                    id: row.get(0)?,
                    kind: row.get(1)?,
                    title: row.get(2)?,
                    members: serde_json::from_str(&members_json).unwrap_or_default(),
                    message_count: row.get(4)?,
                    updated_at: row.get(5)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn append_bot_chat_message(
        &self,
        input: &NewBotChatMessageInput,
    ) -> StorageResult<BotChatMessageRecord> {
        self.assert_active()?;
        let mentions_json = serde_json::to_string(&input.mentions)?;
        let meta_json = input
            .meta
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let kind = infer_thread_kind(&input.chat_id);
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO bot_chat_threads (id, kind, title, members_json, updated_at)
             VALUES (?1, ?2, NULL, '[]', ?3)
             ON CONFLICT(id) DO UPDATE SET updated_at = MAX(bot_chat_threads.updated_at, excluded.updated_at)",
            params![input.chat_id, kind, input.created_at],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO bot_chat_messages
               (id, chat_id, role, author_bot, text, mentions_json, work_item_id, gate_id, outbox_id, meta_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                input.id,
                input.chat_id,
                input.role,
                input.author_bot,
                input.text,
                mentions_json,
                input.work_item_id,
                input.gate_id,
                input.outbox_id,
                meta_json,
                input.created_at,
            ],
        )?;
        tx.commit()?;
        Ok(BotChatMessageRecord {
            id: input.id.clone(),
            chat_id: input.chat_id.clone(),
            role: input.role.clone(),
            author_bot: input.author_bot.clone(),
            text: input.text.clone(),
            mentions: input.mentions.clone(),
            work_item_id: input.work_item_id.clone(),
            gate_id: input.gate_id.clone(),
            outbox_id: input.outbox_id.clone(),
            meta: input.meta.clone(),
            created_at: input.created_at,
        })
    }

    pub fn list_bot_chat_messages(
        &self,
        chat_id: &str,
        limit: usize,
    ) -> StorageResult<Vec<BotChatMessageRecord>> {
        let conn = self.lock_conn();
        let cap = limit.clamp(1, 2000) as i64;
        let mut stmt = conn.prepare(
            "SELECT id, chat_id, role, author_bot, text, mentions_json,
                    work_item_id, gate_id, outbox_id, meta_json, created_at
             FROM (
               SELECT rowid, id, chat_id, role, author_bot, text, mentions_json,
                      work_item_id, gate_id, outbox_id, meta_json, created_at
               FROM bot_chat_messages
               WHERE chat_id = ?1
               ORDER BY created_at DESC, rowid DESC
               LIMIT ?2
             )
             ORDER BY created_at ASC, rowid ASC",
        )?;
        let rows = stmt
            .query_map(params![chat_id, cap], row_to_message)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Deletes messages in `chat_id` after `anchor_message_id` (or starting at `anchor_message_id`
    /// when `keep_anchor` is false, e.g. for edit-and-resend).
    pub fn truncate_bot_chat_messages(
        &self,
        chat_id: &str,
        anchor_message_id: &str,
        keep_anchor: bool,
    ) -> StorageResult<usize> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let anchor: Option<(i64, i64)> = tx
            .query_row(
                "SELECT created_at, rowid FROM bot_chat_messages WHERE chat_id = ?1 AND id = ?2",
                params![chat_id, anchor_message_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        let deleted = match anchor {
            Some((ts, rowid)) => {
                if keep_anchor {
                    tx.execute(
                        "DELETE FROM bot_chat_messages
                         WHERE chat_id = ?1 AND (created_at > ?2 OR (created_at = ?2 AND rowid > ?3))",
                        params![chat_id, ts, rowid],
                    )?
                } else {
                    tx.execute(
                        "DELETE FROM bot_chat_messages
                         WHERE chat_id = ?1 AND (created_at > ?2 OR (created_at = ?2 AND rowid >= ?3))",
                        params![chat_id, ts, rowid],
                    )?
                }
            }
            None => 0,
        };
        tx.commit()?;
        Ok(deleted)
    }

    pub fn fork_bot_chat_thread(
        &self,
        source_chat_id: &str,
        through_message_id: &str,
        new_chat_id: &str,
        now_ms: i64,
    ) -> StorageResult<Vec<BotChatMessageRecord>> {
        self.assert_active()?;
        let existing = self.list_bot_chat_messages(source_chat_id, 2000)?;
        let slice = match existing.iter().position(|m| m.id == through_message_id) {
            Some(idx) => &existing[..=idx],
            None => &existing[..],
        };
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT OR REPLACE INTO bot_chat_threads (id, kind, title, members_json, updated_at)
             VALUES (?1, 'fork', ?2, '[]', ?3)",
            params![new_chat_id, format!("Fork of {source_chat_id}"), now_ms],
        )?;
        let mut out = Vec::with_capacity(slice.len() + 1);
        for (idx, msg) in slice.iter().enumerate() {
            let new_id = format!("{new_chat_id}:m{idx}");
            let mentions_json = serde_json::to_string(&msg.mentions)?;
            let meta_json = msg.meta.as_ref().map(serde_json::to_string).transpose()?;
            tx.execute(
                "INSERT INTO bot_chat_messages
                   (id, chat_id, role, author_bot, text, mentions_json, work_item_id, gate_id, outbox_id, meta_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    new_id,
                    new_chat_id,
                    msg.role,
                    msg.author_bot,
                    msg.text,
                    mentions_json,
                    msg.work_item_id,
                    msg.gate_id,
                    msg.outbox_id,
                    meta_json,
                    msg.created_at,
                ],
            )?;
            let mut cloned = msg.clone();
            cloned.id = new_id;
            cloned.chat_id = new_chat_id.to_string();
            out.push(cloned);
        }
        let notice_id = format!("{new_chat_id}:notice");
        let notice_text = format!("Forked from {source_chat_id} ({} turns).", slice.len());
        tx.execute(
            "INSERT INTO bot_chat_messages
               (id, chat_id, role, author_bot, text, mentions_json, work_item_id, gate_id, outbox_id, meta_json, created_at)
             VALUES (?1, ?2, 'system', 'system', ?3, '[]', NULL, NULL, NULL, NULL, ?4)",
            params![notice_id, new_chat_id, notice_text, now_ms],
        )?;
        out.push(BotChatMessageRecord {
            id: notice_id,
            chat_id: new_chat_id.to_string(),
            role: "system".into(),
            author_bot: Some("system".into()),
            text: notice_text,
            mentions: vec![],
            work_item_id: None,
            gate_id: None,
            outbox_id: None,
            meta: None,
            created_at: now_ms,
        });
        tx.commit()?;
        Ok(out)
    }

    pub fn search_bot_chat_messages(
        &self,
        query: &str,
        limit: usize,
    ) -> StorageResult<Vec<BotChatMessageRecord>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let pattern = format!("%{}%", trimmed.to_ascii_lowercase());
        let cap = limit.clamp(1, 100) as i64;
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, chat_id, role, author_bot, text, mentions_json,
                    work_item_id, gate_id, outbox_id, meta_json, created_at
             FROM bot_chat_messages
             WHERE LOWER(text) LIKE ?1
             ORDER BY created_at DESC, rowid DESC
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![pattern, cap], row_to_message)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Idempotent import of legacy `localStorage` bot chat messages (INSERT OR IGNORE).
    pub fn import_legacy_bot_chat_messages(
        &self,
        messages: &[NewBotChatMessageInput],
        group_members: &[String],
        now_ms: i64,
    ) -> StorageResult<usize> {
        self.assert_active()?;
        let mut conn = self.lock_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !group_members.is_empty() {
            let members_json = serde_json::to_string(group_members)?;
            tx.execute(
                "INSERT INTO bot_chat_threads (id, kind, title, members_json, updated_at)
                 VALUES ('group:war-room', 'group', 'Multi-Bot War Room', ?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET
                   members_json = excluded.members_json,
                   updated_at = MAX(bot_chat_threads.updated_at, excluded.updated_at)",
                params![members_json, now_ms],
            )?;
        }
        let mut inserted = 0usize;
        for msg in messages {
            let kind = infer_thread_kind(&msg.chat_id);
            tx.execute(
                "INSERT OR IGNORE INTO bot_chat_threads (id, kind, title, members_json, updated_at)
                 VALUES (?1, ?2, NULL, '[]', ?3)",
                params![msg.chat_id, kind, msg.created_at],
            )?;
            let mentions_json = serde_json::to_string(&msg.mentions)?;
            let meta_json = msg.meta.as_ref().map(serde_json::to_string).transpose()?;
            let n = tx.execute(
                "INSERT OR IGNORE INTO bot_chat_messages
                   (id, chat_id, role, author_bot, text, mentions_json, work_item_id, gate_id, outbox_id, meta_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    msg.id,
                    msg.chat_id,
                    msg.role,
                    msg.author_bot,
                    msg.text,
                    mentions_json,
                    msg.work_item_id,
                    msg.gate_id,
                    msg.outbox_id,
                    meta_json,
                    msg.created_at,
                ],
            )?;
            inserted += n;
        }
        tx.commit()?;
        Ok(inserted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bot_chats_round_trip_truncate_fork_search_and_idempotent_import() {
        let db = CoreDb::open_in_memory().unwrap();
        let m1 = db
            .append_bot_chat_message(&NewBotChatMessageInput {
                id: "m1".into(),
                chat_id: "group:war-room".into(),
                role: "user".into(),
                author_bot: Some("user".into()),
                text: "@app fix invoice rounding".into(),
                mentions: vec!["app".into()],
                work_item_id: None,
                gate_id: None,
                outbox_id: None,
                meta: None,
                created_at: 1000,
            })
            .unwrap();
        let _m2 = db
            .append_bot_chat_message(&NewBotChatMessageInput {
                id: "m2".into(),
                chat_id: "group:war-room".into(),
                role: "assistant".into(),
                author_bot: Some("app".into()),
                text: "Completed invoice rounding with critic pass.".into(),
                mentions: vec![],
                work_item_id: Some("wi-1".into()),
                gate_id: Some("gate-wi-1".into()),
                outbox_id: None,
                meta: Some(serde_json::json!({ "state": "review_ready" })),
                created_at: 2000,
            })
            .unwrap();
        assert_eq!(m1.id, "m1");
        let list = db.list_bot_chat_messages("group:war-room", 50).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].gate_id.as_deref(), Some("gate-wi-1"));

        let hits = db.search_bot_chat_messages("rounding", 10).unwrap();
        assert_eq!(hits.len(), 2);

        let forked = db
            .fork_bot_chat_thread("group:war-room", "m1", "fork:war:1", 3000)
            .unwrap();
        assert_eq!(forked.len(), 2); // m1 + system fork notice

        let removed = db
            .truncate_bot_chat_messages("group:war-room", "m1", true)
            .unwrap();
        assert_eq!(removed, 1);
        assert_eq!(
            db.list_bot_chat_messages("group:war-room", 50).unwrap().len(),
            1
        );

        // Idempotent legacy import skips already-present m1.
        let imported = db
            .import_legacy_bot_chat_messages(
                &[NewBotChatMessageInput {
                    id: "m1".into(),
                    chat_id: "group:war-room".into(),
                    role: "user".into(),
                    author_bot: Some("user".into()),
                    text: "dup".into(),
                    mentions: vec![],
                    work_item_id: None,
                    gate_id: None,
                    outbox_id: None,
                    meta: None,
                    created_at: 1000,
                }],
                &["cos".into(), "app".into()],
                4000,
            )
            .unwrap();
        assert_eq!(imported, 0);
    }
}
