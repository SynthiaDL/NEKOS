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
        compaction: CompactionPolicy::full(),
        required_from_entry_id: None,
        input_bytes: 5_000,
        linear_calls: 0,
        include_input_in_delta: false,
        cache_idle_ttl: Some(Duration::from_secs(300)),
        now_unix_secs: 1_000,
    });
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
    });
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
    });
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
    });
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
    });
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
    });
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
    });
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
    });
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
    });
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
    });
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
        compaction: CompactionPolicy::full(),
        required_from_entry_id: None,
        input_bytes: 0,
        linear_calls: 5,
        include_input_in_delta: true,
        cache_idle_ttl: ttl,
        now_unix_secs: 5_000,
    });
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
    });
    assert!(!no_shrink.compacted);
    assert!(no_shrink.saved_reusable);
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
    });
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
    });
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
    });
    assert_eq!(plan.anchor_idx, 0);
    assert_eq!(plan.anchor_entry_id.as_deref(), Some("t1"));
    assert!(plan.saved_reusable);
    assert!(!plan.anchor_reset);
    assert!(!plan.compacted);
}

#[test]
fn backend_cache_idle_ttl_matches_empirical_provider_windows() {
    assert_eq!(
        backend_cache_idle_ttl("claude-code"),
        Some(Duration::from_secs(300))
    );
    assert_eq!(
        backend_cache_idle_ttl("antigravity"),
        Some(Duration::from_secs(240))
    );
    assert_eq!(
        backend_cache_idle_ttl("codex-app-server"),
        Some(Duration::from_secs(3_600))
    );
    assert_eq!(backend_cache_idle_ttl("local"), None);
}
