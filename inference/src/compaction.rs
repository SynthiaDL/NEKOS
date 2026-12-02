//! Shared Stage 1 logical prefix windowing and compaction state machine.
use crate::{CompactionPolicy, Error, HistoryEntry, Result, types::ModelContent};
use serde_json::Value;
use std::time::Duration;

/// Conservative UTF-8 bytes-per-token ratio for warm delta token estimation.
/// Exported so audit/diagnostic tools verify estimator drift against the exact same constant.
pub const COMPACTION_DELTA_BYTES_PER_TOKEN: u64 = 3;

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
    /// Number of calls accumulated in the same physical thread (`0` for stateless/cached HTTP).
    pub linear_calls: u64,
    /// Whether `input_bytes` is newly appended on top of `last_input_tokens` (accumulating threads).
    pub include_input_in_delta: bool,
    /// Empirical idle cache TTL for implicit/session-backed providers (`None` for explicit TTL caches).
    pub cache_idle_ttl: Option<Duration>,
    /// Current wall-clock time as Unix epoch seconds.
    pub now_unix_secs: i64,
    /// True when an explicit remote prefix cache handle (e.g. Gemini `cachedContent`) has expired.
    pub cache_expired: bool,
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

pub(crate) fn validate_compaction_policy(compaction: CompactionPolicy) -> Result<()> {
    if let CompactionPolicy::Compact {
        limit_tokens,
        retain_turns,
    } = compaction
        && (limit_tokens < 1024 || !(1..=1000).contains(&retain_turns))
    {
        return Err(Error::InvalidConfiguration(format!(
            "compaction policy requires limit_tokens >= 1024 and retain_turns in 1..=1000 (got limit_tokens={limit_tokens}, retain_turns={retain_turns})"
        )));
    }
    Ok(())
}

pub(crate) fn plan_prefix_window(input: PrefixWindowInput<'_>) -> Result<PrefixWindowPlan> {
    validate_compaction_policy(input.compaction)?;

    let required_from_idx = input
        .required_from_entry_id
        .and_then(|id| input.entries.iter().position(|entry| entry.id == id));

    let target_anchor_idx = match input.compaction {
        CompactionPolicy::Full => 0,
        CompactionPolicy::Compact { retain_turns, .. } => {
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

    let idle_expired = input.cache_expired
        || input.cache_idle_ttl.is_some_and(|ttl| {
            let ttl_secs = i64::try_from(ttl.as_secs()).unwrap_or(i64::MAX);
            input.saved.is_some_and(|saved| {
                saved
                    .last_used_at
                    .is_some_and(|ts| input.now_unix_secs.saturating_sub(ts) >= ttl_secs)
            })
        });

    let (compacted, compaction_generation) = match input.compaction {
        CompactionPolicy::Full => (false, base_generation),
        CompactionPolicy::Compact { limit_tokens, .. } => {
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

    Ok(PrefixWindowPlan {
        anchor_idx,
        anchor_entry_id,
        compacted,
        anchor_reset,
        saved_reusable,
        compaction_generation,
        estimated_tokens,
    })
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
        && let CompactionPolicy::Compact {
            limit_tokens,
            retain_turns,
        } = compaction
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
mod tests {
    use super::*;

    fn make_entries(count: usize, bytes_per_entry: usize) -> Vec<HistoryEntry> {
        (1..=count)
            .map(|i| HistoryEntry::user_text(format!("t{i}"), "x".repeat(bytes_per_entry)))
            .collect()
    }

    #[test]
    fn cold_start_initializes_anchor_and_does_not_estimate_bytes_without_observed_tokens() {
        let entries = make_entries(10, 10_000);

        let full = plan_prefix_window(PrefixWindowInput {
            saved: None,
            entries: &entries,
            compaction: CompactionPolicy::Full,
            required_from_entry_id: None,
            input_bytes: 5_000,
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: Some(Duration::from_secs(300)),
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert_eq!(full.anchor_idx, 0);
        assert_eq!(full.anchor_entry_id.as_deref(), Some("t1"));
        assert_eq!(full.estimated_tokens, 0);
        assert!(!full.compacted);
        assert!(!full.saved_reusable);

        let compact = plan_prefix_window(PrefixWindowInput {
            saved: None,
            entries: &entries,
            compaction: CompactionPolicy::compact(4096, 3).unwrap(),
            required_from_entry_id: None,
            input_bytes: 5_000,
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: Some(Duration::from_secs(300)),
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert_eq!(compact.anchor_idx, 7);
        assert_eq!(compact.anchor_entry_id.as_deref(), Some("t8"));
        assert_eq!(compact.estimated_tokens, 0);
        assert!(!compact.compacted);

        // Warm call with last_input_tokens = None does not compact via raw byte estimation.
        let synced: Vec<String> = (1..=5).map(|i| format!("t{i}")).collect();
        let no_tokens = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t1"),
                synced_entry_ids: Some(&synced),
                synced_entry_count: synced.len(),
                compaction_generation: 0,
                last_input_tokens: None,
                last_used_at: Some(950),
            }),
            entries: &entries,
            compaction: CompactionPolicy::compact(4096, 3).unwrap(),
            required_from_entry_id: None,
            input_bytes: 5_000,
            linear_calls: 1,
            include_input_in_delta: true,
            cache_idle_ttl: Some(Duration::from_secs(300)),
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert_eq!(no_tokens.estimated_tokens, 0);
        assert!(!no_tokens.compacted);
        assert!(no_tokens.saved_reusable);

        // Clamp backward when required_from_entry_id is earlier than retain_turns window.
        let clamped = plan_prefix_window(PrefixWindowInput {
            saved: None,
            entries: &entries,
            compaction: CompactionPolicy::compact(4096, 3).unwrap(),
            required_from_entry_id: Some("t5"),
            input_bytes: 0,
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: None,
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert_eq!(clamped.anchor_idx, 4);
        assert_eq!(clamped.anchor_entry_id.as_deref(), Some("t5"));
        assert!(!clamped.compacted);
    }

    #[test]
    fn delta_bytes_div_three_boundary_and_hysteresis_guard() {
        assert_eq!(COMPACTION_DELTA_BYTES_PER_TOKEN, 3);
        let entries = make_entries(6, 3_000); // 3000 / 3 = 1000 est tokens per entry
        let synced: Vec<String> = (1..=5).map(|i| format!("t{i}")).collect();
        let policy = CompactionPolicy::compact(5_000, 2).unwrap();

        // 3_999 + (3_000 / 3) = 4_999 < 5_000: stays warm.
        let below = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t1"),
                synced_entry_ids: Some(&synced),
                synced_entry_count: synced.len(),
                compaction_generation: 0,
                last_input_tokens: Some(3_999),
                last_used_at: Some(950),
            }),
            entries: &entries,
            compaction: policy,
            required_from_entry_id: None,
            input_bytes: 0,
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: Some(Duration::from_secs(600)),
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert_eq!(below.estimated_tokens, 4_999);
        assert!(!below.compacted);
        assert!(below.saved_reusable);

        // 4_000 + (3_000 / 3) = 5_000 >= 5_000: triggers compaction!
        let at_limit = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t1"),
                synced_entry_ids: Some(&synced),
                synced_entry_count: synced.len(),
                compaction_generation: 0,
                last_input_tokens: Some(4_000),
                last_used_at: Some(950),
            }),
            entries: &entries,
            compaction: policy,
            required_from_entry_id: None,
            input_bytes: 0,
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: Some(Duration::from_secs(600)),
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert_eq!(at_limit.estimated_tokens, 5_000);
        assert!(at_limit.compacted);
        assert!(!at_limit.saved_reusable);
        assert_eq!(at_limit.anchor_idx, 4);
        assert_eq!(at_limit.anchor_entry_id.as_deref(), Some("t5"));
        assert_eq!(at_limit.compaction_generation, 1);

        // Hysteresis: right after compaction, active window == retain_turns (2) and linear_calls == 1.
        let post_synced = vec!["t5".to_owned(), "t6".to_owned()];
        let guarded = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t5"),
                synced_entry_ids: Some(&post_synced),
                synced_entry_count: post_synced.len(),
                compaction_generation: 1,
                last_input_tokens: Some(5_500),
                last_used_at: Some(950),
            }),
            entries: &entries,
            compaction: policy,
            required_from_entry_id: None,
            input_bytes: 600,
            linear_calls: 1,
            include_input_in_delta: true,
            cache_idle_ttl: Some(Duration::from_secs(600)),
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert!(!guarded.compacted);
        assert!(guarded.saved_reusable);
        assert_eq!(guarded.anchor_idx, 4);

        // On a linear thread with linear_calls > 1, compact to shed accumulated thread payloads!
        let thread_compact = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t5"),
                synced_entry_ids: Some(&post_synced),
                synced_entry_count: post_synced.len(),
                compaction_generation: 1,
                last_input_tokens: Some(5_500),
                last_used_at: Some(950),
            }),
            entries: &entries,
            compaction: policy,
            required_from_entry_id: None,
            input_bytes: 600,
            linear_calls: 2,
            include_input_in_delta: true,
            cache_idle_ttl: Some(Duration::from_secs(600)),
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert!(thread_compact.compacted);
        assert!(!thread_compact.saved_reusable);
        assert_eq!(thread_compact.compaction_generation, 2);
    }

    #[test]
    fn idle_ttl_compacts_compact_policy_only_at_or_after_ttl_and_never_full() {
        let entries = make_entries(6, 300);
        let synced: Vec<String> = (1..=5).map(|i| format!("t{i}")).collect();
        let compact_policy = CompactionPolicy::compact(100_000, 2).unwrap();
        let ttl = Some(Duration::from_secs(300));

        // 299s elapsed (< 300s TTL): does NOT trigger compaction.
        let before_ttl = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t1"),
                synced_entry_ids: Some(&synced),
                synced_entry_count: synced.len(),
                compaction_generation: 0,
                last_input_tokens: Some(2_000),
                last_used_at: Some(1_000),
            }),
            entries: &entries,
            compaction: compact_policy,
            required_from_entry_id: None,
            input_bytes: 0,
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: ttl,
            now_unix_secs: 1_299,
            cache_expired: false,
        })
        .unwrap();
        assert!(!before_ttl.compacted);
        assert!(before_ttl.saved_reusable);
        assert_eq!(before_ttl.anchor_idx, 0);

        // 300s elapsed (>= 300s TTL) with can_shrink_window: triggers idle-TTL compaction!
        let at_ttl = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t1"),
                synced_entry_ids: Some(&synced),
                synced_entry_count: synced.len(),
                compaction_generation: 0,
                last_input_tokens: Some(2_000),
                last_used_at: Some(1_000),
            }),
            entries: &entries,
            compaction: compact_policy,
            required_from_entry_id: None,
            input_bytes: 0,
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: ttl,
            now_unix_secs: 1_300,
            cache_expired: false,
        })
        .unwrap();
        assert!(at_ttl.compacted);
        assert!(!at_ttl.saved_reusable);
        assert_eq!(at_ttl.anchor_idx, 4);
        assert_eq!(at_ttl.anchor_entry_id.as_deref(), Some("t5"));
        assert_eq!(at_ttl.compaction_generation, 1);

        // Even after TTL, CompactionPolicy::Full NEVER compacts!
        let full_past_ttl = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t1"),
                synced_entry_ids: Some(&synced),
                synced_entry_count: synced.len(),
                compaction_generation: 0,
                last_input_tokens: Some(2_000),
                last_used_at: Some(1_000),
            }),
            entries: &entries,
            compaction: CompactionPolicy::Full,
            required_from_entry_id: None,
            input_bytes: 0,
            linear_calls: 5,
            include_input_in_delta: true,
            cache_idle_ttl: ttl,
            now_unix_secs: 5_000,
            cache_expired: true,
        })
        .unwrap();
        assert!(!full_past_ttl.compacted);
        assert!(full_past_ttl.saved_reusable);
        assert_eq!(full_past_ttl.anchor_idx, 0);

        // Idle TTL respects hysteresis when window cannot shrink and linear_calls <= 1.
        let post_synced = vec!["t5".to_owned(), "t6".to_owned()];
        let no_shrink = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t5"),
                synced_entry_ids: Some(&post_synced),
                synced_entry_count: post_synced.len(),
                compaction_generation: 1,
                last_input_tokens: Some(2_000),
                last_used_at: Some(1_000),
            }),
            entries: &entries,
            compaction: compact_policy,
            required_from_entry_id: None,
            input_bytes: 0,
            linear_calls: 1,
            include_input_in_delta: true,
            cache_idle_ttl: ttl,
            now_unix_secs: 5_000,
            cache_expired: false,
        })
        .unwrap();
        assert!(!no_shrink.compacted);
        assert!(no_shrink.saved_reusable);

        // Explicit cache_expired flag (e.g. expired Gemini cachedContent) triggers compaction on Compact.
        let explicit_expired = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t1"),
                synced_entry_ids: Some(&synced),
                synced_entry_count: synced.len(),
                compaction_generation: 0,
                last_input_tokens: Some(2_000),
                last_used_at: None,
            }),
            entries: &entries,
            compaction: compact_policy,
            required_from_entry_id: None,
            input_bytes: 0,
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: None,
            now_unix_secs: 1_000,
            cache_expired: true,
        })
        .unwrap();
        assert!(explicit_expired.compacted);
        assert_eq!(explicit_expired.anchor_idx, 4);
        assert_eq!(explicit_expired.compaction_generation, 1);
    }

    #[test]
    fn compaction_clamps_backward_to_required_from_and_handles_branch_switch() {
        let entries = make_entries(8, 3_000);
        let synced: Vec<String> = (1..=7).map(|i| format!("t{i}")).collect();
        let policy = CompactionPolicy::compact(5_000, 2).unwrap();

        // Compaction wants anchor t7 (idx 6), but required_from is t4 (idx 3) -> clamped to idx 3!
        let clamped = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("t1"),
                synced_entry_ids: Some(&synced),
                synced_entry_count: synced.len(),
                compaction_generation: 0,
                last_input_tokens: Some(5_000),
                last_used_at: Some(950),
            }),
            entries: &entries,
            compaction: policy,
            required_from_entry_id: Some("t4"),
            input_bytes: 0,
            linear_calls: 0,
            include_input_in_delta: false,
            cache_idle_ttl: None,
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert!(clamped.compacted);
        assert_eq!(clamped.anchor_idx, 3);
        assert_eq!(clamped.anchor_entry_id.as_deref(), Some("t4"));
        assert_eq!(clamped.compaction_generation, 1);

        // Missing anchor (branch switch / rollback) resets cleanly.
        let switched = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: Some("branch-other-t3"),
                synced_entry_ids: Some(&["branch-other-t3".into()]),
                synced_entry_count: 1,
                compaction_generation: 2,
                last_input_tokens: Some(3_000),
                last_used_at: Some(950),
            }),
            entries: &entries,
            compaction: policy,
            required_from_entry_id: None,
            input_bytes: 0,
            linear_calls: 3,
            include_input_in_delta: true,
            cache_idle_ttl: None,
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert!(switched.anchor_reset);
        assert!(!switched.saved_reusable);
        assert!(!switched.compacted);
        assert_eq!(switched.anchor_idx, 6);
        assert_eq!(switched.anchor_entry_id.as_deref(), Some("t7"));
    }

    #[test]
    fn turn_zero_empty_anchor_transitions_cleanly_to_turn_one() {
        let entries = make_entries(1, 600);
        let plan = plan_prefix_window(PrefixWindowInput {
            saved: Some(SavedAnchorState {
                anchor_entry_id: None,
                synced_entry_ids: Some(&[]),
                synced_entry_count: 0,
                compaction_generation: 0,
                last_input_tokens: Some(1_000),
                last_used_at: Some(950),
            }),
            entries: &entries,
            compaction: CompactionPolicy::compact(10_000, 4).unwrap(),
            required_from_entry_id: None,
            input_bytes: 300,
            linear_calls: 1,
            include_input_in_delta: true,
            cache_idle_ttl: Some(Duration::from_secs(600)),
            now_unix_secs: 1_000,
            cache_expired: false,
        })
        .unwrap();
        assert_eq!(plan.anchor_idx, 0);
        assert_eq!(plan.anchor_entry_id.as_deref(), Some("t1"));
        assert!(plan.saved_reusable);
        assert!(!plan.anchor_reset);
        assert!(!plan.compacted);
    }
}
