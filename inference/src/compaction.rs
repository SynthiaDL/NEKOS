//! Shared Stage 1 logical prefix windowing and compaction state machine.
use crate::{CompactionPolicy, HistoryEntry, types::ModelContent};
use serde_json::Value;
use std::time::Duration;

/// Conservative UTF-8 bytes-per-token ratio for warm delta token estimation.
/// Exported so audit/diagnostic tools verify estimator drift against the exact same constant.
pub const COMPACTION_DELTA_BYTES_PER_TOKEN: u64 = 3;

/// Empirical idle prefix-cache TTL per managed CLI backend name.
/// Exported so offline audit/diagnostic tools share the exact same TTL source
/// of truth as the backend compaction state machine.
#[must_use]
pub const fn backend_cache_idle_ttl(backend: &str) -> Option<Duration> {
    match backend.as_bytes() {
        b"claude-code" => Some(Duration::from_secs(300)),
        b"antigravity" => Some(Duration::from_secs(240)),
        b"codex-app-server" => Some(Duration::from_secs(3_600)),
        _ => None,
    }
}

pub(crate) fn now_unix_secs() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SavedAnchorState<'a> {
    pub anchor_entry_id: Option<&'a str>,
    pub synced_entry_ids: Option<&'a [String]>,
    pub synced_entry_count: usize,
    pub compaction_generation: u64,
    pub last_input_tokens: Option<u64>,
    pub last_used_at: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PrefixWindowInput<'a> {
    pub saved: Option<SavedAnchorState<'a>>,
    pub entries: &'a [HistoryEntry],
    pub compaction: CompactionPolicy,
    pub required_from_entry_id: Option<&'a str>,
    pub input_bytes: usize,
    /// Number of calls accumulated in the same physical thread.
    pub linear_calls: u64,
    /// Whether `input_bytes` is newly appended on top of `last_input_tokens` (accumulating threads).
    pub include_input_in_delta: bool,
    /// Empirical idle cache TTL for session-backed providers (`None` disables idle-TTL compaction).
    pub cache_idle_ttl: Option<Duration>,
    /// Current wall-clock time as Unix epoch seconds.
    pub now_unix_secs: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PrefixWindowPlan {
    /// Start index into `entries` for the active window (`&entries[anchor_idx..]`).
    pub anchor_idx: usize,
    /// ID of `entries[anchor_idx]`, or `None` when the active window is empty.
    pub anchor_entry_id: Option<String>,
    /// True when compaction triggered on this call, requiring a fresh session/cache/anchor.
    pub compacted: bool,
    /// True when the saved anchor was missing or invalidated (rollback, branch switch, or earlier required entry).
    pub anchor_reset: bool,
    /// True when the saved state remains compatible with the chosen window and may be reused.
    pub saved_reusable: bool,
    /// Compaction generation after this decision.
    pub compaction_generation: u64,
    /// Estimated input tokens evaluated for compaction (`0` on cold start or without observed tokens).
    pub estimated_tokens: u64,
}

pub(crate) fn entries_start_with(entries: &[HistoryEntry], synced_ids: &[String]) -> bool {
    entries.len() >= synced_ids.len()
        && entries
            .iter()
            .zip(synced_ids)
            .all(|(entry, id)| entry.id == *id)
}

pub(crate) fn content_utf8_bytes(content: &ModelContent) -> usize {
    content
        .parts
        .iter()
        .map(|part| {
            part.get("text")
                .and_then(Value::as_str)
                .map_or_else(|| part.to_string().len(), str::len)
        })
        .sum()
}

pub(crate) fn entries_utf8_bytes(entries: &[HistoryEntry]) -> usize {
    entries
        .iter()
        .flat_map(|entry| entry.messages.iter())
        .map(content_utf8_bytes)
        .sum()
}

pub(crate) fn plan_prefix_window(input: PrefixWindowInput<'_>) -> PrefixWindowPlan {
    let required_from_idx = input
        .required_from_entry_id
        .and_then(|id| input.entries.iter().position(|entry| entry.id == id));

    let target_anchor_idx = match input.compaction.retain_turns() {
        None => 0,
        Some(retain_turns) => {
            let idx = input.entries.len().saturating_sub(retain_turns);
            match required_from_idx {
                Some(req) => idx.min(req),
                None => idx,
            }
        }
    };

    let (mut anchor_idx, anchor_reset, mut saved_reusable, base_generation) = match input.saved {
        None => (target_anchor_idx, false, false, 0),
        Some(saved) => {
            if let Some(saved_id) = saved.anchor_entry_id {
                if let Some(found_idx) = input
                    .entries
                    .iter()
                    .position(|entry| entry.id == saved_id)
                {
                    if let Some(req) = required_from_idx
                        && req < found_idx
                    {
                        (req, true, false, saved.compaction_generation)
                    } else {
                        let active = &input.entries[found_idx..];
                        let prefix_ok = match saved.synced_entry_ids {
                            Some(ids) => entries_start_with(active, ids),
                            None => active.len() >= saved.synced_entry_count,
                        };
                        if prefix_ok {
                            (found_idx, false, true, saved.compaction_generation)
                        } else {
                            (target_anchor_idx, true, false, saved.compaction_generation)
                        }
                    }
                } else {
                    (target_anchor_idx, true, false, saved.compaction_generation)
                }
            } else {
                let empty_saved = saved.synced_entry_count == 0
                    && saved.synced_entry_ids.is_none_or(<[_]>::is_empty);
                if empty_saved {
                    (0, false, true, saved.compaction_generation)
                } else {
                    (target_anchor_idx, true, false, saved.compaction_generation)
                }
            }
        }
    };

    let active_entries = &input.entries[anchor_idx..];
    let estimated_tokens = if saved_reusable
        && let Some(saved) = input.saved
        && let Some(last_tokens) = saved.last_input_tokens
    {
        let synced_len = saved.synced_entry_count.min(active_entries.len());
        let delta_entries = &active_entries[synced_len..];
        let delta_bytes = entries_utf8_bytes(delta_entries).saturating_add(
            if input.include_input_in_delta {
                input.input_bytes
            } else {
                0
            },
        );
        last_tokens.saturating_add((delta_bytes as u64) / COMPACTION_DELTA_BYTES_PER_TOKEN)
    } else {
        0
    };

    let idle_expired = input.cache_idle_ttl.is_some_and(|ttl| {
        let ttl_secs = i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX);
        input.saved.is_some_and(|saved| {
            saved
                .last_used_at
                .is_some_and(|ts| input.now_unix_secs.saturating_sub(ts) >= ttl_secs)
        })
    });

    let (compacted, compaction_generation) = match input.compaction.limit_tokens() {
        None => (false, base_generation),
        Some(limit_tokens) => {
            let can_shrink_window = target_anchor_idx > anchor_idx;
            let can_shrink_thread = saved_reusable && input.linear_calls > 1;
            let triggered = estimated_tokens >= limit_tokens || (saved_reusable && idle_expired);
            if (can_shrink_window || can_shrink_thread) && triggered {
                anchor_idx = target_anchor_idx;
                saved_reusable = false;
                (true, base_generation.saturating_add(1))
            } else {
                (false, base_generation)
            }
        }
    };

    let anchor_entry_id = input.entries.get(anchor_idx).map(|entry| entry.id.clone());

    PrefixWindowPlan {
        anchor_idx,
        anchor_entry_id,
        compacted,
        anchor_reset,
        saved_reusable,
        compaction_generation,
        estimated_tokens,
    }
}

pub(crate) fn warn_if_compaction_limit_undersized(
    backend: &str,
    model: &str,
    lane: &str,
    compaction: CompactionPolicy,
    compacted: bool,
    physical_input_tokens: Option<u64>,
) {
    if compacted
        && let (Some(limit_tokens), Some(retain_turns)) =
            (compaction.limit_tokens(), compaction.retain_turns())
        && let Some(actual) = physical_input_tokens
        && actual >= limit_tokens
    {
        tracing::warn!(
            backend,
            model,
            lane,
            physical_input_tokens = actual,
            limit_tokens,
            retain_turns,
            "compacted call still met or exceeded compaction limit; static prompt/fixed context or retained turns may exceed compaction_limit"
        );
    }
}

#[cfg(test)]
#[path = "compaction_tests.rs"]
mod tests;
