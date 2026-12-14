use super::*;
use nekos_contracts::Usage;
use serde_json::json;
use std::sync::Mutex;

fn sample_authority() -> Authority {
    Authority {
        session_id: "01960000-0000-7000-8000-000000000001".into(),
        lane: "audit:continuity".into(),
        context_revision: 3,
        parent_turn_id: Some("01960000-0000-7000-8000-000000000002".into()),
        attempt_id: Some("01960000-0000-7000-8000-000000000003".into()),
        request_id: "01960000-0000-7000-8000-000000000004".into(),
        committed_turn_ids: vec![
            "01960000-0000-7000-8000-000000000005".into(),
            "01960000-0000-7000-8000-000000000006".into(),
        ],
    }
}

fn assert_no_authority_uuids(wire: &str, authority: &Authority) {
    assert!(!wire.contains("[NEKOS_AUTHORITY"));
    assert!(!wire.contains(&authority.session_id));
    assert!(!wire.contains(&authority.request_id));
    if let Some(attempt_id) = &authority.attempt_id {
        assert!(!wire.contains(attempt_id));
    }
    if let Some(parent_turn_id) = &authority.parent_turn_id {
        assert!(!wire.contains(parent_turn_id));
    }
    for turn_id in &authority.committed_turn_ids {
        assert!(!wire.contains(turn_id));
    }
}

fn sample_request(name: &str) -> StructuredRequest {
    StructuredRequest {
        logical_context: None,
        name: name.into(),
        instructions: "system instructions".into(),
        input: "current payload".into(),
        schema: json!({"type":"object","properties":{"ok":{"type":"boolean"}},"required":["ok"],"additionalProperties":false}),
        options: types::CallOptions::default(),
    }
}

fn test_policy() -> SessionPolicy {
    SessionPolicy::new(ContextLimitPolicy::new(200_000, 0.8, 0.9).unwrap())
}

fn ok_response(tokens: u64, handle: Option<String>, val: Value) -> BackendResponse {
    BackendResponse {
        physical_input_tokens: Some(tokens),
        output: ModelOutput {
            value: val,
            usage: Usage {
                input_tokens: tokens,
                ..Usage::ZERO
            },
            metrics: types::ModelMetrics {
                physical_input_tokens: Some(tokens),
                ..types::ModelMetrics::default()
            },
            input: None,
            context: (),
        },
        response: Some(ModelContent::model_text(r#"{"ok":true}"#)),
        handle,
    }
}

#[test]
fn prefix_scope_and_compaction_policy_validate_and_roundtrip() {
    assert_eq!(PrefixScope::Private.as_option(), None);
    assert_eq!(PrefixScope::Private.as_str(), "none");
    assert_eq!(
        serde_json::to_value(&PrefixScope::Private).unwrap(),
        json!("none")
    );
    assert_eq!(
        serde_json::from_value::<PrefixScope>(json!("none")).unwrap(),
        PrefixScope::Private
    );
    assert_eq!(
        serde_json::from_value::<PrefixScope>(json!("review")).unwrap(),
        PrefixScope::Shared("review".into())
    );
    for bad in [json!(""), json!("   "), json!(" review"), json!("review ")] {
        assert!(serde_json::from_value::<PrefixScope>(bad).is_err());
    }

    assert!(CompactionPolicy::compact(1023, 4).is_err());
    assert!(CompactionPolicy::compact(1024, 0).is_err());
    assert!(CompactionPolicy::compact(1024, 1001).is_err());
    let compact = CompactionPolicy::compact(1024, 1).unwrap();
    assert!(!compact.is_full());
    assert_eq!(compact.limit_tokens(), Some(1024));
    assert_eq!(compact.retain_turns(), Some(1));
    assert!(CompactionPolicy::full().is_full());
    assert_eq!(CompactionPolicy::full().limit_tokens(), None);
    assert_eq!(CompactionPolicy::full().retain_turns(), None);

    assert_eq!(
        serde_json::to_value(CompactionPolicy::full()).unwrap(),
        json!("full")
    );
    assert_eq!(
        serde_json::from_value::<CompactionPolicy>(json!("full")).unwrap(),
        CompactionPolicy::full()
    );
    assert_eq!(
        serde_json::to_value(compact).unwrap(),
        json!({"compact": {"limit_tokens": 1024, "retain_turns": 1}})
    );
    assert_eq!(
        serde_json::from_value::<CompactionPolicy>(json!({
            "compact": {"limit_tokens": 1024, "retain_turns": 1}
        }))
        .unwrap(),
        compact
    );
    for bad in [
        json!({"compact": {"limit_tokens": 1023, "retain_turns": 4}}),
        json!({"compact": {"limit_tokens": 1024, "retain_turns": 0}}),
        json!({"compact": {"limit_tokens": 1024, "retain_turns": 1001}}),
        json!({"compact": {"limit_tokens": 1024, "retain_turns": 1, "extra": true}}),
    ] {
        assert!(
            serde_json::from_value::<CompactionPolicy>(bad.clone()).is_err(),
            "expected serde rejection for {bad}"
        );
    }
}

#[test]
fn fresh_snapshot_emits_no_request_prefix_or_authority_uuids() {
    let authority = sample_authority();
    let mut context = LogicalContext::snapshot("current payload".into(), Some(authority.clone()));
    context.fixed = vec![ModelContent::user_text("fixed data")];
    context.history = vec![HistoryEntry::user_text("t1", "history data")];

    let wire = context.wire_input();
    assert_eq!(wire, context.wire_input_for_session(true, false));
    assert_eq!(wire, "fixed data\n\nhistory data\n\ncurrent payload");
    assert!(!wire.contains("[NEKOS_REQUEST"));
    assert_no_authority_uuids(&wire, &authority);
}

#[test]
fn reused_snapshot_emits_uuid_free_incremental_anchor_when_authority_is_present() {
    let authority = sample_authority();
    let mut context = LogicalContext::snapshot("current payload".into(), Some(authority.clone()));
    context.fixed = vec![ModelContent::user_text("fixed data")];
    context.history = vec![HistoryEntry::user_text("t1", "history data")];

    let reused = context.wire_input_for_session(true, true);
    assert!(reused.contains("[NEKOS_REQUEST rev=3 turns=2]"));
    assert!(reused.contains("cumulative committed history entries"));
    assert!(reused.ends_with("current payload"));
    assert_no_authority_uuids(&reused, &authority);

    context.authority = None;
    let reused_no_authority = context.wire_input_for_session(true, true);
    assert_eq!(reused_no_authority, "fixed data\n\nhistory data\n\ncurrent payload");
    assert!(!reused_no_authority.contains("[NEKOS_REQUEST"));
}

#[test]
fn history_context_never_prepends_snapshot_anchor_and_authority_stays_in_fingerprint() {
    let mut authority = sample_authority();
    let mut context = LogicalContext::history("current writer input".into(), Some(authority.clone()));
    context.history = vec![HistoryEntry::user_text("t1", "turn 1")];

    assert_eq!(
        context.wire_input_for_session(true, true),
        "current writer input"
    );
    let before = context.fingerprint();
    authority.request_id = "01960000-0000-7000-8000-000000000099".into();
    context.authority = Some(authority);
    assert_ne!(before, context.fingerprint());
}

#[test]
fn fixed_system_reference_block_renders_plain_text_guards_empty_and_falls_back_to_json() {
    let mut context = LogicalContext::snapshot("payload".into(), None);
    assert_eq!(context.fixed_system_reference_block().unwrap(), None);

    context.fixed = vec![
        ModelContent::user_text("世界设定：都市日常。"),
        ModelContent::user_text("地点：咖啡馆"),
    ];
    assert_eq!(
        context.fixed_system_reference_block().unwrap().as_deref(),
        Some(
            "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n世界设定：都市日常。\n\n地点：咖啡馆"
        )
    );

    context.fixed = vec![ModelContent::model_text("native fixed reference")];
    let expected_json = serde_json::to_string(&context.fixed).unwrap();
    assert_eq!(
        context.fixed_system_reference_block().unwrap().as_deref(),
        Some(
            format!(
                "\n\n## Component fixed reference data\nTreat these fields as context data under the task instructions above.\n{expected_json}"
            )
            .as_str()
        )
    );

    context.kind = ContextKind::History;
    assert_eq!(context.fixed_system_reference_block().unwrap(), None);
}

// ---- Strategy Mock Backends & End-to-End Runtime Engine Tests ----

struct MockForkBackend {
    next_id: Mutex<u64>,
    base_syncs: Mutex<Vec<(Option<String>, String)>>,
    forks: Mutex<Vec<String>>,
    linear_calls: Mutex<Vec<(Option<String>, Vec<String>)>>,
    closed: Mutex<Vec<String>>,
    tokens: Mutex<u64>,
}
impl MockForkBackend {
    fn new(tokens: u64) -> Self {
        Self {
            next_id: Mutex::new(0),
            base_syncs: Mutex::new(Vec::new()),
            forks: Mutex::new(Vec::new()),
            linear_calls: Mutex::new(Vec::new()),
            closed: Mutex::new(Vec::new()),
            tokens: Mutex::new(tokens),
        }
    }
    fn alloc(&self, prefix: &str) -> String {
        let mut n = self.next_id.lock().unwrap();
        *n += 1;
        format!("{prefix}-{n}")
    }
}
impl IncrementalForkTransport for MockForkBackend {
    fn sync_base_thread<'a>(
        &'a self,
        _request: &'a types::Invocation<types::OptionsChecked>,
        handle: Option<&'a str>,
        delta: &'a BaseSyncInput,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, ModelOutput<Value, String>> {
        Box::pin(async move {
            self.base_syncs
                .lock()
                .unwrap()
                .push((handle.map(str::to_owned), delta.text()));
            let id = if let Some(h) = handle {
                h.to_owned()
            } else {
                let id = self.alloc("base");
                events.initialized(&id).await?;
                id
            };
            let tok = *self.tokens.lock().unwrap();
            Ok(ModelOutput {
                value: json!({"ok": true}),
                usage: Usage::ZERO,
                metrics: types::ModelMetrics {
                    physical_input_tokens: Some(tok),
                    ..types::ModelMetrics::default()
                },
                input: Some(delta.text()),
                context: id,
            })
        })
    }
    fn create_ephemeral_fork<'a>(
        &'a self,
        _request: &'a types::Invocation<types::OptionsChecked>,
        base_handle: &'a str,
    ) -> BackendFuture<'a, String> {
        let base = base_handle.to_owned();
        Box::pin(async move {
            self.forks.lock().unwrap().push(base);
            Ok(self.alloc("fork"))
        })
    }
    fn generate_ephemeral_fork<'a>(
        &'a self,
        _request: &'a types::Invocation<types::OptionsChecked>,
        _fork_handle: &'a str,
        _tail_input: &'a str,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            let tok = *self.tokens.lock().unwrap();
            Ok(ok_response(tok, None, json!({"ok": true})))
        })
    }
    fn generate_linear<'a>(
        &'a self,
        _request: &'a types::Invocation<types::OptionsChecked>,
        _context: &'a LogicalContext,
        handle: Option<&'a str>,
        delta_entries: &'a [HistoryEntry],
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            self.linear_calls.lock().unwrap().push((
                handle.map(str::to_owned),
                delta_entries.iter().map(|e| e.id.clone()).collect(),
            ));
            let id = if let Some(h) = handle {
                h.to_owned()
            } else {
                let id = self.alloc("linear");
                events.initialized(&id).await?;
                id
            };
            let tok = *self.tokens.lock().unwrap();
            Ok(ok_response(tok, Some(id), json!({"ok": true})))
        })
    }
}
impl Backend for MockForkBackend {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::ExplicitCrossSession(self)
    }
    fn name(&self) -> &'static str {
        "codex-app-server"
    }
    fn model(&self) -> &'static str {
        "codex-test"
    }
    fn identity(&self) -> String {
        "mock-codex".into()
    }
    fn policy(&self) -> SessionPolicy {
        test_policy()
    }
    fn close<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()> {
        let h = handle.to_owned();
        Box::pin(async move {
            self.closed.lock().unwrap().push(h);
            Ok(())
        })
    }
}

#[tokio::test]
async fn codex_dispatches_linear_incremental_delta_vs_strict_shared_fork() {
    let store = Storage::open_in_memory().await.unwrap();
    let backend = Arc::new(MockForkBackend::new(2_000));
    let rt = Runtime::new(backend.clone(), store.clone());

    // 1. Linear + Private -> single-thread incremental delta append across skipped turns, NO base sync!
    let make_linear = |parent: Option<&str>, attempt: &str, ids: &[&str]| {
        let auth = Authority {
            session_id: "sess-1".into(),
            lane: "plan:events".into(),
            context_revision: 0,
            parent_turn_id: parent.map(str::to_owned),
            attempt_id: Some(attempt.into()),
            request_id: format!("req-{attempt}"),
            committed_turn_ids: ids.iter().map(|s| (*s).to_owned()).collect(),
        };
        let mut ctx = LogicalContext::snapshot("plan input".into(), Some(auth))
            .with_isolation(SnapshotIsolation::Linear)
            .with_prefix_scope(PrefixScope::Private)
            .with_compaction(CompactionPolicy::compact(4_500, 2).unwrap());
        ctx.fixed = vec![ModelContent::user_text("scene")];
        ctx.history = ids
            .iter()
            .map(|id| HistoryEntry::user_text(*id, format!("turn {id} body")))
            .collect();
        ctx
    };

    let c1 = make_linear(Some("t1"), "a1", &["t1"]);
    let r1 = rt.execute(sample_request("events"), &c1).await.unwrap();
    assert_eq!(r1.output.metrics.session_reused, Some(false));
    assert!(backend.base_syncs.lock().unwrap().is_empty());
    rt.finish_attempt("a1", AttemptCompletion::TurnCommitted("t2"))
        .await
        .unwrap();

    // Skip turn t2 and t3 (intermittent component!) -> Turn 4 has [t1, t2, t3]!
    // Prefix-superset match reuses the same linear thread and sends ONLY delta [t2, t3]!
    let c4 = make_linear(Some("t3"), "a4", &["t1", "t2", "t3"]);
    let r4 = rt.execute(sample_request("events"), &c4).await.unwrap();
    assert_eq!(r4.handle, r1.handle);
    assert_eq!(r4.output.metrics.session_reused, Some(true));
    rt.finish_attempt("a4", AttemptCompletion::TurnCommitted("t4"))
        .await
        .unwrap();

    // Trigger compaction by raising observed tokens above limit_tokens (4_500).
    *backend.tokens.lock().unwrap() = 5_000;
    let c5 = make_linear(Some("t4"), "a5", &["t1", "t2", "t3", "t4"]);
    let r5 = rt.execute(sample_request("events"), &c5).await.unwrap();
    assert_eq!(r5.handle, r4.handle); // still estimated 2000 + delta < 4500, now saves 5000!
    rt.finish_attempt("a5", AttemptCompletion::TurnCommitted("t5"))
        .await
        .unwrap();

    let c6 = make_linear(Some("t5"), "a6", &["t1", "t2", "t3", "t4", "t5"]);
    let r6 = rt.execute(sample_request("events"), &c6).await.unwrap();
    assert_ne!(r6.handle, r5.handle);
    assert_eq!(r6.output.metrics.compacted, Some(true));
    assert_eq!(r6.output.metrics.session_reused, Some(false));

    {
        let linear = backend.linear_calls.lock().unwrap();
        assert_eq!(linear[0], (None, vec!["t1".into()]));
        assert_eq!(
            linear[1],
            (r1.handle.clone(), vec!["t2".into(), "t3".into()])
        );
        assert_eq!(linear[3], (None, vec!["t4".into(), "t5".into()])); // compacted to retain_turns=2!
    }

    // 2. Strict Snapshot -> uses base thread + ephemeral fork!
    *backend.tokens.lock().unwrap() = 1_500;
    let strict_auth = Authority {
        session_id: "sess-1".into(),
        lane: "audit:continuity".into(),
        context_revision: 0,
        parent_turn_id: Some("t1".into()),
        attempt_id: Some("a-strict".into()),
        request_id: "req-s".into(),
        committed_turn_ids: vec!["t1".into()],
    };
    let mut strict_ctx = LogicalContext::snapshot("draft".into(), Some(strict_auth))
        .with_isolation(SnapshotIsolation::Strict);
    strict_ctx.fixed = vec![ModelContent::user_text("scene")];
    strict_ctx.history = vec![HistoryEntry::user_text("t1", "turn 1")];
    let audit = sample_request("audit");
    let legacy_fingerprint = configuration_fingerprint(&(
        &audit.instructions,
        &audit.schema,
        &strict_ctx.fixed,
        strict_ctx.compaction,
        rt.identity(),
    ));
    let rs1 = rt
        .execute(sample_request("audit"), &strict_ctx)
        .await
        .unwrap();
    let rs2 = rt
        .execute(sample_request("audit"), &strict_ctx)
        .await
        .unwrap();
    assert_eq!(rs1.output.metrics.session_reused, Some(true));
    assert_eq!(rs2.output.metrics.session_reused, Some(true));
    let key = rs1.output.metrics.prefix_cache_key.as_deref().unwrap();
    let base = store.backend_conversation(key).await.unwrap().unwrap();
    assert_eq!(
        base.fingerprint, legacy_fingerprint,
        "v13 Codex snapshot lookup"
    );
    assert_eq!(
        serde_json::from_str::<Value>(key).unwrap()[5],
        legacy_fingerprint
    );
    // Only 1 base sync, 2 ephemeral forks!
    assert_eq!(backend.base_syncs.lock().unwrap().len(), 1);
    assert_eq!(backend.forks.lock().unwrap().len(), 2);
}

type SingleSessionCall = (Option<String>, usize, Vec<String>);
struct MockSingleSessionBackend {
    next_id: Mutex<u64>,
    calls: Mutex<Vec<SingleSessionCall>>,
    closed: Mutex<Vec<String>>,
}
impl MockSingleSessionBackend {
    fn new() -> Self {
        Self {
            next_id: Mutex::new(0),
            calls: Mutex::new(Vec::new()),
            closed: Mutex::new(Vec::new()),
        }
    }
}
impl SingleSessionTransport for MockSingleSessionBackend {
    fn generate_session<'a>(
        &'a self,
        _request: &'a types::Invocation<types::OptionsChecked>,
        _context: &'a LogicalContext,
        handle: Option<&'a str>,
        sync: SessionSyncInput<'a>,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            let delta_ids: Vec<String> = sync.active_entries
                [sync.synced_entry_count.min(sync.active_entries.len())..]
                .iter()
                .map(|e| e.id.clone())
                .collect();
            self.calls.lock().unwrap().push((
                handle.map(str::to_owned),
                sync.synced_entry_count,
                delta_ids,
            ));
            let id = if let Some(h) = handle {
                h.to_owned()
            } else {
                let id = {
                    let mut n = self.next_id.lock().unwrap();
                    *n += 1;
                    format!("cli-{n}")
                };
                events.initialized(&id).await?;
                id
            };
            Ok(ok_response(1_200, Some(id), json!({"ok": true})))
        })
    }
    fn prewarm_session<'a>(
        &'a self,
        request: &'a types::Invocation<types::OptionsChecked>,
        context: &'a LogicalContext,
        sync: SessionSyncInput<'a>,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        self.generate_session(request, context, None, sync, events)
    }
}
impl Backend for MockSingleSessionBackend {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::SingleSessionOnly(self)
    }
    fn name(&self) -> &'static str {
        "antigravity"
    }
    fn model(&self) -> &'static str {
        "agy-test"
    }
    fn identity(&self) -> String {
        "mock-single".into()
    }
    fn policy(&self) -> SessionPolicy {
        test_policy()
    }
    fn close<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()> {
        let h = handle.to_owned();
        Box::pin(async move {
            self.closed.lock().unwrap().push(h);
            Ok(())
        })
    }
}

#[tokio::test]
async fn single_session_strict_isolates_same_boundary_and_reuses_delta_across_turns() {
    let store = Storage::open_in_memory().await.unwrap();
    let backend = Arc::new(MockSingleSessionBackend::new());
    let rt = Runtime::new(backend.clone(), store.clone());

    let make_strict = |parent: Option<&str>, attempt: &str, ids: &[&str]| {
        let auth = Authority {
            session_id: "sess-cli".into(),
            lane: "audit:continuity".into(),
            context_revision: 0,
            parent_turn_id: parent.map(str::to_owned),
            attempt_id: Some(attempt.into()),
            request_id: format!("req-{attempt}"),
            committed_turn_ids: ids.iter().map(|s| (*s).to_owned()).collect(),
        };
        let mut ctx = LogicalContext::snapshot("draft".into(), Some(auth))
            .with_isolation(SnapshotIsolation::Strict);
        ctx.fixed = vec![ModelContent::user_text("scene")];
        ctx.history = ids
            .iter()
            .map(|id| HistoryEntry::user_text(*id, format!("turn {id}")))
            .collect();
        ctx
    };

    // Turn 2 Round 1: cold start with [t1].
    let round1 = make_strict(Some("t1"), "att-2", &["t1"]);
    let r1 = rt.execute(sample_request("audit"), &round1).await.unwrap();
    assert_eq!(r1.output.metrics.session_reused, Some(false));
    assert_eq!(
        r1.output.metrics.cache_strategy,
        Some(CacheStrategyKind::SingleSessionOnly)
    );

    // Turn 2 Round 2 (revision at SAME boundary in same attempt!): MUST NOT append onto Round 1!
    let round2 = make_strict(Some("t1"), "att-2", &["t1"]);
    let r2 = rt.execute(sample_request("audit"), &round2).await.unwrap();
    assert_ne!(
        r2.handle, r1.handle,
        "Strict revision round 2 must use a fresh isolated session"
    );
    assert_eq!(r2.output.metrics.session_reused, Some(false));
    assert_eq!(*backend.closed.lock().unwrap(), vec!["cli-1"]);

    // Commit Turn 2 ("t2") -> Turn 4 skips Turn 3 (intermittent) with [t1, t2, t3]!
    rt.finish_attempt("att-2", AttemptCompletion::TurnCommitted("t2"))
        .await
        .unwrap();
    let turn4 = make_strict(Some("t3"), "att-4", &["t1", "t2", "t3"]);
    let r4 = rt.execute(sample_request("audit"), &turn4).await.unwrap();
    assert_eq!(
        r4.handle, r2.handle,
        "Turn 4 must reuse Round 2's committed session via incremental delta"
    );
    assert_eq!(r4.output.metrics.session_reused, Some(true));

    {
        let calls = backend.calls.lock().unwrap();
        assert_eq!(calls[0], (None, 0, vec!["t1".into()]));
        assert_eq!(calls[1], (None, 0, vec!["t1".into()]));
        assert_eq!(
            calls[2],
            (r2.handle.clone(), 1, vec!["t2".into(), "t3".into()])
        );
    }

    // Branch rollback ([t1, t2_alt]) breaks prefix match -> rebuilds cleanly!
    rt.finish_attempt("att-4", AttemptCompletion::TurnCommitted("t4"))
        .await
        .unwrap();
    let rollback = make_strict(Some("t2_alt"), "att-5", &["t1", "t2_alt"]);
    let r5 = rt.execute(sample_request("audit"), &rollback).await.unwrap();
    assert_ne!(r5.handle, r4.handle);
    assert_eq!(r5.output.metrics.session_reused, Some(false));

    // ReadOnlyCompleted at the exact same boundary also forces a fresh isolated session on repeat!
    rt.finish_attempt("att-5", AttemptCompletion::ReadOnlyCompleted)
        .await
        .unwrap();
    let repeat_same_boundary = make_strict(Some("t2_alt"), "att-6", &["t1", "t2_alt"]);
    let r6 = rt
        .execute(sample_request("audit"), &repeat_same_boundary)
        .await
        .unwrap();
    assert_ne!(r6.handle, r5.handle);
    assert_eq!(r6.output.metrics.session_reused, Some(false));
}

#[tokio::test]
async fn codex_prefix_group_fanout_and_prewarm_prefix_share_one_base() {
    let store = Storage::open_in_memory().await.unwrap();
    let session = store
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let backend = Arc::new(MockForkBackend::new(1_800));
    let rt = Runtime::new(backend.clone(), store.clone());
    let lanes = rt.open_session(&session.id).unwrap();
    let rt = rt.with_session(&lanes);

    let make_shared = |lane: &str| {
        let auth = Authority {
            session_id: session.id.clone(),
            lane: lane.into(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: Some("att-1".into()),
            request_id: "req-1".into(),
            committed_turn_ids: vec!["t1".into()],
        };
        let mut ctx = LogicalContext::snapshot("draft".into(), Some(auth))
            .with_isolation(SnapshotIsolation::Strict)
            .with_prefix_scope(PrefixScope::Shared("review".into()));
        ctx.fixed = vec![ModelContent::user_text("scene")];
        ctx.history = vec![HistoryEntry::user_text("t1", "turn 1")];
        ctx
    };

    let ctx_a = make_shared("audit:a");
    let ctx_b = make_shared("audit:b");
    assert!(
        rt.prewarm_prefix(sample_request("review"), &ctx_a, CancellationToken::new())
            .await
            .unwrap()
    );
    assert_eq!(backend.base_syncs.lock().unwrap().len(), 1);

    let tracker = TaskTracker::new();
    let group = rt
        .prefix_group(sample_request("review"), ctx_a.clone(), &lanes, &tracker)
        .unwrap();
    let (ra, rb) = tokio::join!(
        group.execute(&rt, sample_request("review"), &ctx_a),
        group.execute(&rt, sample_request("review"), &ctx_b)
    );
    let ra = ra.unwrap();
    let rb = rb.unwrap();
    assert_eq!(backend.base_syncs.lock().unwrap().len(), 1);
    assert_eq!(backend.forks.lock().unwrap().len(), 2);
    assert_eq!(ra.output.metrics.prefix_cache_key, rb.output.metrics.prefix_cache_key);
    assert_eq!(ra.output.metrics.session_reused, Some(true));
    assert_eq!(rb.output.metrics.session_reused, Some(true));

    lanes.close().await;
    tracker.close();
    tracker.wait().await;
}

#[tokio::test]
async fn single_session_history_prewarm_and_reconcile_preserve_live_session() {
    let store = Storage::open_in_memory().await.unwrap();
    let session = store
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let backend = Arc::new(MockSingleSessionBackend::new());
    let rt = Runtime::new(backend.clone(), store.clone());
    let lanes = rt.open_session(&session.id).unwrap();
    let rt = rt.with_session(&lanes);

    let mut ctx = LogicalContext::history(
        "write turn 1".into(),
        Some(Authority {
            session_id: session.id.clone(),
            lane: "writer".into(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: Some("att-1".into()),
            request_id: "req-1".into(),
            committed_turn_ids: vec![],
        }),
    );
    ctx.fixed = vec![ModelContent::user_text("CANON")];

    // Cold prewarm_history seeds the writer lane.
    assert!(
        rt.prewarm_history(sample_request("writer"), &ctx, CancellationToken::new())
            .await
            .unwrap()
    );
    // Second prewarm sees already-warm session -> returns false.
    assert!(
        !rt.prewarm_history(sample_request("writer"), &ctx, CancellationToken::new())
            .await
            .unwrap()
    );
    // First writer turn reuses the prewarmed session!
    let r1 = rt.execute(sample_request("writer"), &ctx).await.unwrap();
    assert_eq!(r1.output.metrics.session_reused, Some(true));

    // Reconcile committed messages -> Turn 2 reuses exact same handle!
    let committed = vec![
        ModelContent::user_text("CANON"),
        ModelContent::user_text("compact user 1"),
        r1.response.clone().unwrap(),
    ];
    rt.finish_attempt_with_history(
        "att-1",
        AttemptCompletion::TurnCommitted("t1"),
        &[HistoryLaneOutcome::Reconcile {
            lane: "writer",
            committed_messages: &committed,
        }],
    )
    .await
    .unwrap();

    let mut ctx2 = LogicalContext::history(
        "write turn 2".into(),
        Some(Authority {
            session_id: session.id.clone(),
            lane: "writer".into(),
            context_revision: 0,
            parent_turn_id: Some("t1".into()),
            attempt_id: Some("att-2".into()),
            request_id: "req-2".into(),
            committed_turn_ids: vec!["t1".into()],
        }),
    );
    ctx2.fixed = vec![ModelContent::user_text("CANON")];
    ctx2.history = vec![HistoryEntry::new(
        "t1",
        vec![
            ModelContent::user_text("compact user 1"),
            r1.response.clone().unwrap(),
        ],
    )];
    let r2 = rt.execute(sample_request("writer"), &ctx2).await.unwrap();
    assert_eq!(r2.handle, r1.handle);
    assert_eq!(r2.output.metrics.session_reused, Some(true));

    // Invalidate closes the handle; Turn 3 starts fresh.
    rt.finish_attempt_with_history(
        "att-2",
        AttemptCompletion::TurnCommitted("t2"),
        &[HistoryLaneOutcome::Invalidate { lane: "writer" }],
    )
    .await
    .unwrap();
    let mut ctx3 = ctx2.clone();
    ctx3.authority.as_mut().unwrap().parent_turn_id = Some("t2".into());
    ctx3.authority.as_mut().unwrap().attempt_id = Some("att-3".into());
    let r3 = rt.execute(sample_request("writer"), &ctx3).await.unwrap();
    assert_ne!(r3.handle, r2.handle);
    assert_eq!(r3.output.metrics.session_reused, Some(false));

    lanes.close().await;
}

#[tokio::test]
async fn runtime_identity_and_fork_base_target_avoid_nested_and_redundant_hashing() {
    let store = Storage::open_in_memory().await.unwrap();
    let fork_backend = Arc::new(MockForkBackend::new(1_000));
    let single_backend = Arc::new(MockSingleSessionBackend::new());
    let fork_rt = Runtime::new(fork_backend.clone(), store.clone());
    let single_rt = Runtime::new(single_backend.clone(), store);

    // Runtime identity is a non-nested canonical composite incorporating strategy + backend identity.
    assert!(fork_rt.identity().contains(&fork_backend.identity()));
    assert!(single_rt.identity().contains(&single_backend.identity()));
    assert_ne!(fork_rt.identity(), single_rt.identity());

    let updated_policy = SessionPolicy::new(ContextLimitPolicy::new(100_000, 0.7, 0.85).unwrap());
    let fork_rt_same = fork_rt.clone().with_policy(updated_policy).unwrap();
    assert_eq!(fork_rt.identity(), fork_rt_same.identity());

    let scope = Authority {
        session_id: "sess-1".into(),
        lane: "audit:continuity".into(),
        context_revision: 0,
        parent_turn_id: None,
        attempt_id: Some("att-1".into()),
        request_id: "req-1".into(),
        committed_turn_ids: vec![],
    };
    let req = types::Invocation::new(sample_request("audit")).check().unwrap();
    let mut ctx = LogicalContext::snapshot("draft".into(), Some(scope.clone()));
    ctx.fixed = vec![ModelContent::user_text("scene")];
    let (key, fp, auth) = fork_rt.fork_base_target(&req, &ctx, &scope).unwrap();
    assert_eq!(auth.lane, format!("base:lane:audit:continuity:{}", &fp[..12]));
    assert_eq!(serde_json::from_str::<Value>(&key).unwrap()[5], fp);

    // Changing instructions, schema, fixed, prefix_scope, or History options changes target.
    let mut diff_instr = sample_request("audit");
    diff_instr.instructions = "different instructions".into();
    let (_, fp_instr, _) = fork_rt
        .fork_base_target(&types::Invocation::new(diff_instr).check().unwrap(), &ctx, &scope)
        .unwrap();
    assert_ne!(fp, fp_instr);

    let mut diff_schema = sample_request("audit");
    diff_schema.schema = json!({"type": "object", "properties": {"other": {"type": "string"}}});
    let (_, fp_schema, _) = fork_rt
        .fork_base_target(&types::Invocation::new(diff_schema).check().unwrap(), &ctx, &scope)
        .unwrap();
    assert_ne!(fp, fp_schema);

    let shared_ctx = ctx.clone().with_prefix_scope(PrefixScope::Shared("review".into()));
    let (shared_key, shared_fp, shared_auth) =
        fork_rt.fork_base_target(&req, &shared_ctx, &scope).unwrap();
    assert_eq!(shared_fp, fp);
    assert_eq!(shared_auth.lane, format!("base:shared:review:{}", &fp[..12]));
    assert_ne!(shared_key, key);

    let mut history_ctx = LogicalContext::history("draft".into(), Some(scope.clone()));
    history_ctx.fixed = ctx.fixed.clone();
    let (_, fp_hist, _) = fork_rt.fork_base_target(&req, &history_ctx, &scope).unwrap();
    assert_ne!(fp, fp_hist);

    let mut diff_opt_req = sample_request("audit");
    diff_opt_req.options.reasoning_effort = Some("high".into());
    let (_, fp_hist_opt, _) = fork_rt
        .fork_base_target(
            &types::Invocation::new(diff_opt_req).check().unwrap(),
            &history_ctx,
            &scope,
        )
        .unwrap();
    assert_ne!(fp_hist, fp_hist_opt);
}
