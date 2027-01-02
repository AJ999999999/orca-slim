//! Native MindTree engine for `orca-slim`:
//! - 5 tree invariants (finalize guard, ancestor auto-unlock, human-edit protection, cycle check, 1:1 leaf rollup)
//! - Cache-safe PromptIR `TurnDelta` near-neighbor context builder & stripper
//! - 0-LLM leaf distillation from `FlowCard` / `CardSummary`
//! - Memory & governance hooks (`v2_notes` `decision`/`dead_end`, `STATE.md`, `knowledge_entries`)
//! - Live RPC handlers (`v2.mindtree.*`) and `EventBus` broadcasts (`v2.mindtree.updated`)

use crate::dispatch::DaemonState;
use crate::store::{CardRow, CardSummary, MindNodeRow, MindTreeRow, NoteRow};
use crate::working_state::{persist_working_state, project_slug, WorkingStateSnapshot};
use chrono::Utc;
use orca_protocol::{
    DaemonNotification, FlowCard, MaterialFact, MindNodeRecord, MindNodeRole, MindNodeStatus,
    MindTreeRecord, MindTreeUpdatedNotification, WorkerCardCapsule,
};
use orca_storage::NewKnowledgeEntryInput;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

pub const MINDTREE_CTX_START: &str = "<!-- orca-mindtree-context:start -->";
pub const MINDTREE_CTX_END: &str = "<!-- orca-mindtree-context:end -->";
pub const MAX_LINEAGE_ITEMS: usize = 12;
pub const MAX_LINEAGE_CHARS: usize = 1_800;
pub const MAX_REF_NODES: usize = 8;
const MAX_CONCLUSION_CHARS: usize = 180;
const DEAD_END_TTL_MS: i64 = 45 * 86_400 * 1_000;

fn internal(err: impl std::fmt::Display) -> (i32, String) {
    (-32000, err.to_string())
}

fn truncate_chars(raw: &str, max_chars: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = collapsed.chars().take(keep).collect();
    out.push('…');
    out
}

fn short_id(prefix: &str) -> String {
    format!("{prefix}-{}", &Uuid::new_v4().simple().to_string()[..8])
}

fn node_key(node: &MindNodeRow) -> String {
    let suffix = &node.id[node.id.len().saturating_sub(4)..].to_ascii_uppercase();
    format!("MT-{suffix}")
}

fn publish_mindtree_updated(
    state: &DaemonState,
    tree_id: &str,
    project_id: &str,
    node_id: Option<&str>,
    reason: &str,
) {
    state.event_bus.publish(DaemonNotification::MindTreeUpdated(
        MindTreeUpdatedNotification {
            tree_id: tree_id.to_string(),
            project_id: project_id.to_string(),
            node_id: node_id.map(str::to_string),
            reason: reason.to_string(),
            timestamp: Utc::now().timestamp_millis(),
        },
    ));
}

// ---------------------------------------------------------------------------
// 5 Mandatory Tree Invariants (pure, testable helpers)
// ---------------------------------------------------------------------------

/// Invariant 1: Cannot finalize (`decided`/`rejected`) a node while any descendant is open.
pub fn validate_node_can_finalize(
    nodes: &[MindNodeRow],
    node_id: &str,
) -> Result<(), Vec<(String, String)>> {
    let children_map = build_children_map(nodes);
    let by_id: HashMap<&str, &MindNodeRow> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut stack = children_map
        .get(node_id)
        .cloned()
        .unwrap_or_default();
    let mut visited = HashSet::new();
    let mut blocking = Vec::new();
    while let Some(cid) = stack.pop() {
        if !visited.insert(cid) {
            continue;
        }
        if let Some(child) = by_id.get(cid) {
            if MindNodeStatus::from_str_lossy(&child.status).is_open() {
                blocking.push((child.id.clone(), child.title.clone()));
            }
            if let Some(grand) = children_map.get(cid) {
                stack.extend(grand.iter().copied());
            }
        }
    }
    if blocking.is_empty() {
        Ok(())
    } else {
        Err(blocking)
    }
}

/// Invariant 2: Collect terminal (`decided`/`rejected`) ancestors to auto-unlock when adding
/// a child or continuing a branch. Preserves existing conclusions.
pub fn collect_ancestors_to_unlock(
    nodes: &[MindNodeRow],
    start_parent_id: Option<&str>,
) -> Vec<String> {
    let by_id: HashMap<&str, &MindNodeRow> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut out = Vec::new();
    let mut cur = start_parent_id;
    let mut seen = HashSet::new();
    while let Some(pid) = cur {
        if !seen.insert(pid) {
            break;
        }
        let Some(parent) = by_id.get(pid) else {
            break;
        };
        if MindNodeStatus::from_str_lossy(&parent.status).is_terminal() {
            out.push(parent.id.clone());
        }
        cur = parent.parent_id.as_deref();
    }
    out
}

pub fn unlocked_status_for_node(node: &MindNodeRow) -> &'static str {
    if node.dispatch_count > 0 || !node.conclusion.trim().is_empty() {
        "waiting"
    } else {
        "todo"
    }
}

/// Invariant 3: Protect human-edited conclusions by staging automated updates in
/// `pending_auto_conclusion` instead of overwriting `conclusion`.
pub fn apply_auto_conclusion(node: &mut MindNodeRow, auto_text: &str) -> bool {
    let clean = truncate_chars(auto_text, MAX_CONCLUSION_CHARS);
    if clean.is_empty() {
        return false;
    }
    if node.conclusion_edited_by_user != 0 {
        if node.conclusion.trim() == clean {
            let changed = node.pending_auto_conclusion.is_some();
            node.pending_auto_conclusion = None;
            return changed;
        }
        if node.pending_auto_conclusion.as_deref() == Some(clean.as_str()) {
            return false;
        }
        node.pending_auto_conclusion = Some(clean);
        return true;
    }
    if node.conclusion == clean && node.pending_auto_conclusion.is_none() {
        return false;
    }
    node.conclusion = clean;
    node.pending_auto_conclusion = None;
    true
}

/// Invariant 4: Reject reparenting the root node, self-parenting, missing parent, or cycles.
pub fn validate_reparent(
    nodes: &[MindNodeRow],
    root_id: &str,
    node_id: &str,
    new_parent_id: &str,
) -> Result<(), String> {
    if node_id == root_id {
        return Err("Cannot reparent the root node.".into());
    }
    if node_id == new_parent_id {
        return Err("Cannot move a node under itself.".into());
    }
    let by_id: HashMap<&str, &MindNodeRow> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    if !by_id.contains_key(node_id) {
        return Err(format!("Node not found: {node_id}"));
    }
    if !by_id.contains_key(new_parent_id) {
        return Err(format!("Target parent not found: {new_parent_id}"));
    }
    let mut cur = Some(new_parent_id);
    let mut seen = HashSet::new();
    while let Some(pid) = cur {
        if !seen.insert(pid) {
            break;
        }
        if pid == node_id {
            return Err("Cannot move a node under its own descendant (cycle detected).".into());
        }
        cur = by_id.get(pid).and_then(|n| n.parent_id.as_deref());
    }
    Ok(())
}

/// Invariant 5: 1-to-1 effective-leaf parent rollup (keyed once per effective terminal leaf id,
/// never accumulating intermediate parent summaries).
pub fn compute_parent_rollup(nodes: &[MindNodeRow], parent_id: &str) -> Option<String> {
    let children_map = build_children_map(nodes);
    let by_id: HashMap<&str, &MindNodeRow> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut direct_children = children_map.get(parent_id).cloned().unwrap_or_default();
    if direct_children.is_empty() {
        return None;
    }
    direct_children.sort_by(|a, b| {
        let na = by_id[a];
        let nb = by_id[b];
        na.sort_order.cmp(&nb.sort_order).then(na.created_at.cmp(&nb.created_at))
    });

    let mut seen_leaves = HashSet::new();
    let mut parts = Vec::new();
    for cid in direct_children {
        collect_effective_terminal_leaves(
            cid,
            &children_map,
            &by_id,
            &mut seen_leaves,
            &mut parts,
        );
    }
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(" · ");
    Some(truncate_chars(&joined, MAX_CONCLUSION_CHARS))
}

fn collect_effective_terminal_leaves<'a>(
    node_id: &'a str,
    children_map: &HashMap<&'a str, Vec<&'a str>>,
    by_id: &HashMap<&'a str, &'a MindNodeRow>,
    seen_leaves: &mut HashSet<&'a str>,
    out: &mut Vec<String>,
) {
    let Some(node) = by_id.get(node_id) else {
        return;
    };
    let mut child_ids = children_map.get(node_id).cloned().unwrap_or_default();
    child_ids.sort_by(|a, b| {
        let na = by_id[a];
        let nb = by_id[b];
        na.sort_order.cmp(&nb.sort_order).then(na.created_at.cmp(&nb.created_at))
    });

    let before = out.len();
    for cid in child_ids {
        collect_effective_terminal_leaves(cid, children_map, by_id, seen_leaves, out);
    }
    let added_descendant = out.len() > before;

    if !added_descendant {
        let st = MindNodeStatus::from_str_lossy(&node.status);
        if st.is_terminal() && seen_leaves.insert(node.id.as_str()) {
            let marker = if st == MindNodeStatus::Rejected { "✗" } else { "✓" };
            let detail = if st == MindNodeStatus::Rejected {
                if node.reject_reason.trim().is_empty() {
                    node.conclusion.trim()
                } else {
                    node.reject_reason.trim()
                }
            } else {
                node.conclusion.trim()
            };
            if detail.is_empty() {
                out.push(format!("[{marker} {}]", truncate_chars(&node.title, 28)));
            } else {
                out.push(format!(
                    "[{marker} {}] {}",
                    truncate_chars(&node.title, 22),
                    truncate_chars(detail, 42)
                ));
            }
        }
    }
}

fn build_children_map<'a>(nodes: &'a [MindNodeRow]) -> HashMap<&'a str, Vec<&'a str>> {
    let mut map: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
    for n in nodes {
        if let Some(ref pid) = n.parent_id {
            map.entry(pid.as_str()).or_default().push(n.id.as_str());
        }
    }
    map
}

pub fn collect_subtree_ids(nodes: &[MindNodeRow], root_id: &str) -> Vec<String> {
    let children_map = build_children_map(nodes);
    let mut out = Vec::new();
    let mut stack = vec![root_id];
    let mut seen = HashSet::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        out.push(id.to_string());
        if let Some(children) = children_map.get(id) {
            stack.extend(children.iter().copied());
        }
    }
    out
}

fn collect_ancestor_ids(nodes: &[MindNodeRow], start_parent_id: Option<&str>) -> Vec<String> {
    let by_id: HashMap<&str, &MindNodeRow> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let mut out = Vec::new();
    let mut cur = start_parent_id;
    let mut seen = HashSet::new();
    while let Some(pid) = cur {
        if !seen.insert(pid) {
            break;
        }
        let Some(node) = by_id.get(pid) else {
            break;
        };
        out.push(node.id.clone());
        cur = node.parent_id.as_deref();
    }
    out
}

// ---------------------------------------------------------------------------
// Cache-safe PromptIR TurnDelta Near-Neighbor Context Builder & Stripper
// ---------------------------------------------------------------------------

pub fn build_mindtree_turn_delta(
    tree: &MindTreeRow,
    nodes: &[MindNodeRow],
    target_node_id: &str,
) -> String {
    let by_id: HashMap<&str, &MindNodeRow> = nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    let Some(target) = by_id.get(target_node_id).copied() else {
        return String::new();
    };
    let children_map = build_children_map(nodes);

    let header = format!(
        "{MINDTREE_CTX_START}\nMindTree: {} | Node: {} \"{}\"\n",
        truncate_chars(&tree.title, 72),
        target.role,
        truncate_chars(&target.title, 72)
    );
    let footer = format!("{MINDTREE_CTX_END}");
    let mut body = String::new();
    let mut item_count = 0usize;

    let try_push = |section_header: &str,
                    section_lines: &[String],
                    body: &mut String,
                    item_count: &mut usize| {
        if section_lines.is_empty() || *item_count >= MAX_LINEAGE_ITEMS {
            return;
        }
        let hdr_line = format!("{section_header}\n");
        if header.len() + body.len() + hdr_line.len() + footer.len() >= MAX_LINEAGE_CHARS {
            return;
        }
        let mut added_hdr = false;
        for line in section_lines {
            if *item_count >= MAX_LINEAGE_ITEMS {
                break;
            }
            let next_len = header.len()
                + body.len()
                + if added_hdr { 0 } else { hdr_line.len() }
                + line.len()
                + 1
                + footer.len();
            if next_len > MAX_LINEAGE_CHARS {
                break;
            }
            if !added_hdr {
                body.push_str(&hdr_line);
                added_hdr = true;
            }
            body.push_str(line);
            body.push('\n');
            *item_count += 1;
        }
    };

    // 1. Direct ancestors (closest parent first -> root)
    let mut ancestor_lines = Vec::new();
    let mut cur = target.parent_id.as_deref();
    let mut seen_anc = HashSet::new();
    while let Some(pid) = cur {
        if !seen_anc.insert(pid) {
            break;
        }
        let Some(anc) = by_id.get(pid) else {
            break;
        };
        let summary = if !anc.conclusion.trim().is_empty() {
            anc.conclusion.trim()
        } else if anc.id == tree.root_node_id && !tree.main_plan_summary.trim().is_empty() {
            tree.main_plan_summary.trim()
        } else {
            ""
        };
        if !summary.is_empty() {
            ancestor_lines.push(format!(
                "- [{}] {}: {}",
                anc.role,
                truncate_chars(&anc.title, 48),
                truncate_chars(summary, 110)
            ));
        }
        cur = anc.parent_id.as_deref();
    }
    try_push("Ancestors (direct):", &ancestor_lines, &mut body, &mut item_count);

    // 2. Own decided/rejected descendants
    let mut desc_lines = Vec::new();
    let mut stack = children_map
        .get(target_node_id)
        .cloned()
        .unwrap_or_default();
    let mut seen_desc = HashSet::new();
    while let Some(cid) = stack.pop() {
        if !seen_desc.insert(cid) {
            continue;
        }
        if let Some(child) = by_id.get(cid) {
            let st = MindNodeStatus::from_str_lossy(&child.status);
            if st.is_terminal() {
                let text = if st == MindNodeStatus::Rejected && !child.reject_reason.trim().is_empty() {
                    child.reject_reason.trim()
                } else {
                    child.conclusion.trim()
                };
                if !text.is_empty() {
                    desc_lines.push(format!(
                        "- [{}] {}: {}",
                        if st == MindNodeStatus::Rejected { "rejected" } else { child.role.as_str() },
                        truncate_chars(&child.title, 44),
                        truncate_chars(text, 100)
                    ));
                }
            }
            if let Some(grand) = children_map.get(cid) {
                stack.extend(grand.iter().copied());
            }
        }
    }
    try_push("Own Decided Descendants:", &desc_lines, &mut body, &mut item_count);

    // 3. Immediate siblings (decided/rejected)
    let mut sibling_lines = Vec::new();
    if let Some(ref pid) = target.parent_id {
        if let Some(sibs) = children_map.get(pid.as_str()) {
            for sid in sibs {
                if *sid == target.id {
                    continue;
                }
                if let Some(sib) = by_id.get(sid) {
                    let st = MindNodeStatus::from_str_lossy(&sib.status);
                    if st.is_terminal() {
                        let text = if st == MindNodeStatus::Rejected && !sib.reject_reason.trim().is_empty() {
                            sib.reject_reason.trim()
                        } else {
                            sib.conclusion.trim()
                        };
                        if !text.is_empty() {
                            sibling_lines.push(format!(
                                "- [{}] {}: {}",
                                if st == MindNodeStatus::Rejected { "rejected" } else { sib.role.as_str() },
                                truncate_chars(&sib.title, 44),
                                truncate_chars(text, 100)
                            ));
                        }
                    }
                }
            }
        }
    }
    try_push(
        "Immediate Siblings (decided/rejected):",
        &sibling_lines,
        &mut body,
        &mut item_count,
    );

    // Reference nodes (up to 8, ID + session + 1-line summary for on-demand MCP lookup)
    let ref_ids = target.ref_node_ids();
    let mut ref_lines = Vec::new();
    for rid in ref_ids.into_iter().take(MAX_REF_NODES) {
        if let Some(rn) = by_id.get(rid.as_str()) {
            let sid = rn.session_id.as_deref().unwrap_or("none");
            let sum = if !rn.conclusion.trim().is_empty() {
                rn.conclusion.trim()
            } else {
                rn.title.trim()
            };
            ref_lines.push(format!(
                "- {} session={} — {}",
                node_key(rn),
                sid,
                truncate_chars(sum, 90)
            ));
        }
    }
    if !ref_lines.is_empty() {
        let ref_hdr = "Reference Nodes (pull details via orca_vault_search / orca_state_get):\n";
        body.push_str(ref_hdr);
        for line in ref_lines {
            body.push_str(&line);
            body.push('\n');
        }
    }

    format!("\n\n{header}{body}{footer}")
}

/// Strip `<!-- orca-mindtree-context:start --> ... <!-- orca-mindtree-context:end -->` spans
/// so Chat UI bubbles, Vault FTS5, and Trajectory Harvester stay noise-free.
pub fn strip_mindtree_context_block(content: &str) -> String {
    let mut out = content.to_string();
    while let Some(start) = out.find(MINDTREE_CTX_START) {
        let Some(rel_end) = out[start..].find(MINDTREE_CTX_END) else {
            break;
        };
        let end = start + rel_end + MINDTREE_CTX_END.len();
        let before = out[..start].trim_end();
        let after = out[end..].trim_start();
        out = match (before.is_empty(), after.is_empty()) {
            (true, true) => String::new(),
            (true, false) => after.to_string(),
            (false, true) => before.to_string(),
            (false, false) => format!("{before}\n\n{after}"),
        };
    }
    out
}

// ---------------------------------------------------------------------------
// 0-LLM Leaf Distillation from FlowCard / CardSummary
// ---------------------------------------------------------------------------

pub fn extract_leaf_conclusion_from_card(card: &CardRow) -> String {
    let payload: Value = serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
    if let Some(fc_val) = payload.get("flow_card") {
        if let Ok(fc) = serde_json::from_value::<FlowCard>(fc_val.clone()) {
            let line = match &fc.capsule {
                WorkerCardCapsule::MergeLite { impact, .. } => impact.clone(),
                WorkerCardCapsule::Briefing {
                    headline,
                    recommendation,
                    ..
                } => {
                    if !headline.trim().is_empty() {
                        headline.clone()
                    } else {
                        recommendation.clone().unwrap_or_default()
                    }
                }
                WorkerCardCapsule::DecisionFork {
                    discovery, options, ..
                } => {
                    let chosen_label = payload
                        .get("resolution")
                        .and_then(|r| r.get("choice_label"))
                        .and_then(Value::as_str);
                    if let Some(cl) = chosen_label {
                        if let Some(opt) = options
                            .iter()
                            .find(|o| o.title.eq_ignore_ascii_case(cl))
                        {
                            format!("{}: {}", opt.title, opt.gets)
                        } else {
                            cl.to_string()
                        }
                    } else if !discovery.trim().is_empty() {
                        discovery.clone()
                    } else {
                        options
                            .iter()
                            .find(|o| o.recommended)
                            .or_else(|| options.first())
                            .map(|o| format!("{}: {}", o.title, o.gets))
                            .unwrap_or_default()
                    }
                }
                WorkerCardCapsule::BenchmarkPerf { change_chips, .. } => {
                    let kpi = fc
                        .hydrated
                        .benchmark
                        .as_ref()
                        .and_then(|b| b.kpis.first())
                        .map(|k| {
                            if !k.delta.trim().is_empty() {
                                format!("{} {}", k.label, k.delta)
                            } else {
                                format!("{} {}", k.label, k.after)
                            }
                        })
                        .unwrap_or_default();
                    let chip = change_chips.first().cloned().unwrap_or_default();
                    [kpi, chip]
                        .into_iter()
                        .filter(|s| !s.trim().is_empty())
                        .collect::<Vec<_>>()
                        .join(" · ")
                }
                WorkerCardCapsule::VisualUi { report_path, .. } => {
                    let passed = fc
                        .hydrated
                        .proof_pills
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .filter(|p| p.status == "passed")
                        .map(|p| p.label.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    let surface = fc
                        .hydrated
                        .touched_files
                        .as_deref()
                        .and_then(|fs| fs.first())
                        .map(|f| f.path.as_str())
                        .unwrap_or(report_path.as_str());
                    if !passed.is_empty() {
                        format!("{passed} · {surface}")
                    } else {
                        format!("Visual report: {surface}")
                    }
                }
                WorkerCardCapsule::OutboxAction { targets, .. } => {
                    let refs = targets
                        .iter()
                        .take(3)
                        .map(|t| {
                            let st = t.status.as_deref().unwrap_or("staged");
                            format!("{} ({st})", t.target_ref)
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    if refs.is_empty() {
                        fc.title.clone()
                    } else {
                        refs
                    }
                }
                WorkerCardCapsule::Watchdog { trigger, .. } => trigger.clone(),
            };
            let trimmed = truncate_chars(&line, MAX_CONCLUSION_CHARS);
            if !trimmed.is_empty() {
                return trimmed;
            }
        }
    }

    if let Ok(summary) = serde_json::from_str::<CardSummary>(&card.summary_json) {
        let done = truncate_chars(&summary.ten_second_box.done, MAX_CONCLUSION_CHARS);
        if !done.is_empty() {
            return done;
        }
    }
    truncate_chars(&card.title, MAX_CONCLUSION_CHARS)
}

// ---------------------------------------------------------------------------
// Deterministic Option Splitter (for `node.split_options` & `fork_from_card`)
// ---------------------------------------------------------------------------

pub fn parse_split_options(raw_text: &str, default_role: &str) -> Vec<(String, String, String)> {
    let role = MindNodeRole::from_str_lossy(default_role);
    let safe_role = if role == MindNodeRole::Root {
        "decision"
    } else {
        role.as_str()
    };
    let mut out = Vec::new();
    for line in raw_text.lines() {
        let mut s = line.trim();
        if s.is_empty() {
            continue;
        }
        // Strip markdown bullets (`- `, `* `) or numbered prefixes (`1. `, `2) `).
        if let Some(rest) = s.strip_prefix("- ").or_else(|| s.strip_prefix("* ")) {
            s = rest.trim();
        } else if let Some(pos) = s.find(|c: char| c == '.' || c == ')') {
            if pos > 0 && pos <= 3 && s[..pos].chars().all(|c| c.is_ascii_digit()) {
                s = s[pos + 1..].trim();
            }
        }
        if s.is_empty() {
            continue;
        }
        let (title, prompt) = if let Some((head, tail)) = s.split_once(':').or_else(|| s.split_once(" — ")) {
            (truncate_chars(head, 64), tail.trim().to_string())
        } else {
            (truncate_chars(s, 64), s.to_string())
        };
        out.push((title, prompt, safe_role.to_string()));
        if out.len() >= 8 {
            break;
        }
    }
    out
}

pub fn extract_options_from_card(card: &CardRow) -> Vec<(String, String, String)> {
    let payload: Value = serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
    if let Some(fc_val) = payload.get("flow_card") {
        if let Ok(fc) = serde_json::from_value::<FlowCard>(fc_val.clone()) {
            match fc.capsule {
                WorkerCardCapsule::DecisionFork { options, .. } => {
                    return options
                        .into_iter()
                        .take(8)
                        .map(|o| {
                            let prompt = format!(
                                "{}\nGets: {}\nTrade-off: {}",
                                o.title, o.gets, o.trade_off
                            );
                            (truncate_chars(&o.title, 64), prompt, "decision".to_string())
                        })
                        .collect();
                }
                WorkerCardCapsule::Briefing {
                    highlights,
                    suggested_next,
                    ..
                } => {
                    let src = if !suggested_next.is_empty() {
                        suggested_next
                    } else {
                        highlights
                    };
                    return src
                        .into_iter()
                        .take(6)
                        .map(|h| (truncate_chars(&h, 64), h, "explore".to_string()))
                        .collect();
                }
                _ => {}
            }
        }
    }
    if let Some(choices) = payload.get("choices").and_then(Value::as_array) {
        let mut out = Vec::new();
        for c in choices.iter().take(6) {
            let label = c.get("label").and_then(Value::as_str).unwrap_or("").trim();
            if label.is_empty() {
                continue;
            }
            let summary = c.get("summary").and_then(Value::as_str).unwrap_or(label);
            out.push((truncate_chars(label, 64), summary.to_string(), "decision".to_string()));
        }
        if !out.is_empty() {
            return out;
        }
    }
    Vec::new()
}

// ---------------------------------------------------------------------------
// Memory & Governance Integration (`v2_notes`, `STATE.md`, `knowledge_entries`)
// ---------------------------------------------------------------------------

pub fn record_node_finalized_memory(
    state: &DaemonState,
    tree: &MindTreeRow,
    node: &MindNodeRow,
    status: MindNodeStatus,
) -> anyhow::Result<()> {
    let now_rfc = Utc::now().to_rfc3339();
    let now_ms = Utc::now().timestamp_millis();
    let project_name = state
        .core_db
        .get_project(&tree.project_id)
        .ok()
        .flatten()
        .map(|p| p.name)
        .unwrap_or_else(|| tree.project_id.clone());
    let slug = project_slug(&project_name);

    match status {
        MindNodeStatus::Decided => {
            let body = if node.conclusion.trim().is_empty() {
                node.title.clone()
            } else {
                node.conclusion.clone()
            };
            let note = NoteRow {
                id: format!("mt-dec-{}", node.id),
                scope: tree.project_id.clone(),
                run_id: node.run_id.clone(),
                kind: "decision".into(),
                subject: format!("MindTree · {}", truncate_chars(&node.title, 72)),
                body: body.clone(),
                meta_json: json!({
                    "source": "mindtree",
                    "tree_id": tree.id,
                    "node_id": node.id,
                    "role": node.role,
                })
                .to_string(),
                disposition: "active".into(),
                kripke: "true".into(),
                valid_to: None,
                superseded_by: None,
                expires_at: None,
                decay: 1.0,
                pinned: 1,
                cluster_key: Some(format!("mindtree:{}:{}", tree.id, node.id)),
                source_event_id: format!("mindtree:decide:{}", node.id),
                created_at: now_rfc,
            };
            state.v2.store.upsert_note(&tree.project_id, &note)?;

            let snap = WorkingStateSnapshot {
                project_slug: slug.clone(),
                project_name: project_name.clone(),
                registered_project_id: Some(tree.project_id.clone()),
                last_session_id: node
                    .session_id
                    .clone()
                    .or_else(|| tree.main_session_id.clone())
                    .unwrap_or_else(|| tree.id.clone()),
                client_label: "MindTree".into(),
                active_goal: Some(format!("{}: {}", tree.title, node.title)),
                verified_outputs: vec![],
                open_blockers: vec![],
                resume_next_step: Some(truncate_chars(&body, 180)),
                updated_at_ms: now_ms,
            };
            let ledger_dir = state
                .v2
                .ledger_lessons_path
                .parent()
                .unwrap_or_else(|| state.v2.store.data_dir());
            let _ = persist_working_state(ledger_dir, &state.self_writes, &state.core_db, &snap);

            let input = NewKnowledgeEntryInput {
                id: format!("mt-adr-{}", node.id),
                scope: "app".into(),
                scope_id: Some(slug.clone()),
                kind: "ruling".into(),
                status: "candidate".into(),
                trust_tier: "advisory".into(),
                title: format!("Decision: {}", truncate_chars(&node.title, 72)),
                body: body.clone(),
                applies_when: Some(format!("Tree '{}' ({project_name})", tree.title)),
                failure_boundary: Some("Verify if architecture or constraints changed".into()),
                provenance_json: json!({
                    "source": "mindtree",
                    "tree_id": tree.id,
                    "node_id": node.id,
                    "role": node.role,
                    "session_id": node.session_id,
                })
                .to_string(),
                evidence_status: "verified".into(),
                evidence_ref: Some(format!("mindtree://{}/{}", tree.id, node.id)),
                conflict_with: None,
                manual_override: false,
                expires_at: None,
                now_ms,
                source_file: None,
                source_hash: None,
                trigger_traits: vec!["axis:project".into(), slug],
                authority_level: "project_adr".into(),
                superseded_by: None,
                invalidates_when: None,
                last_verified_at: Some(now_ms),
                material_facts: vec![MaterialFact::new(
                    truncate_chars(&body, 180),
                    body,
                    format!("mindtree://{}/{}", tree.id, node.id),
                )],
                narrowing_clauses: vec![],
            };
            if let Ok(saved) = state.core_db.upsert_ledger_knowledge_entry(&input, false) {
                let _ = state.index_db.upsert_knowledge_fts(
                    &saved.id,
                    &saved.scope,
                    saved.scope_id.as_deref(),
                    &saved.kind,
                    &saved.status,
                    &saved.trust_tier,
                    &saved.title,
                    &saved.body,
                    saved.updated_at,
                );
            }
        }
        MindNodeStatus::Rejected => {
            let reason = if !node.reject_reason.trim().is_empty() {
                node.reject_reason.clone()
            } else if !node.conclusion.trim().is_empty() {
                node.conclusion.clone()
            } else {
                format!("Rejected approach: {}", node.title)
            };
            let note = NoteRow {
                id: format!("mt-dead-{}", node.id),
                scope: tree.project_id.clone(),
                run_id: node.run_id.clone(),
                kind: "dead_end".into(),
                subject: format!("Dead End · {}", truncate_chars(&node.title, 72)),
                body: reason.clone(),
                meta_json: json!({
                    "source": "mindtree",
                    "tree_id": tree.id,
                    "node_id": node.id,
                    "role": node.role,
                })
                .to_string(),
                disposition: "active".into(),
                kripke: "false".into(),
                valid_to: None,
                superseded_by: None,
                expires_at: None,
                decay: 1.0,
                pinned: 0,
                cluster_key: Some(format!("mindtree:dead_end:{}:{}", tree.id, node.id)),
                source_event_id: format!("mindtree:reject:{}", node.id),
                created_at: now_rfc,
            };
            state.v2.store.upsert_note(&tree.project_id, &note)?;

            let input = NewKnowledgeEntryInput {
                id: format!("mt-anti-{}", node.id),
                scope: "app".into(),
                scope_id: Some(slug.clone()),
                kind: "anti_pattern".into(),
                status: "active".into(),
                trust_tier: "advisory".into(),
                title: format!("Dead End: {}", truncate_chars(&node.title, 72)),
                body: reason.clone(),
                applies_when: Some(format!("When revisiting '{}' in {project_name}", tree.title)),
                failure_boundary: Some("Re-evaluate only if root constraints change".into()),
                provenance_json: json!({
                    "source": "mindtree_reject",
                    "tree_id": tree.id,
                    "node_id": node.id,
                })
                .to_string(),
                evidence_status: "verified".into(),
                evidence_ref: Some(format!("mindtree://{}/{}", tree.id, node.id)),
                conflict_with: None,
                manual_override: false,
                expires_at: Some(now_ms + DEAD_END_TTL_MS),
                now_ms,
                source_file: None,
                source_hash: None,
                trigger_traits: vec!["axis:project".into(), slug],
                authority_level: "project_adr".into(),
                superseded_by: None,
                invalidates_when: None,
                last_verified_at: Some(now_ms),
                material_facts: vec![MaterialFact::new(
                    truncate_chars(&reason, 180),
                    reason,
                    format!("mindtree://{}/{}", tree.id, node.id),
                )],
                narrowing_clauses: vec![],
            };
            if let Ok(saved) = state.core_db.upsert_ledger_knowledge_entry(&input, false) {
                let _ = state.index_db.upsert_knowledge_fts(
                    &saved.id,
                    &saved.scope,
                    saved.scope_id.as_deref(),
                    &saved.kind,
                    &saved.status,
                    &saved.trust_tier,
                    &saved.title,
                    &saved.body,
                    saved.updated_at,
                );
            }
        }
        _ => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Rollup & Card Completion Sync
// ---------------------------------------------------------------------------

fn recompute_ancestor_rollups(
    state: &DaemonState,
    tree: &MindTreeRow,
    nodes: &mut Vec<MindNodeRow>,
    start_parent_id: Option<&str>,
) {
    let anc_ids = collect_ancestor_ids(nodes, start_parent_id);
    let now = Utc::now().to_rfc3339();
    for aid in anc_ids {
        let Some(rollup) = compute_parent_rollup(nodes, &aid) else {
            continue;
        };
        if let Some(anc) = nodes.iter_mut().find(|n| n.id == aid) {
            if apply_auto_conclusion(anc, &rollup) {
                anc.updated_at = now.clone();
                let _ = state.v2.store.upsert_mind_node(&tree.project_id, anc);
            }
        }
    }
}

/// Hook invoked whenever a Flow Card finishes synthesis, resynthesizes, or resolves.
pub fn sync_node_on_card_ready(state: &DaemonState, card: &CardRow) {
    let Ok(Some(mut node)) = state
        .v2
        .store
        .find_mind_node_by_run_or_card(card.run_id.as_deref(), Some(&card.id))
    else {
        return;
    };
    let Ok(Some(tree)) = state.v2.store.get_mind_tree(&node.tree_id) else {
        return;
    };

    let now = Utc::now().to_rfc3339();
    let mut changed = false;
    if node.card_id.as_deref() != Some(card.id.as_str()) {
        node.card_id = Some(card.id.clone());
        changed = true;
    }
    let cur_status = MindNodeStatus::from_str_lossy(&node.status);
    if matches!(
        cur_status,
        MindNodeStatus::Todo | MindNodeStatus::Queued | MindNodeStatus::Running
    ) {
        node.status = "waiting".into();
        changed = true;
    }
    let auto_conclusion = extract_leaf_conclusion_from_card(card);
    if apply_auto_conclusion(&mut node, &auto_conclusion) {
        changed = true;
    }
    if changed {
        node.updated_at = now;
        let _ = state.v2.store.upsert_mind_node(&tree.project_id, &node);
    }

    if let Ok(mut all_nodes) = state.v2.store.list_mind_nodes(&tree.id) {
        recompute_ancestor_rollups(state, &tree, &mut all_nodes, node.parent_id.as_deref());
    }
    publish_mindtree_updated(state, &tree.id, &tree.project_id, Some(&node.id), "card_ready");
}

// ---------------------------------------------------------------------------
// Response Snapshot Serialization
// ---------------------------------------------------------------------------

fn linked_card_summary_json(card: &CardRow) -> Value {
    let payload: Value = serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
    let summary: Option<CardSummary> = serde_json::from_str(&card.summary_json).ok();
    let kind = payload
        .get("flow_card")
        .and_then(|fc| fc.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| {
            payload
                .get("archetype")
                .and_then(Value::as_str)
                .unwrap_or("review_verdict")
        });
    let fc_status = payload
        .get("flow_card")
        .and_then(|fc| fc.get("status"))
        .and_then(Value::as_str)
        .unwrap_or(&card.status);
    json!({
        "id": card.id,
        "title": card.title,
        "kind": kind,
        "status": fc_status,
        "card_status": card.status,
        "isolated_worktree": payload.get("isolated_worktree").and_then(Value::as_bool).unwrap_or(false),
        "task_branch": payload.get("task_branch").and_then(Value::as_str),
        "done": summary.as_ref().map(|s| s.ten_second_box.done.as_str()).unwrap_or(&card.title),
        "proof": summary.as_ref().map(|s| s.ten_second_box.proof.as_str()).unwrap_or(""),
        "can_quick_approve": summary.as_ref().map(|s| s.gates.can_quick_approve).unwrap_or(false),
        "session_id": payload.get("session_id").and_then(Value::as_str),
        "worktree_id": payload.get("worktree_id").and_then(Value::as_str),
    })
}

fn build_snapshot_value(state: &DaemonState, tree_id: &str) -> Result<Value, (i32, String)> {
    let tree = state
        .v2
        .store
        .get_mind_tree(tree_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
    let nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
    let mut linked_cards = serde_json::Map::new();
    for n in &nodes {
        if let Some(ref cid) = n.card_id {
            if !linked_cards.contains_key(cid) {
                if let Ok(Some(card)) = state.v2.store.get_card(cid) {
                    linked_cards.insert(cid.clone(), linked_card_summary_json(&card));
                }
            }
        }
    }
    let tree_rec: MindTreeRecord = tree.into();
    let node_recs: Vec<MindNodeRecord> = nodes.into_iter().map(Into::into).collect();
    Ok(json!({
        "tree": tree_rec,
        "nodes": node_recs,
        "linked_cards": linked_cards,
    }))
}

fn build_merge_markdown(tree: &MindTreeRow, nodes: &[MindNodeRow]) -> String {
    let mut md = String::new();
    md.push_str(&format!("# MindTree Convergence — {}\n\n", tree.title));
    if !tree.main_plan_md.trim().is_empty() {
        md.push_str("## Main Plan\n");
        md.push_str(tree.main_plan_md.trim());
        md.push_str("\n\n");
    }

    let decided: Vec<&MindNodeRow> = nodes
        .iter()
        .filter(|n| n.id != tree.root_node_id && n.status == "decided")
        .collect();
    let rejected: Vec<&MindNodeRow> = nodes
        .iter()
        .filter(|n| n.id != tree.root_node_id && n.status == "rejected")
        .collect();

    if !decided.is_empty() {
        md.push_str("## Decided Outcomes\n");
        for n in &decided {
            let line = if n.conclusion.trim().is_empty() {
                n.title.as_str()
            } else {
                n.conclusion.as_str()
            };
            let sid = n.session_id.as_deref().unwrap_or("none");
            md.push_str(&format!(
                "- **[{}] {}** (`{}` · session `{}`): {}\n",
                n.role,
                n.title,
                node_key(n),
                sid,
                line
            ));
        }
        md.push('\n');
    }

    if !rejected.is_empty() {
        md.push_str("## Rejected Dead Ends (Do Not Re-Propose)\n");
        for n in &rejected {
            let reason = if n.reject_reason.trim().is_empty() {
                n.conclusion.as_str()
            } else {
                n.reject_reason.as_str()
            };
            md.push_str(&format!("- **{}**: {}\n", n.title, reason));
        }
        md.push('\n');
    }

    md
}

fn role_dispatch_prefix(role: &str) -> (&'static str, bool) {
    match MindNodeRole::from_str_lossy(role) {
        MindNodeRole::Explore => (
            "[MindTree Role: explore (read-only)]\nInvestigate read-only without modifying repository files. End with a crisp \"briefing\" orca-card capsule.\n\n",
            true,
        ),
        MindNodeRole::Decision => (
            "[MindTree Role: decision (read-only)]\nCompare the trade-offs without modifying repository files. End with a \"decision_fork\" orca-card capsule (2–3 concrete options with gets/trade_off/risk).\n\n",
            true,
        ),
        MindNodeRole::Implement => (
            "[MindTree Role: implement (isolated worktree)]\nImplement and verify cleanly inside the isolated worktree. End with a \"merge_lite\" (or \"visual_ui\"/\"benchmark_perf\") orca-card capsule.\n\n",
            false,
        ),
        MindNodeRole::Root => ("", true),
    }
}

fn resolve_default_project_id(state: &DaemonState, requested: Option<&str>) -> Result<String, (i32, String)> {
    if let Some(pid) = requested.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(Some(p)) = state.core_db.get_project(pid) {
            return Ok(p.id);
        }
        if let Ok(list) = state.core_db.list_projects() {
            if let Some(p) = list.into_iter().find(|p| p.name.eq_ignore_ascii_case(pid)) {
                return Ok(p.id);
            }
        }
        return Ok(pid.to_string());
    }
    state
        .core_db
        .list_projects()
        .map_err(internal)?
        .into_iter()
        .next()
        .map(|p| p.id)
        .ok_or_else(|| (-32004, "No project registered yet. Add a project first.".into()))
}

// ---------------------------------------------------------------------------
// Complete `v2.mindtree.*` JSON-RPC Handler
// ---------------------------------------------------------------------------

/// Creates a new MindTree seeded with optional initial decision branch nodes (Phase 4 Helm router).
pub(crate) fn create_mindtree_with_branches(
    state: &Arc<DaemonState>,
    project_id: &str,
    title: &str,
    prompt: &str,
    initial_branches: &[String],
) -> Result<(String, Value), (i32, String)> {
    let tree_id = short_id("mt");
    let root_id = short_id("mn");
    let now = Utc::now().to_rfc3339();
    let clean_title = truncate_chars(title.trim(), 96);
    let tree = MindTreeRow {
        id: tree_id.clone(),
        project_id: project_id.to_string(),
        campaign_id: None,
        title: clean_title.clone(),
        root_node_id: root_id.clone(),
        main_plan_md: format!("# {clean_title}\n\n{prompt}"),
        main_plan_summary: truncate_chars(prompt, 160),
        main_session_id: None,
        status: "active".into(),
        created_at: now.clone(),
        updated_at: now.clone(),
    };
    let root = MindNodeRow {
        id: root_id.clone(),
        tree_id: tree_id.clone(),
        parent_id: None,
        sort_order: 0,
        role: "root".into(),
        status: "todo".into(),
        title: clean_title,
        prompt: prompt.to_string(),
        bot_id: Some("lead".into()),
        difficulty: "medium".into(),
        conclusion: String::new(),
        conclusion_edited_by_user: 0,
        pending_auto_conclusion: None,
        reject_reason: String::new(),
        ref_node_ids_json: "[]".into(),
        run_id: None,
        card_id: None,
        session_id: None,
        worktree_id: None,
        dispatch_count: 0,
        created_at: now.clone(),
        updated_at: now.clone(),
    };
    state.v2.store.upsert_mind_tree(&tree).map_err(internal)?;
    state
        .v2
        .store
        .upsert_mind_node(project_id, &root)
        .map_err(internal)?;
    for (idx, branch) in initial_branches.iter().take(4).enumerate() {
        let bt = truncate_chars(branch.trim(), 64);
        if bt.is_empty() {
            continue;
        }
        let child = MindNodeRow {
            id: short_id("mn"),
            tree_id: tree_id.clone(),
            parent_id: Some(root_id.clone()),
            sort_order: idx as i64,
            role: "decision".into(),
            status: "todo".into(),
            title: bt,
            prompt: branch.trim().to_string(),
            bot_id: Some("lead".into()),
            difficulty: "medium".into(),
            conclusion: String::new(),
            conclusion_edited_by_user: 0,
            pending_auto_conclusion: None,
            reject_reason: String::new(),
            ref_node_ids_json: "[]".into(),
            run_id: None,
            card_id: None,
            session_id: None,
            worktree_id: None,
            dispatch_count: 0,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        state
            .v2
            .store
            .upsert_mind_node(project_id, &child)
            .map_err(internal)?;
    }
    publish_mindtree_updated(state, &tree_id, project_id, Some(&root_id), "created");
    let snap = build_snapshot_value(state, &tree_id)?;
    Ok((tree_id, snap))
}

pub async fn handle_mindtree_rpc(
    state: &Arc<DaemonState>,
    method: &str,
    params: &Value,
) -> Result<Value, (i32, String)> {
    match method {
        "v2.mindtree.list" => {
            let project_id = params
                .get("project_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let include_archived = params
                .get("include_archived")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let trees: Vec<MindTreeRecord> = state
                .v2
                .store
                .list_mind_trees(project_id, include_archived)
                .map_err(internal)?
                .into_iter()
                .map(Into::into)
                .collect();
            Ok(json!({ "trees": trees }))
        }
        "v2.mindtree.get" => {
            let tree_id = params
                .get("tree_id")
                .or_else(|| params.get("id"))
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.create" => {
            let title = params
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| (-32602, "title is required".into()))?
                .to_string();
            let project_id = resolve_default_project_id(
                state,
                params.get("project_id").and_then(Value::as_str),
            )?;
            let prompt = params
                .get("prompt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let main_plan_md = params
                .get("main_plan_md")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let main_plan_summary = params
                .get("main_plan_summary")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| truncate_chars(&main_plan_md, 160));
            let tree_id = short_id("mt");
            let root_id = short_id("mn");
            let now = Utc::now().to_rfc3339();
            let tree = MindTreeRow {
                id: tree_id.clone(),
                project_id: project_id.clone(),
                campaign_id: params
                    .get("campaign_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                title: title.clone(),
                root_node_id: root_id.clone(),
                main_plan_md,
                main_plan_summary,
                main_session_id: params
                    .get("main_session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                status: "active".into(),
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            let root = MindNodeRow {
                id: root_id,
                tree_id: tree_id.clone(),
                parent_id: None,
                sort_order: 0,
                role: "root".into(),
                status: "todo".into(),
                title,
                prompt,
                bot_id: Some("lead".into()),
                difficulty: "medium".into(),
                conclusion: String::new(),
                conclusion_edited_by_user: 0,
                pending_auto_conclusion: None,
                reject_reason: String::new(),
                ref_node_ids_json: "[]".into(),
                run_id: None,
                card_id: None,
                session_id: None,
                worktree_id: None,
                dispatch_count: 0,
                created_at: now.clone(),
                updated_at: now,
            };
            state.v2.store.upsert_mind_tree(&tree).map_err(internal)?;
            state
                .v2
                .store
                .upsert_mind_node(&project_id, &root)
                .map_err(internal)?;
            publish_mindtree_updated(state, &tree_id, &project_id, Some(&root.id), "created");
            build_snapshot_value(state, &tree_id)
        }
        "v2.mindtree.update" => {
            let tree_id = params
                .get("tree_id")
                .or_else(|| params.get("id"))
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let mut tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let old_title = tree.title.clone();
            if let Some(t) = params.get("title").and_then(Value::as_str).map(str::trim) {
                if !t.is_empty() {
                    tree.title = t.to_string();
                }
            }
            if let Some(md) = params.get("main_plan_md").and_then(Value::as_str) {
                tree.main_plan_md = md.to_string();
            }
            if let Some(sum) = params.get("main_plan_summary").and_then(Value::as_str) {
                tree.main_plan_summary = truncate_chars(sum, 180);
            } else if params.get("main_plan_md").is_some() {
                tree.main_plan_summary = truncate_chars(&tree.main_plan_md, 160);
            }
            if let Some(ms) = params.get("main_session_id").and_then(Value::as_str) {
                tree.main_session_id = Some(ms.to_string());
            }
            tree.updated_at = Utc::now().to_rfc3339();
            state.v2.store.upsert_mind_tree(&tree).map_err(internal)?;
            if tree.title != old_title {
                if let Ok(mut nodes) = state.v2.store.list_mind_nodes(tree_id) {
                    if let Some(root) = nodes.iter_mut().find(|n| n.id == tree.root_node_id) {
                        if root.title == old_title {
                            root.title = tree.title.clone();
                            root.updated_at = tree.updated_at.clone();
                            let _ = state.v2.store.upsert_mind_node(&tree.project_id, root);
                        }
                    }
                }
            }
            publish_mindtree_updated(state, &tree.id, &tree.project_id, None, "updated");
            build_snapshot_value(state, &tree.id)
        }
        "v2.mindtree.archive" => {
            let tree_id = params
                .get("tree_id")
                .or_else(|| params.get("id"))
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let archived = params
                .get("archived")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            state
                .v2
                .store
                .archive_mind_tree(&tree.project_id, tree_id, archived)
                .map_err(internal)?;
            publish_mindtree_updated(state, tree_id, &tree.project_id, None, "archived");
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.fork_from_card" => {
            let card_id = params
                .get("card_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "card_id is required".into()))?;
            let card = state
                .v2
                .store
                .get_card(card_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("card not found: {card_id}")))?;
            let payload: Value =
                serde_json::from_str(&card.payload_json).unwrap_or_else(|_| json!({}));
            let tree_id = short_id("mt");
            let root_id = short_id("mn");
            let now = Utc::now().to_rfc3339();
            let root_summary = extract_leaf_conclusion_from_card(&card);
            let tree = MindTreeRow {
                id: tree_id.clone(),
                project_id: card.project_id.clone(),
                campaign_id: card.campaign_id.clone(),
                title: truncate_chars(&card.title, 80),
                root_node_id: root_id.clone(),
                main_plan_md: format!("# {}\n\n{}", card.title, root_summary),
                main_plan_summary: root_summary.clone(),
                main_session_id: payload
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                status: "active".into(),
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            let root = MindNodeRow {
                id: root_id.clone(),
                tree_id: tree_id.clone(),
                parent_id: None,
                sort_order: 0,
                role: "root".into(),
                status: "waiting".into(),
                title: truncate_chars(&card.title, 80),
                prompt: root_summary.clone(),
                bot_id: Some("lead".into()),
                difficulty: "medium".into(),
                conclusion: root_summary,
                conclusion_edited_by_user: 0,
                pending_auto_conclusion: None,
                reject_reason: String::new(),
                ref_node_ids_json: "[]".into(),
                run_id: card.run_id.clone(),
                card_id: Some(card.id.clone()),
                session_id: payload
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                worktree_id: payload
                    .get("worktree_id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                dispatch_count: 1,
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            state.v2.store.upsert_mind_tree(&tree).map_err(internal)?;
            state
                .v2
                .store
                .upsert_mind_node(&tree.project_id, &root)
                .map_err(internal)?;
            let opts = extract_options_from_card(&card);
            for (idx, (title, prompt, role)) in opts.into_iter().enumerate() {
                let child = MindNodeRow {
                    id: short_id("mn"),
                    tree_id: tree_id.clone(),
                    parent_id: Some(root_id.clone()),
                    sort_order: idx as i64,
                    role,
                    status: "todo".into(),
                    title,
                    prompt,
                    bot_id: Some("lead".into()),
                    difficulty: "medium".into(),
                    conclusion: String::new(),
                    conclusion_edited_by_user: 0,
                    pending_auto_conclusion: None,
                    reject_reason: String::new(),
                    ref_node_ids_json: "[]".into(),
                    run_id: None,
                    card_id: None,
                    session_id: None,
                    worktree_id: None,
                    dispatch_count: 0,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                };
                state
                    .v2
                    .store
                    .upsert_mind_node(&tree.project_id, &child)
                    .map_err(internal)?;
            }
            publish_mindtree_updated(state, &tree_id, &tree.project_id, Some(&root_id), "forked_from_card");
            build_snapshot_value(state, &tree_id)
        }
        "v2.mindtree.node.add" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let parent_id = params
                .get("parent_id")
                .and_then(Value::as_str)
                .unwrap_or(&tree.root_node_id)
                .to_string();
            if !nodes.iter().any(|n| n.id == parent_id) {
                return Err((-32004, format!("parent node not found: {parent_id}")));
            }
            let raw_role = params.get("role").and_then(Value::as_str).unwrap_or("explore");
            let role = match MindNodeRole::from_str_lossy(raw_role) {
                MindNodeRole::Root => "explore",
                other => other.as_str(),
            };
            let title = params
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("New branch")
                .to_string();
            let prompt = params
                .get("prompt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let sort_order = nodes
                .iter()
                .filter(|n| n.parent_id.as_deref() == Some(parent_id.as_str()))
                .map(|n| n.sort_order + 1)
                .max()
                .unwrap_or(0);
            let now = Utc::now().to_rfc3339();
            let to_unlock = collect_ancestors_to_unlock(&nodes, Some(&parent_id));
            for aid in to_unlock {
                if let Some(anc) = nodes.iter_mut().find(|n| n.id == aid) {
                    anc.status = unlocked_status_for_node(anc).into();
                    anc.updated_at = now.clone();
                    state
                        .v2
                        .store
                        .upsert_mind_node(&tree.project_id, anc)
                        .map_err(internal)?;
                }
            }
            let new_node = MindNodeRow {
                id: short_id("mn"),
                tree_id: tree_id.to_string(),
                parent_id: Some(parent_id),
                sort_order,
                role: role.into(),
                status: "todo".into(),
                title,
                prompt,
                bot_id: params
                    .get("bot_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| {
                        Some(if role == "implement" { "worker" } else { "lead" }.into())
                    }),
                difficulty: params
                    .get("difficulty")
                    .and_then(Value::as_str)
                    .filter(|d| matches!(*d, "easy" | "medium" | "difficult"))
                    .unwrap_or("medium")
                    .into(),
                conclusion: String::new(),
                conclusion_edited_by_user: 0,
                pending_auto_conclusion: None,
                reject_reason: String::new(),
                ref_node_ids_json: "[]".into(),
                run_id: None,
                card_id: None,
                session_id: None,
                worktree_id: None,
                dispatch_count: 0,
                created_at: now.clone(),
                updated_at: now,
            };
            state
                .v2
                .store
                .upsert_mind_node(&tree.project_id, &new_node)
                .map_err(internal)?;
            publish_mindtree_updated(state, tree_id, &tree.project_id, Some(&new_node.id), "node_added");
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.node.split_options" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let parent_id = params
                .get("parent_id")
                .and_then(Value::as_str)
                .unwrap_or(&tree.root_node_id)
                .to_string();
            let default_role = params
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("decision");

            let mut options: Vec<(String, String, String)> = Vec::new();
            if let Some(arr) = params.get("options").and_then(Value::as_array) {
                for item in arr.iter().take(8) {
                    if let Some(s) = item.as_str() {
                        let t = truncate_chars(s, 64);
                        if !t.is_empty() {
                            options.push((t, s.to_string(), default_role.to_string()));
                        }
                    } else if let Some(obj) = item.as_object() {
                        let t = obj
                            .get("title")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        if !t.is_empty() {
                            let p = obj
                                .get("prompt")
                                .and_then(Value::as_str)
                                .unwrap_or(t)
                                .to_string();
                            let r = obj
                                .get("role")
                                .and_then(Value::as_str)
                                .unwrap_or(default_role);
                            let safe_r = match MindNodeRole::from_str_lossy(r) {
                                MindNodeRole::Root => "decision",
                                other => other.as_str(),
                            };
                            options.push((truncate_chars(t, 64), p, safe_r.to_string()));
                        }
                    }
                }
            } else if let Some(raw_text) = params.get("raw_text").and_then(Value::as_str) {
                options = parse_split_options(raw_text, default_role);
            }
            if options.is_empty() {
                return Err((-32602, "No options found to split".into()));
            }
            let now = Utc::now().to_rfc3339();
            let to_unlock = collect_ancestors_to_unlock(&nodes, Some(&parent_id));
            for aid in to_unlock {
                if let Some(anc) = nodes.iter_mut().find(|n| n.id == aid) {
                    anc.status = unlocked_status_for_node(anc).into();
                    anc.updated_at = now.clone();
                    state
                        .v2
                        .store
                        .upsert_mind_node(&tree.project_id, anc)
                        .map_err(internal)?;
                }
            }
            let mut next_order = nodes
                .iter()
                .filter(|n| n.parent_id.as_deref() == Some(parent_id.as_str()))
                .map(|n| n.sort_order + 1)
                .max()
                .unwrap_or(0);
            for (title, prompt, role) in options {
                let child = MindNodeRow {
                    id: short_id("mn"),
                    tree_id: tree_id.to_string(),
                    parent_id: Some(parent_id.clone()),
                    sort_order: next_order,
                    role: role.clone(),
                    status: "todo".into(),
                    title,
                    prompt,
                    bot_id: Some(if role == "implement" { "worker" } else { "lead" }.into()),
                    difficulty: "medium".into(),
                    conclusion: String::new(),
                    conclusion_edited_by_user: 0,
                    pending_auto_conclusion: None,
                    reject_reason: String::new(),
                    ref_node_ids_json: "[]".into(),
                    run_id: None,
                    card_id: None,
                    session_id: None,
                    worktree_id: None,
                    dispatch_count: 0,
                    created_at: now.clone(),
                    updated_at: now.clone(),
                };
                next_order += 1;
                state
                    .v2
                    .store
                    .upsert_mind_node(&tree.project_id, &child)
                    .map_err(internal)?;
            }
            publish_mindtree_updated(state, tree_id, &tree.project_id, Some(&parent_id), "options_split");
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.node.update" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let node_id = params
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "node_id is required".into()))?;
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let Some(node) = nodes.iter_mut().find(|n| n.id == node_id) else {
                return Err((-32004, format!("node not found: {node_id}")));
            };
            if let Some(t) = params.get("title").and_then(Value::as_str).map(str::trim) {
                if !t.is_empty() {
                    node.title = t.to_string();
                }
            }
            if let Some(p) = params.get("prompt").and_then(Value::as_str) {
                node.prompt = p.to_string();
            }
            if let Some(r) = params.get("role").and_then(Value::as_str) {
                if node.id != tree.root_node_id {
                    let parsed = MindNodeRole::from_str_lossy(r);
                    node.role = if parsed == MindNodeRole::Root {
                        "explore".into()
                    } else {
                        parsed.as_str().into()
                    };
                }
            }
            if let Some(b) = params.get("bot_id").and_then(Value::as_str) {
                node.bot_id = if b.trim().is_empty() {
                    None
                } else {
                    Some(b.trim().trim_start_matches('@').to_ascii_lowercase())
                };
            }
            if let Some(d) = params.get("difficulty").and_then(Value::as_str) {
                if matches!(d, "easy" | "medium" | "difficult") {
                    node.difficulty = d.into();
                }
            }
            let mut conclusion_changed = false;
            if let Some(c) = params.get("conclusion").and_then(Value::as_str) {
                node.conclusion = truncate_chars(c, MAX_CONCLUSION_CHARS);
                node.conclusion_edited_by_user = 1;
                node.pending_auto_conclusion = None;
                conclusion_changed = true;
            }
            if let Some(refs) = params.get("ref_node_ids").and_then(Value::as_array) {
                let ids: Vec<String> = refs
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|s| *s != node_id)
                    .take(MAX_REF_NODES)
                    .map(str::to_string)
                    .collect();
                node.ref_node_ids_json = serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into());
            }
            node.updated_at = Utc::now().to_rfc3339();
            let parent_id = node.parent_id.clone();
            let updated_node = node.clone();
            state
                .v2
                .store
                .upsert_mind_node(&tree.project_id, &updated_node)
                .map_err(internal)?;
            if conclusion_changed && MindNodeStatus::from_str_lossy(&updated_node.status).is_terminal() {
                recompute_ancestor_rollups(state, &tree, &mut nodes, parent_id.as_deref());
            }
            if conclusion_changed && !updated_node.conclusion.trim().is_empty() {
                let fm_state = Arc::clone(state);
                let fm_pid = tree.project_id.clone();
                let fm_text = updated_node.conclusion.clone();
                let fm_title = format!("{}: {}", tree.title, updated_node.title);
                let fm_ref = format!("mindtree://{tree_id}/{node_id}/conclusion");
                tokio::spawn(async move {
                    let _ = fm_state
                        .first_mate
                        .extract_memories_from_human_signal(
                            &fm_state,
                            &fm_pid,
                            &fm_text,
                            &fm_title,
                            &fm_ref,
                        )
                        .await;
                });
            }
            publish_mindtree_updated(state, tree_id, &tree.project_id, Some(node_id), "node_updated");
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.node.reparent" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let node_id = params
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "node_id is required".into()))?;
            let new_parent_id = params
                .get("new_parent_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "new_parent_id is required".into()))?;
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            validate_reparent(&nodes, &tree.root_node_id, node_id, new_parent_id)
                .map_err(|msg| (-32602, msg))?;
            let now = Utc::now().to_rfc3339();
            let old_parent = nodes
                .iter()
                .find(|n| n.id == node_id)
                .and_then(|n| n.parent_id.clone());
            let next_order = params
                .get("sort_order")
                .and_then(Value::as_i64)
                .unwrap_or_else(|| {
                    nodes
                        .iter()
                        .filter(|n| n.parent_id.as_deref() == Some(new_parent_id))
                        .map(|n| n.sort_order + 1)
                        .max()
                        .unwrap_or(0)
                });
            let to_unlock = collect_ancestors_to_unlock(&nodes, Some(new_parent_id));
            for aid in to_unlock {
                if let Some(anc) = nodes.iter_mut().find(|n| n.id == aid) {
                    anc.status = unlocked_status_for_node(anc).into();
                    anc.updated_at = now.clone();
                    state
                        .v2
                        .store
                        .upsert_mind_node(&tree.project_id, anc)
                        .map_err(internal)?;
                }
            }
            if let Some(node) = nodes.iter_mut().find(|n| n.id == node_id) {
                node.parent_id = Some(new_parent_id.to_string());
                node.sort_order = next_order;
                node.updated_at = now;
                let clone = node.clone();
                state
                    .v2
                    .store
                    .upsert_mind_node(&tree.project_id, &clone)
                    .map_err(internal)?;
            }
            recompute_ancestor_rollups(state, &tree, &mut nodes, old_parent.as_deref());
            recompute_ancestor_rollups(state, &tree, &mut nodes, Some(new_parent_id));
            publish_mindtree_updated(state, tree_id, &tree.project_id, Some(node_id), "node_reparented");
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.node.delete" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let node_id = params
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "node_id is required".into()))?;
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            if node_id == tree.root_node_id {
                return Err((-32602, "Cannot delete the root node; archive the tree instead.".into()));
            }
            let nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let parent_id = nodes
                .iter()
                .find(|n| n.id == node_id)
                .and_then(|n| n.parent_id.clone());
            let ids = collect_subtree_ids(&nodes, node_id);
            state
                .v2
                .store
                .delete_mind_nodes(&tree.project_id, tree_id, &ids)
                .map_err(internal)?;
            let mut remaining = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            recompute_ancestor_rollups(state, &tree, &mut remaining, parent_id.as_deref());
            publish_mindtree_updated(state, tree_id, &tree.project_id, Some(node_id), "node_deleted");
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.node.dispatch" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let node_id = params
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "node_id is required".into()))?;
            dispatch_mind_node(state, tree_id, node_id, params).await
        }
        "v2.mindtree.node.continue" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let node_id = params
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "node_id is required".into()))?;
            let message = params
                .get("message")
                .or_else(|| params.get("prompt"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| (-32602, "message is required".into()))?
                .to_string();
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let Some(idx) = nodes.iter().position(|n| n.id == node_id) else {
                return Err((-32004, format!("node not found: {node_id}")));
            };
            if nodes[idx].dispatch_count == 0 && nodes[idx].session_id.is_none() {
                let mut next_params = params.clone();
                if let Some(obj) = next_params.as_object_mut() {
                    obj.insert("prompt_override".into(), json!(message));
                }
                return dispatch_mind_node(state, tree_id, node_id, &next_params).await;
            }
            let now = Utc::now().to_rfc3339();
            let parent_id = nodes[idx].parent_id.clone();
            let to_unlock = collect_ancestors_to_unlock(&nodes, parent_id.as_deref());
            for aid in to_unlock {
                if let Some(anc) = nodes.iter_mut().find(|n| n.id == aid) {
                    anc.status = unlocked_status_for_node(anc).into();
                    anc.updated_at = now.clone();
                    state
                        .v2
                        .store
                        .upsert_mind_node(&tree.project_id, anc)
                        .map_err(internal)?;
                }
            }
            let turn_delta = build_mindtree_turn_delta(&tree, &nodes, node_id);
            let wire_msg = format!("{message}{turn_delta}");
            let session_id_opt = nodes[idx].session_id.clone();
            let card_id_opt = nodes[idx].card_id.clone();

            // Prefer native `_session/steering` when the session is actively streaming.
            let mut steered = false;
            if let Some(ref sid) = session_id_opt {
                let acp_opt = state.active_sessions.lock().await.get(sid).cloned();
                if let Some(acp) = acp_opt {
                    if acp.supports_steering() && crate::native_sync::is_acp_turn_active(sid) {
                        if let Ok(res) = acp.steer(&wire_msg).await {
                            if res.get("outcome").and_then(Value::as_str) == Some("injected") {
                                steered = true;
                                if let Ok(Some(rec)) = state.core_db.get_agent_session(sid) {
                                    let _ = state.core_db.append_journal_event(
                                        sid,
                                        rec.context_epoch,
                                        None,
                                        "user.steer",
                                        &json!({ "text": message }),
                                        None,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            if !steered {
                if let Some(cid) = card_id_opt {
                    crate::dispatch::spawn_card_followup_turn(
                        Arc::clone(state),
                        cid,
                        session_id_opt.clone(),
                        wire_msg,
                        Vec::new(),
                    );
                } else {
                    let mut next_params = params.clone();
                    if let Some(obj) = next_params.as_object_mut() {
                        obj.insert("prompt_override".into(), json!(message));
                    }
                    return dispatch_mind_node(state, tree_id, node_id, &next_params).await;
                }
            }

            let node = &mut nodes[idx];
            node.status = "running".into();
            node.dispatch_count += 1;
            node.updated_at = now;
            let node_clone = node.clone();
            state
                .v2
                .store
                .upsert_mind_node(&tree.project_id, &node_clone)
                .map_err(internal)?;
            publish_mindtree_updated(
                state,
                tree_id,
                &tree.project_id,
                Some(node_id),
                if steered { "node_steered" } else { "node_continued" },
            );
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.node.finalize" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let node_id = params
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "node_id is required".into()))?;
            let raw_status = params
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("decided");
            let status = MindNodeStatus::from_str_lossy(raw_status);
            if !status.is_terminal() {
                return Err((-32602, "status must be 'decided' or 'rejected'".into()));
            }
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            if let Err(blocking) = validate_node_can_finalize(&nodes, node_id) {
                let list = blocking
                    .into_iter()
                    .take(5)
                    .map(|(id, title)| format!("{title} ({id})"))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err((
                    -32003,
                    format!("Cannot finalize node while descendant(s) remain open: {list}"),
                ));
            }
            let Some(node) = nodes.iter_mut().find(|n| n.id == node_id) else {
                return Err((-32004, format!("node not found: {node_id}")));
            };
            let human_conclusion_param = params
                .get("conclusion")
                .and_then(Value::as_str)
                .map(|c| truncate_chars(c, MAX_CONCLUSION_CHARS))
                .filter(|c| !c.is_empty());
            if let Some(ref clean) = human_conclusion_param {
                node.conclusion = clean.clone();
                node.conclusion_edited_by_user = 1;
                node.pending_auto_conclusion = None;
            }
            let human_reject_reason_param = if status == MindNodeStatus::Rejected {
                params
                    .get("reject_reason")
                    .and_then(Value::as_str)
                    .map(|r| truncate_chars(r, MAX_CONCLUSION_CHARS))
                    .filter(|r| !r.is_empty())
            } else {
                None
            };
            if let Some(ref reason) = human_reject_reason_param {
                node.reject_reason = reason.clone();
            }
            node.status = status.as_str().into();
            node.updated_at = Utc::now().to_rfc3339();
            let parent_id = node.parent_id.clone();
            let finalized = node.clone();
            state
                .v2
                .store
                .upsert_mind_node(&tree.project_id, &finalized)
                .map_err(internal)?;
            recompute_ancestor_rollups(state, &tree, &mut nodes, parent_id.as_deref());
            let _ = record_node_finalized_memory(state, &tree, &finalized, status);
            // Skip bare 0-text rejects; dead_end is already recorded deterministically at 0 tokens.
            if let Some(human_text) = human_reject_reason_param.or(human_conclusion_param) {
                let fm_state = Arc::clone(state);
                let fm_pid = tree.project_id.clone();
                let fm_title = format!("{}: {}", tree.title, finalized.title);
                let fm_ref = format!("mindtree://{tree_id}/{node_id}/{}", status.as_str());
                tokio::spawn(async move {
                    let _ = fm_state
                        .first_mate
                        .extract_memories_from_human_signal(
                            &fm_state,
                            &fm_pid,
                            &human_text,
                            &fm_title,
                            &fm_ref,
                        )
                        .await;
                });
            }
            publish_mindtree_updated(state, tree_id, &tree.project_id, Some(node_id), status.as_str());
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.node.reset" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let node_id = params
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "node_id is required".into()))?;
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let now = Utc::now().to_rfc3339();
            let parent_id = nodes
                .iter()
                .find(|n| n.id == node_id)
                .and_then(|n| n.parent_id.clone());
            let Some(node) = nodes.iter_mut().find(|n| n.id == node_id) else {
                return Err((-32004, format!("node not found: {node_id}")));
            };
            node.status = unlocked_status_for_node(node).into();
            node.updated_at = now.clone();
            let node_clone = node.clone();
            state
                .v2
                .store
                .upsert_mind_node(&tree.project_id, &node_clone)
                .map_err(internal)?;
            let to_unlock = collect_ancestors_to_unlock(&nodes, parent_id.as_deref());
            for aid in to_unlock {
                if let Some(anc) = nodes.iter_mut().find(|n| n.id == aid) {
                    anc.status = unlocked_status_for_node(anc).into();
                    anc.updated_at = now.clone();
                    state
                        .v2
                        .store
                        .upsert_mind_node(&tree.project_id, anc)
                        .map_err(internal)?;
                }
            }
            recompute_ancestor_rollups(state, &tree, &mut nodes, parent_id.as_deref());
            publish_mindtree_updated(state, tree_id, &tree.project_id, Some(node_id), "node_reset");
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.node.adopt_pending" | "v2.mindtree.node.dismiss_pending" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let node_id = params
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "node_id is required".into()))?;
            let adopt = method.ends_with("adopt_pending");
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let Some(node) = nodes.iter_mut().find(|n| n.id == node_id) else {
                return Err((-32004, format!("node not found: {node_id}")));
            };
            if adopt {
                if let Some(pending) = node.pending_auto_conclusion.take() {
                    node.conclusion = pending;
                    node.conclusion_edited_by_user = 0;
                }
            } else {
                node.pending_auto_conclusion = None;
            }
            node.updated_at = Utc::now().to_rfc3339();
            let parent_id = node.parent_id.clone();
            let updated = node.clone();
            state
                .v2
                .store
                .upsert_mind_node(&tree.project_id, &updated)
                .map_err(internal)?;
            if adopt {
                recompute_ancestor_rollups(state, &tree, &mut nodes, parent_id.as_deref());
            }
            publish_mindtree_updated(
                state,
                tree_id,
                &tree.project_id,
                Some(node_id),
                if adopt { "pending_adopted" } else { "pending_dismissed" },
            );
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.node.redestill" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let node_id = params
                .get("node_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "node_id is required".into()))?;
            let tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let Some(idx) = nodes.iter().position(|n| n.id == node_id) else {
                return Err((-32004, format!("node not found: {node_id}")));
            };
            let derived = if let Some(cid) = nodes[idx].card_id.as_deref() {
                state
                    .v2
                    .store
                    .get_card(cid)
                    .ok()
                    .flatten()
                    .map(|c| extract_leaf_conclusion_from_card(&c))
            } else {
                None
            }
            .or_else(|| compute_parent_rollup(&nodes, node_id))
            .or_else(|| {
                nodes[idx].session_id.as_deref().and_then(|sid| {
                    let evs = state.core_db.list_journal_events(sid, 0).ok()?;
                    evs.into_iter()
                        .rev()
                        .find(|e| e.event_type == "assistant.message")
                        .and_then(|e| e.payload.get("text").and_then(Value::as_str).map(str::to_string))
                        .map(|t| truncate_chars(&strip_mindtree_context_block(&t), MAX_CONCLUSION_CHARS))
                })
            });
            if let Some(text) = derived {
                if apply_auto_conclusion(&mut nodes[idx], &text) {
                    nodes[idx].updated_at = Utc::now().to_rfc3339();
                    let clone = nodes[idx].clone();
                    state
                        .v2
                        .store
                        .upsert_mind_node(&tree.project_id, &clone)
                        .map_err(internal)?;
                    let pid = clone.parent_id.clone();
                    recompute_ancestor_rollups(state, &tree, &mut nodes, pid.as_deref());
                }
            }
            publish_mindtree_updated(state, tree_id, &tree.project_id, Some(node_id), "redestilled");
            build_snapshot_value(state, tree_id)
        }
        "v2.mindtree.merge_to_main" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let mut tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            if let Some(md) = params.get("main_plan_md").and_then(Value::as_str) {
                tree.main_plan_md = md.to_string();
                tree.main_plan_summary = truncate_chars(md, 160);
            }
            let nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let markdown = build_merge_markdown(&tree, &nodes);
            let send_to_session = params
                .get("send_to_session")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let project = state
                .core_db
                .get_project(&tree.project_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("project not found: {}", tree.project_id)))?;
            let (session_id, acp, _model, _native_id, wt, _created) =
                crate::dispatch::ensure_project_main_session(state, &project, None, None).await?;
            tree.main_session_id = Some(session_id.clone());
            tree.updated_at = Utc::now().to_rfc3339();
            state.v2.store.upsert_mind_tree(&tree).map_err(internal)?;

            if send_to_session {
                let bg_state = Arc::clone(state);
                let bg_sid = session_id.clone();
                let bg_md = markdown.clone();
                tokio::spawn(async move {
                    let turn_id = Uuid::new_v4().to_string();
                    let _ = bg_state.core_db.append_journal_event(
                        &bg_sid,
                        1,
                        Some(&turn_id),
                        "user.prompt",
                        &json!({ "text": bg_md, "source": "mindtree_merge" }),
                        None,
                    );
                    let _ = acp.prompt_with_images(&bg_md, &[]).await;
                });
            }
            publish_mindtree_updated(state, tree_id, &tree.project_id, None, "merged_to_main");
            Ok(json!({
                "ok": true,
                "tree_id": tree_id,
                "project_id": tree.project_id,
                "session_id": session_id,
                "worktree_id": wt.id,
                "markdown": markdown,
            }))
        }
        "v2.mindtree.promote_campaign" => {
            let tree_id = params
                .get("tree_id")
                .and_then(Value::as_str)
                .ok_or_else(|| (-32602, "tree_id is required".into()))?;
            let mut tree = state
                .v2
                .store
                .get_mind_tree(tree_id)
                .map_err(internal)?
                .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
            let campaign_id = tree
                .campaign_id
                .clone()
                .unwrap_or_else(|| short_id("camp"));
            tree.campaign_id = Some(campaign_id.clone());
            tree.updated_at = Utc::now().to_rfc3339();
            state.v2.store.upsert_mind_tree(&tree).map_err(internal)?;

            let nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
            let filter_ids: Option<HashSet<String>> = params
                .get("node_ids")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                });
            let mut dispatched = Vec::new();
            for n in nodes {
                if n.role != "implement" || n.status == "running" || n.status == "rejected" {
                    continue;
                }
                if let Some(ref allow) = filter_ids {
                    if !allow.contains(&n.id) {
                        continue;
                    }
                }
                let p = json!({
                    "campaign_id": campaign_id,
                    "dispatch_mode": "campaign_pilot",
                    "difficulty": n.difficulty,
                    "bot_id": n.bot_id.clone().unwrap_or_else(|| "worker".into()),
                });
                if dispatch_mind_node(state, tree_id, &n.id, &p).await.is_ok() {
                    dispatched.push(n.id);
                }
            }
            let snapshot = build_snapshot_value(state, tree_id)?;
            Ok(json!({
                "ok": true,
                "campaign_id": campaign_id,
                "dispatched_node_ids": dispatched,
                "snapshot": snapshot,
            }))
        }
        _ => Err((-32601, format!("Unknown mindtree method: {method}"))),
    }
}

async fn dispatch_mind_node(
    state: &Arc<DaemonState>,
    tree_id: &str,
    node_id: &str,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let tree = state
        .v2
        .store
        .get_mind_tree(tree_id)
        .map_err(internal)?
        .ok_or_else(|| (-32004, format!("mindtree not found: {tree_id}")))?;
    let mut nodes = state.v2.store.list_mind_nodes(tree_id).map_err(internal)?;
    let Some(idx) = nodes.iter().position(|n| n.id == node_id) else {
        return Err((-32004, format!("node not found: {node_id}")));
    };
    let node_snapshot = nodes[idx].clone();
    let (role_prefix, default_read_only) = role_dispatch_prefix(&node_snapshot.role);
    let user_prompt = params
        .get("prompt_override")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if !node_snapshot.prompt.trim().is_empty() {
                node_snapshot.prompt.trim().to_string()
            } else {
                node_snapshot.title.trim().to_string()
            }
        });
    let bot_id = params
        .get("bot_id")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_start_matches('@').to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "ea" | "lead" | "worker"))
        .or_else(|| node_snapshot.bot_id.clone())
        .unwrap_or_else(|| {
            if node_snapshot.role == "implement" {
                "worker".into()
            } else {
                "lead".into()
            }
        });
    let difficulty = params
        .get("difficulty")
        .and_then(Value::as_str)
        .filter(|d| matches!(*d, "easy" | "medium" | "difficult"))
        .unwrap_or(&node_snapshot.difficulty)
        .to_string();
    let turn_delta = build_mindtree_turn_delta(&tree, &nodes, node_id);
    let dispatch_params = json!({
        "project_id": tree.project_id,
        "prompt": format!("{role_prefix}{user_prompt}"),
        "bot_id": bot_id,
        "difficulty": difficulty,
        "read_only": default_read_only || bot_id == "ea",
        "dispatch_mode": params.get("dispatch_mode").and_then(Value::as_str).unwrap_or("direct"),
        "campaign_id": params.get("campaign_id").and_then(Value::as_str).or(tree.campaign_id.as_deref()),
        "mindtree_context_block": turn_delta,
    });
    let res = crate::dispatch::handle_v2_helm_dispatch_live(state, &dispatch_params).await?;
    let now = Utc::now().to_rfc3339();
    let node = &mut nodes[idx];
    node.status = "running".into();
    node.bot_id = Some(bot_id);
    node.difficulty = difficulty;
    node.run_id = res
        .get("run")
        .and_then(|r| r.get("id"))
        .and_then(Value::as_str)
        .map(str::to_string);
    node.session_id = res
        .get("session_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    node.worktree_id = res
        .get("worktree_id")
        .and_then(Value::as_str)
        .map(str::to_string);
    node.dispatch_count += 1;
    node.updated_at = now;
    let node_clone = node.clone();
    state
        .v2
        .store
        .upsert_mind_node(&tree.project_id, &node_clone)
        .map_err(internal)?;
    publish_mindtree_updated(state, tree_id, &tree.project_id, Some(node_id), "node_dispatched");
    build_snapshot_value(state, tree_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{rebuild_db, V2Store};

    fn mk_node(id: &str, parent_id: Option<&str>, role: &str, status: &str, order: i64) -> MindNodeRow {
        MindNodeRow {
            id: id.into(),
            tree_id: "mt-1".into(),
            parent_id: parent_id.map(str::to_string),
            sort_order: order,
            role: role.into(),
            status: status.into(),
            title: id.into(),
            prompt: String::new(),
            bot_id: Some("lead".into()),
            difficulty: "medium".into(),
            conclusion: String::new(),
            conclusion_edited_by_user: 0,
            pending_auto_conclusion: None,
            reject_reason: String::new(),
            ref_node_ids_json: "[]".into(),
            run_id: None,
            card_id: None,
            session_id: None,
            worktree_id: None,
            dispatch_count: 0,
            created_at: "2026-12-30T00:00:00Z".into(),
            updated_at: "2026-12-30T00:00:00Z".into(),
        }
    }

    fn mk_tree() -> MindTreeRow {
        MindTreeRow {
            id: "mt-1".into(),
            project_id: "proj-1".into(),
            campaign_id: None,
            title: "Reconnect Strategy".into(),
            root_node_id: "root".into(),
            main_plan_md: "# Plan\nFix reconnect storms.".into(),
            main_plan_summary: "Fix reconnect storms.".into(),
            main_session_id: None,
            status: "active".into(),
            created_at: "2026-12-30T00:00:00Z".into(),
            updated_at: "2026-12-30T00:00:00Z".into(),
        }
    }

    #[test]
    fn invariant_1_finalize_guard_blocks_open_descendants() {
        let nodes = vec![
            mk_node("root", None, "root", "waiting", 0),
            mk_node("mid", Some("root"), "decision", "waiting", 0),
            mk_node("leaf-open", Some("mid"), "explore", "running", 0),
            mk_node("leaf-done", Some("mid"), "explore", "decided", 1),
        ];
        let err = validate_node_can_finalize(&nodes, "root").unwrap_err();
        assert_eq!(err.len(), 2);
        assert!(err.iter().any(|(id, _)| id == "leaf-open"));
        assert!(validate_node_can_finalize(&nodes, "leaf-done").is_ok());
    }

    #[test]
    fn invariant_2_auto_unlock_ancestors_preserves_conclusions() {
        let mut root = mk_node("root", None, "root", "decided", 0);
        root.conclusion = "Keep root summary".into();
        let mut mid = mk_node("mid", Some("root"), "decision", "rejected", 0);
        mid.conclusion = "Keep mid summary".into();
        mid.dispatch_count = 1;
        let nodes = vec![root.clone(), mid.clone()];
        let unlock = collect_ancestors_to_unlock(&nodes, Some("mid"));
        assert_eq!(unlock, vec!["mid", "root"]);
        assert_eq!(unlocked_status_for_node(&root), "waiting");
        assert_eq!(unlocked_status_for_node(&mid), "waiting");
        let empty = mk_node("empty", None, "root", "decided", 0);
        assert_eq!(unlocked_status_for_node(&empty), "todo");
    }

    #[test]
    fn invariant_3_human_edit_protection_stages_pending_conclusion() {
        let mut node = mk_node("n1", Some("root"), "explore", "waiting", 0);
        node.conclusion = "Human-curated decision".into();
        node.conclusion_edited_by_user = 1;
        assert!(apply_auto_conclusion(&mut node, "Auto extracted line"));
        assert_eq!(node.conclusion, "Human-curated decision");
        assert_eq!(node.pending_auto_conclusion.as_deref(), Some("Auto extracted line"));
        // Repeating the same auto summary is a no-op
        assert!(!apply_auto_conclusion(&mut node, "Auto extracted line"));
    }

    #[test]
    fn invariant_4_reparent_rejects_root_self_and_cycles() {
        let nodes = vec![
            mk_node("root", None, "root", "todo", 0),
            mk_node("a", Some("root"), "explore", "todo", 0),
            mk_node("b", Some("a"), "decision", "todo", 0),
            mk_node("c", Some("b"), "implement", "todo", 0),
        ];
        assert!(validate_reparent(&nodes, "root", "root", "a").is_err());
        assert!(validate_reparent(&nodes, "root", "a", "a").is_err());
        assert!(validate_reparent(&nodes, "root", "a", "c").is_err());
        assert!(validate_reparent(&nodes, "root", "a", "missing").is_err());
        assert!(validate_reparent(&nodes, "root", "c", "root").is_ok());
    }

    #[test]
    fn invariant_5_parent_rollup_maps_effective_leaves_once() {
        let mut root = mk_node("root", None, "root", "waiting", 0);
        root.title = "Root".into();
        let mut mid = mk_node("mid", Some("root"), "decision", "decided", 0);
        mid.conclusion = "Intermediate rollup text should be skipped".into();
        let mut l1 = mk_node("l1", Some("mid"), "explore", "decided", 0);
        l1.title = "Bench".into();
        l1.conclusion = "Mutex wins".into();
        let mut l2 = mk_node("l2", Some("mid"), "explore", "rejected", 1);
        l2.title = "Polling".into();
        l2.reject_reason = "CPU spin".into();
        let nodes = vec![root, mid, l1, l2];
        let rollup = compute_parent_rollup(&nodes, "root").unwrap();
        assert!(rollup.contains("[✓ Bench] Mutex wins"));
        assert!(rollup.contains("[✗ Polling] CPU spin"));
        assert!(!rollup.contains("Intermediate rollup"));
        assert_eq!(rollup.matches("Bench").count(), 1);
    }

    #[test]
    fn turn_delta_enforces_budget_and_stripper_round_trips() {
        let tree = mk_tree();
        let mut root = mk_node("root", None, "root", "waiting", 0);
        root.conclusion = "Root goal summary".into();
        let mut target = mk_node("target", Some("root"), "implement", "todo", 0);
        let mut nodes = vec![root];
        let mut refs = Vec::new();
        for i in 0..16 {
            let id = format!("sib-{i}");
            let mut sib = mk_node(&id, Some("root"), "explore", "decided", i + 1);
            sib.conclusion = "x".repeat(160);
            sib.session_id = Some(format!("sess-{i}"));
            refs.push(id);
            nodes.push(sib);
        }
        target.ref_node_ids_json = serde_json::to_string(&refs).unwrap();
        nodes.push(target);

        let block = build_mindtree_turn_delta(&tree, &nodes, "target");
        assert!(block.contains(MINDTREE_CTX_START));
        assert!(block.contains(MINDTREE_CTX_END));
        // Reference node list is capped at 8.
        assert_eq!(block.matches("session=sess-").count(), MAX_REF_NODES);
        // Combined prompt strips cleanly back to the raw user prompt.
        let combined = format!("Implement backoff{block}");
        assert_eq!(strip_mindtree_context_block(&combined), "Implement backoff");
    }

    #[test]
    fn extract_leaf_conclusion_supports_all_flow_card_kinds() {
        let mk_card = |capsule: WorkerCardCapsule| CardRow {
            id: "c1".into(),
            campaign_id: None,
            project_id: "p1".into(),
            run_id: None,
            mailbox_folder: "inbox".into(),
            card_type: "review_verdict".into(),
            severity: "green".into(),
            title: "Card title".into(),
            summary_json: "{}".into(),
            payload_json: json!({
                "flow_card": {
                    "id": "c1",
                    "taskKey": "ORCA-1",
                    "projectId": "p1",
                    "projectName": "proj",
                    "isolatedWorktree": false,
                    "kind": capsule.kind_str(),
                    "priority": "normal",
                    "status": "needs_you",
                    "title": "Card title",
                    "subtitle": "sub",
                    "createdAt": 1,
                    "capsule": capsule,
                    "hydrated": {
                        "benchmark": {
                            "baseSha": "abc1234",
                            "cliVersion": "1.0.129",
                            "samples": 50,
                            "host": "win32",
                            "kpis": [{ "label": "p99", "before": "100ms", "after": "60ms", "delta": "-40%" }],
                            "bars": []
                        },
                        "proofPills": [{ "label": "1440px dark", "status": "passed", "summary": "ok" }],
                        "touchedFiles": [{ "path": "src/App.tsx", "added": 5, "removed": 2 }]
                    }
                }
            })
            .to_string(),
            kripke: "true".into(),
            danger_flags_json: "[]".into(),
            action_hash: None,
            is_read: 0,
            is_flagged: 0,
            remind_at: None,
            status: "inbox".into(),
            created_at: "2026-12-30T00:00:00Z".into(),
            updated_at: "2026-12-30T00:00:00Z".into(),
        };

        assert_eq!(
            extract_leaf_conclusion_from_card(&mk_card(WorkerCardCapsule::MergeLite {
                impact: "Replaced mutex loop".into(),
                silent_decision: None,
                unchecked: None,
                after_merge: None,
            })),
            "Replaced mutex loop"
        );
        assert_eq!(
            extract_leaf_conclusion_from_card(&mk_card(WorkerCardCapsule::Briefing {
                headline: "All 3 callers traced".into(),
                highlights: vec![],
                recommendation: None,
                suggested_next: vec![],
            })),
            "All 3 callers traced"
        );
        assert_eq!(
            extract_leaf_conclusion_from_card(&mk_card(WorkerCardCapsule::DecisionFork {
                anchor: "lib.rs:10".into(),
                discovery: "Two loops collide".into(),
                options: vec![],
            })),
            "Two loops collide"
        );
        assert!(extract_leaf_conclusion_from_card(&mk_card(WorkerCardCapsule::BenchmarkPerf {
            baseline_path: "b.json".into(),
            candidate_path: "c.json".into(),
            change_chips: vec!["pooled".into()],
            unchecked: None,
        }))
        .contains("p99 -40%"));
        assert!(extract_leaf_conclusion_from_card(&mk_card(WorkerCardCapsule::VisualUi {
            report_path: "r.html".into(),
            unchecked: None,
        }))
        .contains("1440px dark"));
        assert!(extract_leaf_conclusion_from_card(&mk_card(WorkerCardCapsule::OutboxAction {
            targets: vec![orca_protocol::OutboxTargetRef {
                target_type: "jira".into(),
                target_ref: "OPS-42".into(),
                status: Some("sent".into()),
            }],
            command: None,
            message_md: None,
            likely_failure_point: "auth".into(),
            rollback_cmd: "revert".into(),
            edited_by_human: false,
        }))
        .contains("OPS-42"));
    }

    #[test]
    fn store_rebuild_round_trips_mind_trees_and_nodes() {
        let dir = tempfile::tempdir().unwrap();
        let store = V2Store::open(dir.path()).unwrap();
        let tree = mk_tree();
        let root = mk_node("root", None, "root", "waiting", 0);
        let child = mk_node("c1", Some("root"), "explore", "decided", 0);
        store.upsert_mind_tree(&tree).unwrap();
        store.upsert_mind_node(&tree.project_id, &root).unwrap();
        store.upsert_mind_node(&tree.project_id, &child).unwrap();
        drop(store);

        let report = rebuild_db(dir.path()).unwrap();
        assert_eq!(report.mind_trees_count, 1);
        assert_eq!(report.mind_nodes_count, 2);

        let reopened = V2Store::open(dir.path()).unwrap();
        assert_eq!(reopened.list_mind_trees(Some("proj-1"), false).unwrap().len(), 1);
        assert_eq!(reopened.list_mind_nodes("mt-1").unwrap().len(), 2);
    }

    #[test]
    fn option_splitter_handles_bullets_and_numbered_lists() {
        let opts = parse_split_options("1. Backoff: Jittered cap\n- Fixed retry\n* OS wait", "decision");
        assert_eq!(opts.len(), 3);
        assert_eq!(opts[0].0, "Backoff");
        assert_eq!(opts[0].1, "Jittered cap");
        assert_eq!(opts[1].0, "Fixed retry");
        assert_eq!(opts[2].2, "decision");
    }
}
