use nekos_inference::Error as InferenceError;

use nekos_contracts::Usage;
use nekos_inference::{
    AttemptCompletion, Authority, Backend, BackendFuture, BackendResponse, CacheStrategy,
    CompactionPolicy, ContextKind, ExplicitCacheTransport, HistoryEntry,
    ImmutablePrefixCacheTransport, IncrementalForkTransport, LogicalContext, PrefixScope, Runtime,
    SessionEvents, SessionPolicy, SessionSyncInput, SingleSessionTransport, SnapshotIsolation,
    types::{CallOptions, ModelContent, ModelMetrics, ModelOutput, StructuredRequest},
};
use nekos_storage::Storage;
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
#[derive(Default)]
struct Calls {
    calls: Mutex<Vec<(String, Option<String>, String)>>,
    closed: Mutex<Vec<String>>,
    active: AtomicUsize,
    max_active: AtomicUsize,
    entered: tokio::sync::Notify,
    closed_event: tokio::sync::Notify,
    block_next_close: AtomicBool,
    close_started: tokio::sync::Notify,
}
struct Fake {
    kind: &'static str,
    calls: Arc<Calls>,
    delay: bool,
    tokens: u64,
}
impl SingleSessionTransport for Fake {
    fn generate_session<'a>(
        &'a self,
        r: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        c: &'a LogicalContext,
        h: Option<&'a str>,
        sync: SessionSyncInput<'a>,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            let messages = c.messages_for_entries(sync.active_entries);
            let handle = h.map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
            events.initialized(&handle).await?;
            self.calls.calls.lock().unwrap().push((
                handle.clone(),
                h.map(str::to_owned),
                c.fingerprint(),
            ));
            self.calls.entered.notify_one();
            if self.delay {
                let n = self.calls.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.calls.max_active.fetch_max(n, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(70)).await;
                self.calls.active.fetch_sub(1, Ordering::SeqCst);
            }
            if c.input.text() == "cancel" {
                std::future::pending::<()>().await;
            }
            if c.input.text() == "fail" {
                return Err(InferenceError::InvalidModelOutput("fixture failure".into()));
            }
            let value = if c.input.text() == "bad-schema" {
                json!({"wrong":1})
            } else {
                json!({"answer":c.input.text(),"messages":messages})
            };
            let response = ModelContent {
                role: "model".into(),
                parts: vec![
                    json!({"text":serde_json::to_string(&value)? ,"thoughtSignature":"same-attempt"}),
                ],
            };
            let _ = r;
            Ok(BackendResponse {
                physical_input_tokens: (c.input.text() != "usage-omitted").then_some(self.tokens),
                response: Some(response),
                handle: Some(handle),
                output: ModelOutput {
                    value,
                    usage: Usage {
                        input_tokens: self.tokens,
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                },
            })
        })
    }
    fn prewarm_session<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a LogicalContext,
        _: SessionSyncInput<'a>,
        _: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async { unreachable!("Fake does not support prewarm") })
    }
}
impl Backend for Fake {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::SingleSessionOnly(self)
    }
    fn name(&self) -> &'static str {
        self.kind
    }
    fn model(&self) -> &'static str {
        "fixture"
    }
    fn identity(&self) -> String {
        format!("{}-fixture", self.kind)
    }
    fn policy(&self) -> SessionPolicy {
        SessionPolicy::new(nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap())
    }
    fn close<'a>(&'a self, h: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async move {
            if self.calls.block_next_close.swap(false, Ordering::SeqCst) {
                self.calls.close_started.notify_one();
                std::future::pending::<()>().await;
            }
            self.calls.closed.lock().unwrap().push(h.into());
            self.calls.closed_event.notify_one();
            Ok(())
        })
    }
}
fn context(session: &str, lane: &str, attempt: &str) -> LogicalContext {
    LogicalContext::snapshot(
        "current".into(),
        Some(Authority {
            session_id: session.into(),
            lane: lane.into(),
            context_revision: 0,
            parent_turn_id: None,
            attempt_id: Some(attempt.into()),
            request_id: format!("request-{attempt}"),
            committed_turn_ids: vec![],
        }),
    )
    .with_isolation(SnapshotIsolation::Linear)
}
fn request() -> StructuredRequest {
    StructuredRequest {
        logical_context: None,
        name: "component".into(),
        instructions: "fixed task. ".repeat(12),
        input: "current".into(),
        schema: json!({"type":"object","properties":{"answer":{"type":"string"},"messages":{"type":"array"}},"required":["answer","messages"],"additionalProperties":false}),
        options: CallOptions::default(),
    }
}
fn runtime(kind: &'static str, store: Storage) -> (Runtime, Arc<Calls>) {
    let calls = Arc::new(Calls::default());
    (
        Runtime::new(
            Arc::new(Fake {
                kind,
                calls: calls.clone(),
                delay: false,
                tokens: 100,
            }),
            store,
        ),
        calls,
    )
}
async fn in_memory_runtime(kind: &'static str) -> (Runtime, Arc<Calls>) {
    runtime(kind, Storage::open_in_memory().await.unwrap())
}
#[tokio::test]
async fn codex_reuses_scopes_and_isolates_session_lane_revision_and_task() {
    let (rt, calls) = in_memory_runtime("codex-app-server").await;
    let mut c = context("one", "persona", "a");
    let r = request();
    let first = rt.execute(r.clone(), &c).await.unwrap().handle;
    assert_eq!(first, rt.execute(r.clone(), &c).await.unwrap().handle);
    c.authority.as_mut().unwrap().lane = "audit".into();
    assert_ne!(first, rt.execute(r.clone(), &c).await.unwrap().handle);
    c.authority.as_mut().unwrap().lane = "persona".into();
    c.authority.as_mut().unwrap().session_id = "two".into();
    assert_ne!(first, rt.execute(r.clone(), &c).await.unwrap().handle);
    c.authority.as_mut().unwrap().session_id = "one".into();
    c.authority.as_mut().unwrap().context_revision = 1;
    assert_ne!(first, rt.execute(r.clone(), &c).await.unwrap().handle);
    c.authority.as_mut().unwrap().context_revision = 0;
    let mut changed = r;
    changed.instructions.push_str(" revised");
    assert_ne!(first, rt.execute(changed, &c).await.unwrap().handle);
    assert_eq!(calls.calls.lock().unwrap().len(), 6);
}
#[tokio::test(start_paused = true)]
async fn delayed_cleanup_preserves_the_newer_invocation() {
    let calls = Arc::new(Calls::default());
    let rt = Runtime::new(
        Arc::new(Fake {
            kind: "codex-app-server",
            calls: calls.clone(),
            delay: true,
            tokens: 100,
        }),
        Storage::open_in_memory().await.unwrap(),
    );
    let rt = rt.with_session(&rt.open_session("delayed-cleanup").unwrap());
    let old_context = context("delayed-cleanup", "audit", "old");
    let next_context = context("delayed-cleanup", "audit", "next");
    let first = rt.execute(request(), &old_context);
    let second = rt.execute(request(), &next_context);
    let cleanup = rt.finish_attempt("old", AttemptCompletion::Aborted);
    tokio::pin!(first, second, cleanup);
    // Pause the first invocation in generate. Queue its successor, then queue
    // cleanup with the first invocation's snapshot, in FIFO lane-lock order.
    tokio::select! {
        result = &mut first => panic!("first invocation returned early: {result:?}"),
        () = calls.entered.notified() => {}
    }
    assert!(futures::poll!(&mut second).is_pending());
    assert!(futures::poll!(&mut cleanup).is_pending());
    let old_handle = first.await.unwrap().handle.unwrap();
    let next_handle = second.await.unwrap().handle.unwrap();
    cleanup.await.unwrap();

    assert_ne!(old_handle, next_handle);
    assert_eq!(*calls.closed.lock().unwrap(), vec![old_handle]);
    let reused = rt.execute(request(), &next_context).await.unwrap();
    assert_eq!(reused.handle.as_ref(), Some(&next_handle));
    assert_eq!(
        calls.calls.lock().unwrap().last().unwrap().1.as_ref(),
        Some(&next_handle)
    );
}

#[tokio::test]
async fn claude_snapshots_are_fresh_even_when_the_context_is_identical() {
    let (rt, calls) = in_memory_runtime("claude-code").await;
    let mut c = context("one", "audit", "a").with_isolation(SnapshotIsolation::Strict);
    let a = rt.execute(request(), &c).await.unwrap();
    let b = rt.execute(request(), &c).await.unwrap();
    assert_ne!(a.handle, b.handle);
    assert_eq!(calls.closed.lock().unwrap().len(), 1);
    rt.finish_attempt("a", AttemptCompletion::TurnCommitted("turn-1"))
        .await
        .unwrap();
    c.authority.as_mut().unwrap().parent_turn_id = Some("turn-1".into());
    c.authority.as_mut().unwrap().attempt_id = Some("b".into());
    let third = rt.execute(request(), &c).await.unwrap();
    assert_ne!(b.handle, third.handle);
    assert_eq!(calls.closed.lock().unwrap().len(), 2);
    assert!(calls.calls.lock().unwrap().iter().all(|c| c.1.is_none()));
}
#[tokio::test]
async fn commit_promotes_authority_without_carrying_another_attempts_candidate() {
    let (rt, calls) = in_memory_runtime("codex-app-server").await;
    let mut c = context("one", "audit", "a");
    let a = rt.execute(request(), &c).await.unwrap().handle;
    rt.finish_attempt("a", AttemptCompletion::TurnCommitted("turn1"))
        .await
        .unwrap();
    c.authority.as_mut().unwrap().parent_turn_id = Some("turn1".into());
    c.authority.as_mut().unwrap().attempt_id = Some("b".into());
    assert_eq!(a, rt.execute(request(), &c).await.unwrap().handle);
    rt.finish_attempt("b", AttemptCompletion::Aborted)
        .await
        .unwrap();
    assert_ne!(a, rt.execute(request(), &c).await.unwrap().handle);
    assert!(!calls.closed.lock().unwrap().is_empty());
}
#[tokio::test]
async fn parent_conflict_and_unknown_pending_attempt_force_rebuild() {
    let (rt, _) = in_memory_runtime("codex-app-server").await;
    let mut c = context("one", "audit", "a");
    let a = rt.execute(request(), &c).await.unwrap().handle;
    c.authority.as_mut().unwrap().attempt_id = Some("b".into());
    let b = rt.execute(request(), &c).await.unwrap().handle;
    assert_ne!(a, b);
    c.authority.as_mut().unwrap().parent_turn_id = Some("changed".into());
    assert_ne!(b, rt.execute(request(), &c).await.unwrap().handle);
}
#[tokio::test]
async fn writer_reuses_only_exact_history_prefix_and_preserves_native_parts() {
    for kind in ["claude-code", "codex-app-server"] {
        let (rt, _) = in_memory_runtime(kind).await;
        let mut c = context("one", "writer", "a");
        c.kind = ContextKind::History;
        c.fixed = vec![ModelContent::user_text("canon")];
        let a = rt.execute(request(), &c).await.unwrap();
        let h = a.handle.clone();
        c.history.push(HistoryEntry::new(
            "turn-1",
            vec![ModelContent::user_text(c.input.text()), a.response.unwrap()],
        ));
        c.input = "revision".into();
        let b = rt.execute(request(), &c).await.unwrap();
        assert_eq!(h, b.handle);
        assert_eq!(
            b.output.value["messages"][2]["parts"][0]["thoughtSignature"],
            "same-attempt"
        );
        c.history.clear();
        assert_ne!(h, rt.execute(request(), &c).await.unwrap().handle);
    }
}
#[tokio::test]
async fn failed_or_invalid_output_is_not_reused() {
    for text in ["fail", "bad-schema"] {
        let (rt, calls) = in_memory_runtime("codex-app-server").await;
        let mut c = context("one", "audit", "a");
        c.input = text.into();
        if text == "bad-schema" {
            let raw = rt.execute(request(), &c).await.unwrap();
            assert!(request().decode::<Value, _>(raw.output).is_err());
            rt.finish_attempt("a", AttemptCompletion::Aborted)
                .await
                .unwrap();
        } else {
            assert!(rt.execute(request(), &c).await.is_err());
        }
        c.input = "rebuild".into();
        rt.execute(request(), &c).await.unwrap();
        assert!(calls.calls.lock().unwrap().iter().all(|c| c.1.is_none()));
        assert!(!calls.closed.lock().unwrap().is_empty());
    }
}
#[tokio::test]
async fn cancelled_call_discards_durable_handle_and_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::open(dir.path().join("db")).await.unwrap();
    let (rt, calls) = runtime("codex-app-server", store.clone());
    let rt = rt.with_session(&rt.open_session("one").unwrap());
    let mut c = context("one", "audit", "a");
    c.input = "cancel".into();
    // Cancel only after the backend has persisted its handle and accepted the call.
    // A wall-clock deadline can expire during SQLite setup on a busy test runner.
    {
        let request = request();
        let execution = rt.execute(request, &c);
        tokio::pin!(execution);
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::select! {
                result = &mut execution => panic!("cancel fixture unexpectedly completed: {result:?}"),
                () = calls.entered.notified() => {}
            }
        })
        .await
        .expect("backend did not accept cancellation fixture");
    }
    c.input = "rebuild".into();
    rt.execute(request(), &c).await.unwrap();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        calls.closed_event.notified(),
    )
    .await
    .expect("cancelled handle was not closed");
    let rows = store
        .backend_conversations_for_session("one")
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, nekos_inference::ConversationState::Pending);
    assert_eq!(calls.calls.lock().unwrap()[1].1, None);
    assert!(!calls.closed.lock().unwrap().is_empty());
}
#[tokio::test]
async fn limit_rotation_rebuilds_using_only_current_selected_context() {
    let calls = Arc::new(Calls::default());
    let rt = Runtime::new(
        Arc::new(Fake {
            kind: "codex-app-server",
            calls: calls.clone(),
            delay: false,
            tokens: 1_000,
        }),
        Storage::open_in_memory().await.unwrap(),
    );
    let mut c =
        context("one", "audit", "a").with_compaction(CompactionPolicy::compact(1_024, 1).unwrap());
    c.history = vec![HistoryEntry::user_text("t1", "old-1")];
    let a = rt.execute(request(), &c).await.unwrap().handle;
    c.history
        .push(HistoryEntry::user_text("t2", "x".repeat(300)));
    c.input = "new selected window".into();
    let b = rt.execute(request(), &c).await.unwrap();
    assert_ne!(a, b.handle);
    assert_eq!(b.output.metrics.compacted, Some(true));
    assert_eq!(b.output.value["answer"], "new selected window");
    assert_eq!(b.output.value["messages"].as_array().unwrap().len(), 1);
    assert!(!calls.closed.lock().unwrap().is_empty());
}
#[tokio::test]
async fn snapshot_rotation_accounts_for_the_next_input_before_growth_is_observed() {
    // Each cold fixture call reports 1000 tokens. Next call appends a new entry ("t2") plus input;
    // estimated tokens = 1000 + (delta_bytes / 3) accounts for the next input before growth is observed.
    for (limit, input_len, should_rotate) in
        [(1_024, 71, false), (1_024, 72, true), (1_100, 300, true)]
    {
        let calls = Arc::new(Calls::default());
        let rt = Runtime::new(
            Arc::new(Fake {
                kind: "codex-app-server",
                calls: calls.clone(),
                delay: false,
                tokens: 1_000,
            }),
            Storage::open_in_memory().await.unwrap(),
        );
        let mut c = context("one", "audit", "a")
            .with_compaction(CompactionPolicy::compact(limit, 1).unwrap());
        c.history = vec![HistoryEntry::user_text("t1", "turn-1")];
        let first = rt.execute(request(), &c).await.unwrap().handle;
        c.history.push(HistoryEntry::user_text("t2", ""));
        c.input = "x".repeat(input_len).into();
        let second = rt.execute(request(), &c).await.unwrap();
        assert_eq!(first != second.handle, should_rotate);
        assert_eq!(calls.calls.lock().unwrap()[1].1.is_none(), should_rotate);
        assert_eq!(!calls.closed.lock().unwrap().is_empty(), should_rotate);
        assert_eq!(
            second.output.value["answer"].as_str(),
            Some(c.input.text().as_ref())
        );
    }
}

#[tokio::test]
async fn same_scope_serializes_and_distinct_lanes_overlap_across_managers() {
    for same in [true, false] {
        let calls = Arc::new(Calls::default());
        let backend = Arc::new(Fake {
            kind: "codex-app-server",
            calls: calls.clone(),
            delay: true,
            tokens: 100,
        });
        let dir = tempfile::tempdir().unwrap();
        let store = Storage::open(dir.path().join("db")).await.unwrap();
        let first_runtime = Runtime::new(backend.clone(), store.clone());
        let second_runtime = Runtime::new(backend, store);
        let lanes = first_runtime.open_session("one").unwrap();
        let first_runtime = first_runtime.with_session(&lanes);
        let second_runtime = second_runtime.with_session(&lanes);
        let first_context = context("one", "audit", "a");
        let second_context = context("one", if same { "audit" } else { "persona" }, "a");
        let request = request();
        let (first_runtime, second_runtime) = tokio::join!(
            first_runtime.execute(request.clone(), &first_context),
            second_runtime.execute(request, &second_context)
        );
        first_runtime.unwrap();
        second_runtime.unwrap();
        assert_eq!(
            calls.max_active.load(Ordering::SeqCst),
            if same { 1 } else { 2 }
        );
    }
}
#[tokio::test]
async fn lifecycle_isolates_different_backends_sharing_storage() {
    let dir = tempfile::tempdir().unwrap();
    let s = Storage::open(dir.path().join("db")).await.unwrap();
    let (a, _) = runtime("codex-app-server", s.clone());
    let (b, closed) = runtime("claude-code", s.clone());
    let c = context("one", "audit", "a");
    a.execute(request(), &c).await.unwrap();
    b.execute(request(), &c).await.unwrap();
    a.finish_attempt("a", AttemptCompletion::Aborted)
        .await
        .unwrap();
    assert!(closed.closed.lock().unwrap().is_empty());
    let rows = s.backend_conversations_for_session("one").await.unwrap();
    assert_eq!(
        rows.iter()
            .find(|r| r.backend == "claude-code")
            .unwrap()
            .state,
        nekos_inference::ConversationState::Pending
    );
}
#[test]
fn http_snapshot_keeps_cache_boundaries_and_selected_window() {
    let mut c = context("one", "audit", "a");
    c.fixed = vec![ModelContent::user_text("canon")];
    c.history = vec![HistoryEntry::user_text("t1", "selected turns only")];
    c.input = nekos_inference::types::CallInput::Parts(vec![
        nekos_inference::types::InputPart::cached("candidate"),
        nekos_inference::types::InputPart::text("question"),
    ]);
    let input = c.http_input();
    let nekos_inference::types::CallInput::Parts(parts) = input.as_ref() else {
        panic!()
    };
    assert_eq!(
        parts.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        vec!["canon", "selected turns only", "candidate", "question"]
    );
    assert!(parts[..3].iter().all(|p| p.cache_boundary));
    assert!(!parts[3].cache_boundary);
}
#[tokio::test]
async fn session_policy_derives_rotation_limits_from_explicit_context_policy_and_rejects_invalid_compaction()
 {
    let limit = nekos_inference::ContextLimitPolicy::new(450_000, 0.80, 0.90).unwrap();
    let p = SessionPolicy::new(limit);
    assert_eq!(p.context_limit.error_tokens(), 405_000);

    assert!(CompactionPolicy::compact(1_024, 1).is_ok());
    assert!(CompactionPolicy::compact(1_023, 1).is_err());
    assert!(CompactionPolicy::compact(4_096, 0).is_err());
    assert!(CompactionPolicy::compact(4_096, 1_001).is_err());
}

#[derive(Default)]
struct CacheBackend {
    pause_first: bool,
    creating: tokio::sync::Notify,
    release: tokio::sync::Notify,
    prefixes: Mutex<std::collections::HashMap<String, Vec<ModelContent>>>,
    created: AtomicUsize,
    fail: bool,
}
impl ImmutablePrefixCacheTransport for CacheBackend {
    fn create_cache<'a>(
        &'a self,
        _i: &'a str,
        m: &'a [&'a ModelContent],
        _name: &'a str,
        _ttl: u64,
    ) -> BackendFuture<'a, nekos_inference::types::CacheOutput> {
        Box::pin(async move {
            if self.fail {
                return Err(InferenceError::Api {
                    status: 400,
                    message: "cache unavailable".into(),
                    retry_after: None,
                });
            }
            let n = self.created.fetch_add(1, Ordering::SeqCst);
            if self.pause_first && n == 0 {
                self.creating.notify_one();
                self.release.notified().await;
            }
            let name = format!("prefix-{n}");
            self.prefixes.lock().unwrap().insert(
                name.clone(),
                m.iter().map(|message| (*message).clone()).collect(),
            );
            Ok(nekos_inference::types::CacheOutput {
                name,
                expires_at: (time::OffsetDateTime::now_utc() + time::Duration::hours(1))
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap(),
                cached_tokens: 100,
            })
        })
    }
    fn renew_cache<'a>(
        &'a self,
        _n: &'a str,
        _ttl: u64,
    ) -> BackendFuture<'a, nekos_inference::types::CacheOutput> {
        Box::pin(async {
            Err(InferenceError::InvalidModelOutput(
                "unexpected renewal".into(),
            ))
        })
    }
    fn count_tokens<'a>(&'a self, _m: &'a [&'a ModelContent]) -> BackendFuture<'a, u64> {
        Box::pin(async { Ok(10) })
    }
    fn generate_with_delivery<'a>(
        &'a self,
        _r: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        c: &'a LogicalContext,
        delivery: &'a nekos_inference::Delivery<'a>,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            let delivered = match delivery {
                nekos_inference::Delivery::Inline { messages } => {
                    messages.iter().map(|message| (*message).clone()).collect()
                }
                nekos_inference::Delivery::Cached { name, tail } => {
                    let mut messages = self.prefixes.lock().unwrap()[name].clone();
                    messages.extend(tail.iter().map(|message| (*message).clone()));
                    messages
                }
            };
            assert_eq!(
                serde_json::to_value(&delivered)?,
                serde_json::to_value(c.messages())?
            );
            Ok(BackendResponse {
                physical_input_tokens: None,
                output: ModelOutput {
                    value: json!({"answer":c.input.text(),"messages":delivered}),
                    usage: Usage::ZERO,
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                },
                response: None,
                handle: None,
            })
        })
    }
}
impl Backend for CacheBackend {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::ImmutableHandle(self))
    }
    fn name(&self) -> &'static str {
        "gemini"
    }
    fn model(&self) -> &'static str {
        "fixture"
    }
    fn identity(&self) -> String {
        "cache-fixture".into()
    }
    fn policy(&self) -> SessionPolicy {
        SessionPolicy::new(nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap())
    }
}
#[tokio::test]
async fn explicit_cache_and_inline_fallback_deliver_identical_complete_histories() {
    for fail in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let backend = Arc::new(CacheBackend {
            fail,
            ..Default::default()
        });
        let rt = Runtime::new(
            backend.clone(),
            Storage::open(dir.path().join("db")).await.unwrap(),
        );
        let mut c = context("one", "writer", "a");
        c.kind = ContextKind::History;
        c.fixed = vec![ModelContent::user_text("CANON")];
        c.history = vec![HistoryEntry::new(
            "t1",
            vec![
                ModelContent::user_text("COMMITTED"),
                ModelContent::model_text("original"),
            ],
        )];
        rt.execute(request(), &c).await.unwrap();
        c.history.push(HistoryEntry::new(
            "t2",
            vec![
                ModelContent::user_text("draft"),
                ModelContent {
                    role: "model".into(),
                    parts: vec![json!({"text":"candidate","thoughtSignature":"native-signature"})],
                },
            ],
        ));
        let out = rt.execute(request(), &c).await.unwrap();
        assert_eq!(
            out.output.value["messages"][4]["parts"][0]["thoughtSignature"],
            "native-signature"
        );
        assert_eq!(backend.created.load(Ordering::SeqCst), usize::from(!fail));
        c.authority.as_mut().unwrap().session_id = "fork".into();
        rt.execute(request(), &c).await.unwrap();
        assert_eq!(
            backend.created.load(Ordering::SeqCst),
            if fail { 0 } else { 2 }
        );
    }
}
#[tokio::test]
async fn concurrent_schemas_share_one_remote_prefix_creation() {
    let backend = Arc::new(CacheBackend {
        pause_first: true,
        ..Default::default()
    });
    let rt = Runtime::new(backend.clone(), Storage::open_in_memory().await.unwrap());
    let rt = rt.with_session(&rt.open_session("cache-race").unwrap());
    let mut ctx = context("cache-race", "writer", "a");
    ctx.kind = ContextKind::History;
    ctx.fixed.push(ModelContent::user_text("fixed"));
    let mut other = request();
    other.schema["description"] = json!("another output contract");
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut first = Box::pin(rt.execute(request(), &ctx));
        tokio::select! {
            result = &mut first => panic!("unexpected {result:?}"),
            () = backend.creating.notified() => {}
        }
        let mut second = Box::pin(rt.execute(other, &ctx));
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(100), &mut second)
                .await
                .is_err()
        );
        backend.release.notify_one();
        let (a, b) = tokio::join!(first, second);
        a.unwrap();
        b.unwrap();
        assert_eq!(backend.created.load(Ordering::SeqCst), 1);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn explicit_cache_rebuilds_on_incompatible_history_in_the_same_session() {
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(CacheBackend::default());
    let rt = Runtime::new(
        backend.clone(),
        Storage::open(dir.path().join("db")).await.unwrap(),
    );
    let mut c = context("one", "writer", "a");
    c.kind = ContextKind::History;
    c.fixed = vec![ModelContent::user_text("CANON")];
    c.history = vec![HistoryEntry::user_text("t1", "old branch")];
    rt.execute(request(), &c).await.unwrap();
    c.history = vec![HistoryEntry::user_text("t1", "revised branch")];
    rt.execute(request(), &c).await.unwrap();
    assert_eq!(backend.created.load(Ordering::SeqCst), 2);
}

#[test]
fn logical_context_projection_preserves_fixed_entries_and_rebinds_only_dynamic_input() {
    let authority = Authority {
        session_id: "01960000-0000-7000-8000-000000000301".into(),
        lane: "planning:persona".into(),
        context_revision: 4,
        parent_turn_id: Some("01960000-0000-7000-8000-000000000302".into()),
        attempt_id: Some("01960000-0000-7000-8000-000000000303".into()),
        request_id: "01960000-0000-7000-8000-000000000304".into(),
        committed_turn_ids: vec![
            "01960000-0000-7000-8000-000000000305".into(),
            "01960000-0000-7000-8000-000000000306".into(),
        ],
    };
    let expected_fixed = "## 主控人物\n\n主角\n\n## 场景前情\n\n第一段背景。\n\n她说：\"欢迎来到蛋糕店。\"\n\n## 已提交对话记录\n";
    let turn_1 = "\n### Turn 1 | 时间：2026-01-01T00:00:00Z\n\n用户：\n推开门\n\"早安\"\n\n场景：\n风铃轻轻响起。\n\n巧克力笑着挥手：\"欢迎光临！\"\n";
    let turn_2 = "\n### Turn 2 | 时间：2026-01-01T00:05:00Z\n\n用户：\n点一杯拿铁\n\n场景：\n香草端来热拿铁。\n杯口冒着白气。\n";
    let dynamic_payload = json!({"drama": {"active": "now"}, "current_input": "继续聊天"});
    let mut ctx = LogicalContext::snapshot(dynamic_payload.to_string().into(), Some(authority));
    ctx.fixed = vec![ModelContent::user_text(expected_fixed)];
    ctx.history = vec![
        HistoryEntry::user_text("01960000-0000-7000-8000-000000000305", turn_1),
        HistoryEntry::user_text("01960000-0000-7000-8000-000000000306", turn_2),
    ];

    let expected_history = format!("{turn_1}\n\n{turn_2}");
    let cold_full = ctx.wire_input_for_session(true, false);
    assert_eq!(
        cold_full,
        format!("{expected_fixed}\n\n{expected_history}\n\n{}", ctx.input.text())
    );
    assert!(!cold_full.contains("\\n"));
    let cold_without_fixed = ctx.wire_input_for_session(false, false);
    assert_eq!(
        cold_without_fixed,
        format!("{expected_history}\n\n{}", ctx.input.text())
    );
    let expected_anchor = "[NEKOS_REQUEST rev=4 turns=2]\nKeep the cumulative committed history entries from earlier turns plus the newly appended entries above; ignore earlier request payloads and earlier replies in this thread.\n";
    let reused_without_fixed = ctx.wire_input_for_session(false, true);
    assert_eq!(
        reused_without_fixed,
        format!(
            "{expected_history}\n\n{expected_anchor}{}",
            ctx.input.text()
        )
    );

    let mut repaired = dynamic_payload;
    repaired["protocol_correction"] = json!({"error": "schema repair"});
    let old_fingerprint = ctx.fingerprint();
    ctx.bind_input(&repaired.to_string().into()).unwrap();
    assert_ne!(old_fingerprint, ctx.fingerprint());
    assert_eq!(
        ctx.fixed[0].parts[0]["text"].as_str().unwrap(),
        expected_fixed
    );
    assert!(ctx.input.text().contains("protocol_correction"));
    assert!(
        ctx.wire_input_for_session(false, true)
            .ends_with(&ctx.input.text().into_owned())
    );

    // JsonProjection binding validates pinned fields and strips them from dynamic input.
    let mut projected = LogicalContext::snapshot("{}".into(), None);
    projected.input_binding = nekos_inference::InputBinding::JsonProjection(vec![(
        vec!["drama".into(), "catalog".into()],
        json!([{"id": "a"}]),
    )]);
    let mut full = json!({"drama": {"catalog": [{"id": "a"}], "active": "now"}, "current_input": "next"});
    projected.bind_input(&full.to_string().into()).unwrap();
    assert!(!projected.input.text().contains("catalog"));
    full["drama"]["catalog"] = json!([]);
    assert!(projected.bind_input(&full.to_string().into()).is_err());
}
#[test]
fn snapshot_native_fields_are_preserved_instead_of_flattened_to_text() {
    let mut c = context("one", "audit", "a");
    c.history = vec![HistoryEntry::new(
        "t1",
        vec![ModelContent {
            role: "model".into(),
            parts: vec![
                json!({"text":"candidate","thoughtSignature":"opaque","custom_provider_field":{"x":1}}),
            ],
        }],
    )];
    assert!(c.uses_native_messages());
    assert_eq!(c.http_input().text(), c.input.text());
    assert_eq!(c.messages()[0].parts[0]["thoughtSignature"], "opaque");
}
#[tokio::test]
async fn attempt_cancellation_discards_completed_sibling_lanes() {
    let dir = tempfile::tempdir().unwrap();
    let s = Storage::open(dir.path().join("db")).await.unwrap();
    let (rt, calls) = runtime("codex-app-server", s.clone());
    rt.execute(request(), &context("one", "persona", "a"))
        .await
        .unwrap();
    rt.execute(request(), &context("one", "events", "a"))
        .await
        .unwrap();
    drop(nekos_inference::SessionReuseCleanupGuard::new(
        vec![rt],
        "a".into(),
        &nekos_inference::SessionLanes::new(s.own_session("one").unwrap()).unwrap(),
    ));
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            if s.backend_conversations_for_session("one")
                .await
                .unwrap()
                .iter()
                .all(|r| r.state == nekos_inference::ConversationState::Stale)
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(calls.closed.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn same_backend_executors_close_only_handles_they_own() {
    let dir = tempfile::tempdir().unwrap();
    let s = Storage::open(dir.path().join("db")).await.unwrap();
    let (a, ac) = runtime("codex-app-server", s.clone());
    let (b, bc) = runtime("codex-app-server", s.clone());
    a.execute(request(), &context("one", "persona", "a"))
        .await
        .unwrap();
    b.execute(request(), &context("one", "audit", "a"))
        .await
        .unwrap();
    a.finish_attempt("a", AttemptCompletion::Aborted)
        .await
        .unwrap();
    assert_eq!(ac.closed.lock().unwrap().len(), 1);
    assert!(bc.closed.lock().unwrap().is_empty());
    let rows = s.backend_conversations_for_session("one").await.unwrap();
    assert_eq!(
        rows.iter()
            .find(|r| r.authority.lane == "audit")
            .unwrap()
            .state,
        nekos_inference::ConversationState::Pending
    );
    b.finish_attempt("a", AttemptCompletion::Aborted)
        .await
        .unwrap();
    assert_eq!(bc.closed.lock().unwrap().len(), 1);
    assert!(
        s.backend_conversations_for_session("one")
            .await
            .unwrap()
            .iter()
            .all(|r| r.state == nekos_inference::ConversationState::Stale)
    );
}

#[test]
fn borrowed_logical_delivery_preserves_message_identity_and_wire_shape() {
    use nekos_inference::Delivery;
    let mut c = context("one", "audit", "a");
    c.fixed = vec![ModelContent::user_text("canon")];
    c.history = vec![HistoryEntry::new(
        "t1",
        vec![ModelContent {
            role: "model".into(),
            parts: vec![json!({"text":"history","thoughtSignature":"opaque","provider":{"x":1}})],
        }],
    )];
    let owned: Vec<_> = c
        .fixed
        .iter()
        .chain(c.history.iter().flat_map(|e| e.messages.iter()))
        .cloned()
        .collect();
    let messages = c.messages();
    let delivery = Delivery::Inline {
        messages: &messages,
    };
    let delivered = delivery.inline_messages().unwrap();
    assert!(std::ptr::eq(delivered[0], std::ptr::from_ref(&c.fixed[0])));
    assert!(std::ptr::eq(
        delivered[1],
        std::ptr::from_ref(&c.history[0].messages[0])
    ));
    assert_eq!(
        serde_json::to_value(delivered).unwrap(),
        serde_json::to_value(&owned).unwrap()
    );
    assert_eq!(
        nekos_inference::types::configuration_fingerprint(&json!(delivered)),
        nekos_inference::types::configuration_fingerprint(&json!(owned)),
    );
    let tail = Delivery::Cached {
        name: "cache".into(),
        tail: &messages[1..],
    };
    let Delivery::Cached { tail, .. } = tail else {
        unreachable!()
    };
    assert!(std::ptr::eq(
        tail[0],
        std::ptr::from_ref(&c.history[0].messages[0])
    ));
    assert_eq!(tail[0].parts[0]["provider"]["x"], 1);
}

#[test]
fn http_input_borrows_unmodified_inputs() {
    use std::borrow::Cow;
    let mut c = context("one", "audit", "a");
    let Cow::Borrowed(input) = c.http_input() else {
        panic!("empty context should borrow")
    };
    assert!(std::ptr::eq(input, std::ptr::from_ref(&c.input)));
    c.history.push(HistoryEntry::new(
        "t1",
        vec![ModelContent::model_text("native history")],
    ));
    let Cow::Borrowed(input) = c.http_input() else {
        panic!("native delivery should borrow")
    };
    assert!(std::ptr::eq(input, std::ptr::from_ref(&c.input)));
    c.history = vec![HistoryEntry::user_text("t1", "flattened history")];
    assert!(matches!(c.http_input(), Cow::Owned(_)));
}

#[test]
fn model_content_text_keeps_owned_string_allocation() {
    let text = String::from("owned model text");
    let pointer = text.as_ptr();
    let content = ModelContent::user_text(text);
    assert_eq!(content.parts[0]["text"].as_str().unwrap().as_ptr(), pointer);
}

#[tokio::test]
async fn attempt_finish_commits_or_discards_sessions_before_returning() {
    for completion in [
        AttemptCompletion::TurnCommitted("turn-one"),
        AttemptCompletion::Aborted,
    ] {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(dir.path().join("db")).await.unwrap();
        let (runtime, calls) = runtime("codex-app-server", storage.clone());
        runtime
            .execute(request(), &context("one", "persona", "a"))
            .await
            .unwrap();
        nekos_inference::SessionReuseCleanupGuard::new(
            vec![runtime],
            "a".into(),
            &nekos_inference::SessionLanes::new(storage.own_session("one").unwrap()).unwrap(),
        )
        .finish(completion)
        .await;
        let records = storage
            .backend_conversations_for_session("one")
            .await
            .unwrap();
        assert_eq!(records.len(), 1);
        let record = &records[0];
        if let AttemptCompletion::TurnCommitted(turn) = completion {
            assert_eq!(record.state, nekos_inference::ConversationState::Clean);
            assert_eq!(record.authority.parent_turn_id.as_deref(), Some(turn));
            assert_eq!(record.authority.attempt_id, None);
            assert!(calls.closed.lock().unwrap().is_empty());
        } else {
            assert_eq!(record.state, nekos_inference::ConversationState::Stale);
            assert_eq!(calls.closed.lock().unwrap().len(), 1);
            // A disarmed guard must not schedule a second close after returning.
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(50), async {
                    loop {
                        if calls.closed.lock().unwrap().len() > 1 {
                            break;
                        }
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .is_err()
            );
        }
    }
}

#[tokio::test]
async fn read_only_completed_keeps_snapshot_conversation_clean_and_reusable() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("db")).await.unwrap();
    let (runtime, calls) = runtime("codex-app-server", storage.clone());

    let mut first_ctx = context("one", "options", "opt-1");
    first_ctx.authority.as_mut().unwrap().parent_turn_id = Some("turn-1".into());
    let first_handle = runtime.execute(request(), &first_ctx).await.unwrap().handle;
    nekos_inference::SessionReuseCleanupGuard::new(
        vec![runtime.clone()],
        "opt-1".into(),
        &nekos_inference::SessionLanes::new(storage.own_session("one").unwrap()).unwrap(),
    )
    .finish(AttemptCompletion::ReadOnlyCompleted)
    .await;

    let records = storage
        .backend_conversations_for_session("one")
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].state, nekos_inference::ConversationState::Clean);
    assert_eq!(
        records[0].authority.parent_turn_id.as_deref(),
        Some("turn-1")
    );
    assert_eq!(records[0].authority.attempt_id, None);
    assert!(calls.closed.lock().unwrap().is_empty());

    let mut second_ctx = context("one", "options", "opt-2");
    second_ctx.authority.as_mut().unwrap().parent_turn_id = Some("turn-1".into());
    let second_handle = runtime
        .execute(request(), &second_ctx)
        .await
        .unwrap()
        .handle;
    assert_eq!(first_handle, second_handle);

    nekos_inference::SessionReuseCleanupGuard::new(
        vec![runtime.clone()],
        "opt-2".into(),
        &nekos_inference::SessionLanes::new(storage.own_session("one").unwrap()).unwrap(),
    )
    .finish(AttemptCompletion::Aborted)
    .await;
    let after_abort = storage
        .backend_conversations_for_session("one")
        .await
        .unwrap();
    assert_eq!(
        after_abort[0].state,
        nekos_inference::ConversationState::Stale
    );
    assert_eq!(calls.closed.lock().unwrap().len(), 1);

    let mut third_ctx = context("one", "options", "opt-3");
    third_ctx.authority.as_mut().unwrap().parent_turn_id = Some("turn-1".into());
    let third_handle = runtime.execute(request(), &third_ctx).await.unwrap().handle;
    assert_ne!(second_handle, third_handle);
}

#[tokio::test]
async fn cancelling_attempt_finish_keeps_cleanup_armed() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("db")).await.unwrap();
    let (runtime, calls) = runtime("codex-app-server", storage.clone());
    runtime
        .execute(request(), &context("one", "persona", "a"))
        .await
        .unwrap();
    calls.block_next_close.store(true, Ordering::SeqCst);
    let guard = nekos_inference::SessionReuseCleanupGuard::new(
        vec![runtime],
        "a".into(),
        &nekos_inference::SessionLanes::new(storage.own_session("one").unwrap()).unwrap(),
    );
    let task = tokio::spawn(guard.finish(AttemptCompletion::Aborted));
    tokio::time::timeout(
        std::time::Duration::from_secs(1),
        calls.close_started.notified(),
    )
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        loop {
            let records = storage
                .backend_conversations_for_session("one")
                .await
                .unwrap();
            if records[0].state == nekos_inference::ConversationState::Stale {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(calls.closed.lock().unwrap().len(), 1);
}

#[derive(Default)]
struct ForkBackend {
    reject_first_base: AtomicBool,
    fork_uncertain: AtomicBool,
    invalid: AtomicBool,
    block_fork: AtomicBool,
    fork_entered: tokio::sync::Notify,
    release_fork: tokio::sync::Notify,
    block_generate: AtomicBool,
    generating: tokio::sync::Notify,
    release_generate: tokio::sync::Notify,
    block_sync: AtomicBool,
    syncing: tokio::sync::Notify,
    before_init: AtomicBool,
    starting: tokio::sync::Notify,
    allow_init: tokio::sync::Notify,
    closed: Mutex<Vec<String>>,
    archived: tokio::sync::Notify,
    syncs: Mutex<Vec<(Option<String>, String, String)>>,
    forks: Mutex<Vec<(String, String)>>,
    next_base: AtomicUsize,
    sync_tokens: std::sync::atomic::AtomicU64,
}
impl IncrementalForkTransport for ForkBackend {
    fn sync_base_thread<'a>(
        &'a self,
        request: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        handle: Option<&'a str>,
        delta_text: &'a str,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, ModelOutput<Value, String>> {
        let schema_key = request.request().schema.to_string();
        Box::pin(async move {
            let id = if let Some(existing) = handle {
                existing.to_owned()
            } else {
                let n = self.next_base.fetch_add(1, Ordering::SeqCst) + 1;
                let id = format!("base-{n}");
                if self.before_init.swap(false, Ordering::SeqCst) {
                    self.starting.notify_one();
                    self.allow_init.notified().await;
                }
                events.initialized(&id).await?;
                id
            };
            self.syncs.lock().unwrap().push((
                handle.map(str::to_owned),
                delta_text.to_owned(),
                schema_key,
            ));
            if self.block_sync.swap(false, Ordering::SeqCst) {
                self.syncing.notify_one();
                std::future::pending::<()>().await;
            }
            let tokens = match self.sync_tokens.load(Ordering::SeqCst) {
                0 => 10,
                n => n,
            };
            Ok(ModelOutput {
                value: json!({}),
                usage: Usage {
                    input_tokens: tokens,
                    total_tokens: tokens,
                    ..Usage::ZERO
                },
                metrics: ModelMetrics {
                    physical_input_tokens: Some(tokens),
                    ..ModelMetrics::default()
                },
                input: Some(delta_text.into()),
                context: id,
            })
        })
    }
    fn create_ephemeral_fork<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        base_handle: &'a str,
    ) -> BackendFuture<'a, String> {
        Box::pin(async move {
            if self.block_fork.swap(false, Ordering::SeqCst) {
                self.fork_entered.notify_one();
                self.release_fork.notified().await;
            }
            if self.reject_first_base.load(Ordering::SeqCst) && base_handle == "base-1" {
                return Err(InferenceError::CodexThreadMissing(base_handle.to_owned()));
            }
            if self.fork_uncertain.swap(false, Ordering::SeqCst) {
                return Err(InferenceError::RequestTimeout("missing reply".into()));
            }
            Ok(base_handle.to_owned())
        })
    }
    fn generate_ephemeral_fork<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        base_handle: &'a str,
        tail_input: &'a str,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            if self.block_generate.swap(false, Ordering::SeqCst) {
                self.generating.notify_one();
                self.release_generate.notified().await;
            }
            self.forks
                .lock()
                .unwrap()
                .push((base_handle.to_owned(), tail_input.to_owned()));
            Ok(BackendResponse {
                physical_input_tokens: None,
                output: ModelOutput {
                    value: json!({"answer": "ok", "messages": []}),
                    usage: Usage::ZERO,
                    metrics: ModelMetrics {
                        session_reused: Some(true),
                        ..ModelMetrics::default()
                    },
                    input: None,
                    context: (),
                },
                response: None,
                handle: None,
            })
        })
    }
    fn generate_linear<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a LogicalContext,
        _: Option<&'a str>,
        _: &'a [HistoryEntry],
        _: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async { unreachable!("ephemeral fork path should bypass generate_linear") })
    }
}
impl Backend for ForkBackend {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(self))
    }
    fn name(&self) -> &'static str {
        "codex-app-server"
    }
    fn missing_session(&self, error: &InferenceError) -> bool {
        matches!(error, InferenceError::CodexThreadMissing(_))
    }
    fn model(&self) -> &'static str {
        "gpt-6.1-sol"
    }
    fn identity(&self) -> String {
        "fork-fixture".into()
    }
    fn policy(&self) -> SessionPolicy {
        SessionPolicy::new(nekos_inference::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap())
    }
    fn check_configuration(&self) -> nekos_inference::Result<()> {
        if self.invalid.load(Ordering::SeqCst) {
            return Err(InferenceError::InvalidConfiguration("rotated".into()));
        }
        Ok(())
    }
    fn close<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async move {
            self.closed.lock().unwrap().push(handle.to_owned());
            self.archived.notify_one();
            Ok(())
        })
    }
}

#[derive(Default)]
struct SyncUsage(Mutex<Vec<Usage>>);

impl nekos_inference::PrewarmRecorder for SyncUsage {
    fn record<'a>(
        &'a self,
        kind: nekos_inference::PrewarmKind,
        _: &'a nekos_inference::BackendConversation,
        result: nekos_inference::PrewarmResult<'a>,
    ) -> BackendFuture<'a, ()> {
        Box::pin(async move {
            let output = match result {
                Ok(output) => output,
                Err(ctx) => {
                    if let Some(s) = &ctx.stage_record {
                        self.0.lock().unwrap().push(s.usage.clone());
                    }
                    return Ok(());
                }
            };
            if kind == nekos_inference::PrewarmKind::History {
                assert!(
                    output
                        .input
                        .as_deref()
                        .is_some_and(|s| s.contains("已提交历史记录"))
                );
            }
            self.0.lock().unwrap().push(output.usage.clone());
            Ok(())
        })
    }
}

#[tokio::test]
async fn review_base_reuses_the_opening_thread_as_committed_history_grows() {
    use nekos::components::context::{HistoryPolicy, StoryContext, TranscriptTurn, TurnContext};
    use nekos_contracts::persistence::ArchivedTurn;

    for policy in [
        HistoryPolicy::Full,
        HistoryPolicy::Compact {
            compaction_limit: 1_024,
            retain_turns: 2,
        },
    ] {
        let backend = Arc::new(ForkBackend::default());
        let store = Storage::open_in_memory().await.unwrap();
        let session = store
            .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
            .await
            .unwrap();
        let mut narrative_ctx = StoryContext {
            session,
            current_time: "2026-01-01T00:00:00Z".into(),
            scene_context: "opening".into(),
            transcript: vec![],
        };
        let rt = Runtime::new(backend.clone(), store);
        for turn in 0..=3 {
            if turn > 0 {
                let id = format!("turn-{turn}");
                narrative_ctx.transcript.push(TranscriptTurn {
                    turn: ArchivedTurn {
                        id: id.clone(),
                        session_id: narrative_ctx.session.id.clone(),
                        parent_turn_id: narrative_ctx.session.last_turn_id.replace(id),
                        request_id: format!("req-{turn}"),
                        turn_sequence: turn,
                        user_input: format!("INPUT_{turn}"),
                        end_time: narrative_ctx.current_time.clone(),
                    },
                    narrative: format!("STORY_{turn}"),
                });
            }
            if turn == 2 {
                // Report >= compaction_limit on turn 2 so turn 3 triggers compaction under Compact policy.
                backend.sync_tokens.store(1_050, Ordering::SeqCst);
            }
            let ctx = TurnContext::new(&narrative_ctx, "tail", "req", "attempt")
                .snapshot_with_prefix_scope(
                    "review",
                    policy,
                    PrefixScope::Shared("scope".into()),
                    SnapshotIsolation::Strict,
                    None,
                    "tail".into(),
                );
            rt.execute(request(), &ctx).await.unwrap();
        }
        let syncs = backend.syncs.lock().unwrap();
        assert_eq!(syncs.len(), 4);
        assert!(syncs[0].0.is_none());
        assert_eq!(syncs[1].0.as_deref(), Some("base-1"));
        assert_eq!(syncs[2].0.as_deref(), Some("base-1"));
        assert!(syncs[2].1.contains("STORY_2") && !syncs[2].1.contains("STORY_1"));
        match policy {
            HistoryPolicy::Full => assert_eq!(syncs[3].0.as_deref(), Some("base-1")),
            HistoryPolicy::Compact { .. } => {
                assert!(syncs[3].0.is_none());
                assert!(syncs[3].1.contains("STORY_2") && syncs[3].1.contains("STORY_3"));
                assert!(!syncs[3].1.contains("STORY_1"));
            }
        }
    }
}

#[tokio::test]
async fn ephemeral_fork_shares_base_thread_by_instructions_and_schema_and_syncs_incrementally() {
    let backend = Arc::new(ForkBackend::default());
    let storage = Storage::open_in_memory().await.unwrap();
    // Separate Runtime instances mirror distinct review clients (each with its own owner_id).
    let rt_prov = Runtime::new(backend.clone(), storage.clone());
    let rt_intr = Runtime::new(backend.clone(), storage.clone());
    let rt_cont = Runtime::new(backend.clone(), storage.clone());
    let rt_verify = Runtime::new(backend.clone(), storage);

    let usage = Arc::new(SyncUsage::default());
    for runtime in [&rt_prov, &rt_intr, &rt_cont, &rt_verify] {
        runtime.register_prewarm_recorder(usage.clone());
    }

    let mut c1 = context("sess-1", "audit:provenance_authority", "att-1")
        .with_prefix_scope(PrefixScope::Shared("review_full".into()));
    c1.fixed = vec![ModelContent::user_text("SCENE_PREFIX")];
    c1.history = vec![HistoryEntry::user_text("t1", "TURN_1")];
    c1.input = "TAIL_PROV".into();

    let mut c2 = context("sess-1", "audit:interaction_continuity", "att-1")
        .with_prefix_scope(PrefixScope::Shared("review_full".into()));
    c2.fixed = vec![ModelContent::user_text("SCENE_PREFIX")];
    c2.history = vec![HistoryEntry::user_text("t1", "TURN_1")];
    c2.input = "TAIL_INTR".into();

    let req_audit = request();
    let mut req_continuity = request();
    req_continuity.schema = json!({"type":"object","properties":{"answer":{"type":"string"},"elapsed_minutes":{"type":"integer"}},"required":["answer","elapsed_minutes"],"additionalProperties":false});

    // 1. First AuditWire client creates base-1; second distinct AuditWire client reuses base-1 with ZERO extra sync.
    rt_prov.execute(req_audit.clone(), &c1).await.unwrap();
    rt_intr.execute(req_audit.clone(), &c2).await.unwrap();
    assert_eq!(backend.syncs.lock().unwrap().len(), 1);

    // 2. Different outputSchema (ContinuityAuditWire) gets its own base-2 without colliding with base-1.
    let mut c3 = context("sess-1", "audit:continuity_reality", "att-1")
        .with_prefix_scope(PrefixScope::Shared("review_full".into()));
    c3.fixed = vec![ModelContent::user_text("SCENE_PREFIX")];
    c3.history = vec![HistoryEntry::user_text("t1", "TURN_1")];
    c3.input = "TAIL_CONT".into();
    rt_cont.execute(req_continuity, &c3).await.unwrap();
    assert_eq!(backend.syncs.lock().unwrap().len(), 2);

    // 3. Advancing history by +1 turn via a third AuditWire client incrementally syncs ONLY TURN_2 onto base-1,
    //    and a subsequent client on the same history reuses base-1 with ZERO extra sync.
    c1.history.push(HistoryEntry::user_text("t2", "TURN_2"));
    c1.input = "TAIL_VERIFY_T2".into();
    rt_verify.execute(req_audit.clone(), &c1).await.unwrap();
    c2.history.push(HistoryEntry::user_text("t2", "TURN_2"));
    c2.input = "TAIL_INTR_T2".into();
    rt_intr.execute(req_audit, &c2).await.unwrap();
    let syncs = backend.syncs.lock().unwrap();
    assert_eq!(
        usage.0.lock().unwrap().iter().sum::<Usage>().total_tokens,
        30
    );
    assert_eq!(syncs.len(), 3);
    assert_eq!(syncs[2].0.as_deref(), Some("base-1"));
    assert!(syncs[2].1.contains("TURN_2"));
    assert!(!syncs[2].1.contains("TURN_1"));

    let forks = backend.forks.lock().unwrap();
    assert_eq!(forks.len(), 5);
    assert_eq!(forks[0], ("base-1".into(), "TAIL_PROV".into()));
    assert_eq!(forks[1], ("base-1".into(), "TAIL_INTR".into()));
    assert_eq!(forks[2], ("base-2".into(), "TAIL_CONT".into()));
    assert_eq!(forks[3], ("base-1".into(), "TAIL_VERIFY_T2".into()));
    assert_eq!(forks[4], ("base-1".into(), "TAIL_INTR_T2".into()));
}

#[tokio::test]
async fn prewarm_prefix_advances_shared_base_thread_for_zero_sync_forks() {
    struct PrewarmForkBackend {
        syncs: Mutex<Vec<(Option<String>, String)>>,
        forks: Mutex<Vec<(String, String)>>,
        next_base: AtomicUsize,
    }
    impl IncrementalForkTransport for PrewarmForkBackend {
        fn sync_base_thread<'a>(
            &'a self,
            _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
            handle: Option<&'a str>,
            delta_text: &'a str,
            events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, ModelOutput<Value, String>> {
            Box::pin(async move {
                let id = if let Some(existing) = handle {
                    existing.to_owned()
                } else {
                    let n = self.next_base.fetch_add(1, Ordering::SeqCst) + 1;
                    let id = format!("base-{n}");
                    events.initialized(&id).await?;
                    id
                };
                self.syncs
                    .lock()
                    .unwrap()
                    .push((handle.map(str::to_owned), delta_text.to_owned()));
                Ok(ModelOutput {
                    value: json!({}),
                    usage: Usage {
                        input_tokens: 10,
                        total_tokens: 10,
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics::default(),
                    input: Some(delta_text.into()),
                    context: id,
                })
            })
        }
        fn create_ephemeral_fork<'a>(
            &'a self,
            _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
            base_handle: &'a str,
        ) -> BackendFuture<'a, String> {
            Box::pin(async move { Ok(base_handle.to_owned()) })
        }
        fn generate_ephemeral_fork<'a>(
            &'a self,
            _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
            base_handle: &'a str,
            tail_input: &'a str,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                self.forks
                    .lock()
                    .unwrap()
                    .push((base_handle.to_owned(), tail_input.to_owned()));
                Ok(BackendResponse {
                    physical_input_tokens: None,
                    output: ModelOutput {
                        value: json!({"answer": "ok", "messages": []}),
                        usage: Usage::ZERO,
                        metrics: ModelMetrics {
                            session_reused: Some(true),
                            ..ModelMetrics::default()
                        },
                        input: None,
                        context: (),
                    },
                    response: None,
                    handle: None,
                })
            })
        }
        fn generate_linear<'a>(
            &'a self,
            _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
            _: &'a LogicalContext,
            _: Option<&'a str>,
            _: &'a [HistoryEntry],
            _: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async { unreachable!("ephemeral fork path should bypass generate_linear") })
        }
    }
    impl Backend for PrewarmForkBackend {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(self))
        }
        fn name(&self) -> &'static str {
            "codex-app-server"
        }
        fn model(&self) -> &'static str {
            "gpt-6.1-sol"
        }
        fn identity(&self) -> String {
            "prewarm-fork-fixture".into()
        }
        fn policy(&self) -> SessionPolicy {
            SessionPolicy::new(nekos_inference::ContextLimitPolicy::new(450_000, 0.8, 0.9).unwrap())
        }
    }

    let backend = Arc::new(PrewarmForkBackend {
        syncs: Mutex::default(),
        forks: Mutex::default(),
        next_base: AtomicUsize::new(0),
    });
    let storage = Storage::open_in_memory().await.unwrap();
    let session = storage
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let cancelled = tokio_util::sync::CancellationToken::new();
    let rt_prewarm = Runtime::new(backend.clone(), storage.clone());
    let rt_audit = Runtime::new(backend.clone(), storage);

    let usage = Arc::new(SyncUsage::default());
    rt_prewarm.register_prewarm_recorder(usage.clone());
    rt_audit.register_prewarm_recorder(usage.clone());

    let mut base_ctx = context(&session.id, "audit:provenance_authority", "prewarm-1")
        .with_prefix_scope(PrefixScope::Shared("review_full".into()));
    base_ctx.fixed = vec![ModelContent::user_text("SCENE_PREFIX")];
    base_ctx.history = vec![HistoryEntry::user_text("t1", "TURN_1")];
    base_ctx.input = "".into();

    // 1. Prewarm creates base-1 with ZERO forks.
    assert!(
        rt_prewarm
            .prewarm_prefix(request(), &base_ctx, cancelled.clone())
            .await
            .unwrap()
    );
    assert_eq!(backend.syncs.lock().unwrap().len(), 1);
    assert!(backend.forks.lock().unwrap().is_empty());

    // 2. Subsequent audit on a distinct Runtime forks directly off base-1 with ZERO extra sync.
    let mut audit_ctx = base_ctx.clone();
    audit_ctx.input = "TAIL_T1".into();
    rt_audit.execute(request(), &audit_ctx).await.unwrap();
    assert_eq!(backend.syncs.lock().unwrap().len(), 1);
    assert_eq!(backend.forks.lock().unwrap().len(), 1);

    // 3. After advancing history, prewarm incrementally syncs ONLY TURN_2 onto base-1,
    //    and the next audit again runs with ZERO extra sync.
    base_ctx.history.push(HistoryEntry::user_text("t2", "TURN_2"));
    assert!(
        rt_prewarm
            .prewarm_prefix(request(), &base_ctx, cancelled.clone())
            .await
            .unwrap()
    );
    {
        let syncs = backend.syncs.lock().unwrap();
        assert_eq!(syncs.len(), 2);
        assert_eq!(syncs[1].0.as_deref(), Some("base-1"));
        assert!(syncs[1].1.contains("TURN_2"));
        assert!(!syncs[1].1.contains("TURN_1"));
    }
    let mut audit_ctx2 = base_ctx;
    audit_ctx2.input = "TAIL_T2".into();
    rt_audit.execute(request(), &audit_ctx2).await.unwrap();
    assert_eq!(backend.syncs.lock().unwrap().len(), 2);
    assert_eq!(
        usage.0.lock().unwrap().iter().sum::<Usage>().total_tokens,
        20
    );
    assert_eq!(backend.forks.lock().unwrap().len(), 2);
}

#[derive(Default)]
struct HistoryPrewarmBackend {
    pause_ack: AtomicBool,
    ack_started: tokio::sync::Notify,
    release_ack: tokio::sync::Notify,
    invalid: AtomicBool,
    deadline: Option<std::time::Duration>,
    closed: Mutex<Vec<String>>,
    prewarms: Mutex<Vec<usize>>,
    generates: Mutex<Vec<(Option<String>, String)>>,
    next_handle: AtomicUsize,
}
impl SingleSessionTransport for HistoryPrewarmBackend {
    fn prewarm_session<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        context: &'a LogicalContext,
        sync: SessionSyncInput<'a>,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            let messages = context.messages_for_entries(sync.active_entries);
            let n = self.next_handle.fetch_add(1, Ordering::SeqCst) + 1;
            let handle = format!("warm-{n}");
            events.initialized(&handle).await?;
            self.prewarms.lock().unwrap().push(messages.len());
            if self.pause_ack.load(Ordering::SeqCst) {
                self.ack_started.notify_one();
                self.release_ack.notified().await;
            }
            Ok(BackendResponse {
                physical_input_tokens: Some(150_000),
                output: ModelOutput {
                    value: json!({"narrative": "[已同步]"}),
                    usage: Usage {
                        input_tokens: 150_000,
                        total_tokens: 150_005,
                        output_tokens: 5,
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics::default(),
                    input: None,
                    context: (),
                },
                response: None,
                handle: Some(handle),
            })
        })
    }
    fn generate_session<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        context: &'a LogicalContext,
        handle: Option<&'a str>,
        _: SessionSyncInput<'a>,
        _: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            self.generates
                .lock()
                .unwrap()
                .push((handle.map(str::to_owned), context.input.text().into_owned()));
            Ok(BackendResponse {
                physical_input_tokens: Some(155_000),
                output: ModelOutput {
                    value: json!({"narrative": "draft body"}),
                    usage: Usage::ZERO,
                    metrics: ModelMetrics {
                        session_reused: Some(handle.is_some()),
                        ..ModelMetrics::default()
                    },
                    input: None,
                    context: (),
                },
                response: Some(ModelContent::model_text("{\"narrative\":\"draft body\"}")),
                handle: handle.map(str::to_owned),
            })
        })
    }
}
impl Backend for HistoryPrewarmBackend {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::SingleSessionOnly(self)
    }
    fn name(&self) -> &'static str {
        "antigravity"
    }
    fn model(&self) -> &'static str {
        "gemini-4-argon-low"
    }
    fn identity(&self) -> String {
        "history-prewarm-fixture".into()
    }
    fn policy(&self) -> SessionPolicy {
        SessionPolicy::new(nekos_inference::ContextLimitPolicy::new(512_000, 0.8, 0.9).unwrap())
    }
    fn execution_timeout(&self) -> Option<std::time::Duration> {
        self.deadline
    }
    fn check_configuration(&self) -> nekos_inference::Result<()> {
        if self.invalid.load(Ordering::SeqCst) {
            return Err(InferenceError::InvalidConfiguration("rotated".into()));
        }
        Ok(())
    }
    fn close<'a>(&'a self, id: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async move {
            self.closed.lock().unwrap().push(id.into());
            Ok(())
        })
    }
}

#[tokio::test]
async fn prewarm_history_seeds_cold_session_and_skips_already_warm_session() {
    let backend = Arc::new(HistoryPrewarmBackend::default());
    let storage = Storage::open_in_memory().await.unwrap();
    let session = storage
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let cancelled = tokio_util::sync::CancellationToken::new();
    let rt = Runtime::new(backend.clone(), storage.clone());

    let usage = Arc::new(SyncUsage::default());
    rt.register_prewarm_recorder(usage.clone());
    let mut ctx = context(&session.id, "writer", "att-prewarm");
    ctx.kind = ContextKind::History;
    ctx.fixed = vec![ModelContent::user_text("SCENE")];
    ctx.history = vec![HistoryEntry::new(
        "t1",
        vec![
            ModelContent::user_text("U1"),
            ModelContent::model_text("M1"),
        ],
    )];
    ctx.input = "".into();

    // 1. Cold state -> prewarm seeds warm-1 aligned to the 3 prefix messages.
    assert!(
        rt.prewarm_history(request(), &ctx, cancelled.clone())
            .await
            .unwrap()
    );
    assert_eq!(*backend.prewarms.lock().unwrap(), vec![3]);

    // 2. Calling prewarm again on the same boundary is a zero-cost no-op.
    assert!(
        !rt.prewarm_history(request(), &ctx, cancelled.clone())
            .await
            .unwrap()
    );
    assert_eq!(*backend.prewarms.lock().unwrap(), vec![3]);

    assert_eq!(
        usage.0.lock().unwrap().as_slice(),
        &[Usage {
            input_tokens: 150_000,
            total_tokens: 150_005,
            output_tokens: 5,
            ..Usage::ZERO
        }]
    );

    // 3. Subsequent live draft reuses warm-1 directly!
    let mut live_ctx = ctx.clone();
    live_ctx.authority.as_mut().unwrap().attempt_id = Some("att-live".into());
    live_ctx.input = "REAL_USER_TURN".into();
    let out = rt.execute(request(), &live_ctx).await.unwrap();
    assert_eq!(out.output.metrics.session_reused, Some(true));
    assert_eq!(
        *backend.generates.lock().unwrap(),
        vec![(Some("warm-1".into()), "REAL_USER_TURN".into())]
    );
    // The live RPC released its lane, but its attempt still owns the pending draft.
    assert!(
        !rt.prewarm_history(request(), &ctx, cancelled)
            .await
            .unwrap()
    );
    let pending = storage
        .backend_conversations_for_attempt("att-live")
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].handle.as_deref(), Some("warm-1"));
    assert!(backend.closed.lock().unwrap().is_empty());
    rt.finish_attempt("att-live", AttemptCompletion::TurnCommitted("t1"))
        .await
        .unwrap();
    let committed = storage
        .backend_conversation(&pending[0].key)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(committed.state, nekos_inference::ConversationState::Clean);
    assert_eq!(committed.authority.parent_turn_id.as_deref(), Some("t1"));
}

#[tokio::test]
async fn history_prewarm_cleanup_finishes_on_discard_or_identity_change() {
    for discard in [true, false] {
        let storage = Storage::open_in_memory().await.unwrap();
        let session = storage
            .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
            .await
            .unwrap();
        let backend = Arc::new(HistoryPrewarmBackend::default());
        backend.pause_ack.store(true, Ordering::SeqCst);
        let rt = Runtime::new(backend.clone(), storage.clone());
        let mut ctx = context(&session.id, "writer", "a");
        ctx.kind = ContextKind::History;
        let cancelled = tokio_util::sync::CancellationToken::new();
        let interest = cancelled.clone().drop_guard();
        let worker =
            tokio::spawn(async move { rt.prewarm_history(request(), &ctx, cancelled).await });
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            backend.ack_started.notified().await;
            if discard {
                drop(interest);
                assert!(!worker.await.unwrap().unwrap());
            } else {
                backend.invalid.store(true, Ordering::SeqCst);
                backend.release_ack.notify_one();
                assert!(matches!(
                    worker.await.unwrap(),
                    Err(InferenceError::InvalidConfiguration(_))
                ));
            }
            assert_eq!(*backend.closed.lock().unwrap(), vec!["warm-1"]);
            let rows = storage
                .backend_conversations_for_session(&session.id)
                .await
                .unwrap();
            assert_eq!(rows[0].state, nekos_inference::ConversationState::Stale);
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn history_prewarm_excludes_live_writer_in_another_process() {
    const DB: &str = "NEKOS_TEST_HISTORY_DATABASE";
    const SESSION: &str = "NEKOS_TEST_HISTORY_SESSION";
    if let Some(path) = std::env::var_os(DB) {
        let storage = Storage::open(path).await.unwrap();
        let backend = Arc::new(HistoryPrewarmBackend {
            deadline: Some(std::time::Duration::from_millis(250)),
            ..Default::default()
        });
        let rt = Runtime::new(backend.clone(), storage);
        let mut ctx = context(&std::env::var(SESSION).unwrap(), "writer", "live");
        ctx.kind = ContextKind::History;
        assert!(matches!(
            rt.execute(request(), &ctx).await,
            Err(InferenceError::Storage(nekos_storage::Error::SessionBusy(
                _
            )))
        ));
        assert!(backend.generates.lock().unwrap().is_empty());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("story.db");
    let storage = Storage::open(&path).await.unwrap();
    let session = storage
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let backend = Arc::new(HistoryPrewarmBackend::default());
    backend.pause_ack.store(true, Ordering::SeqCst);
    let rt = Runtime::new(backend.clone(), storage);
    let mut ctx = context(&session.id, "writer", "prewarm");
    ctx.kind = ContextKind::History;
    let cancelled = tokio_util::sync::CancellationToken::new();
    let worker = tokio::spawn(async move { rt.prewarm_history(request(), &ctx, cancelled).await });
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        backend.ack_started.notified().await;
        let status = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "history_prewarm_excludes_live_writer_in_another_process",
            ])
            .env(DB, path)
            .env(SESSION, session.id)
            .kill_on_drop(true)
            .status()
            .await
            .unwrap();
        assert!(status.success());
        backend.release_ack.notify_one();
        assert!(worker.await.unwrap().unwrap());
    })
    .await
    .unwrap();
}

fn fork_context(session: &str) -> LogicalContext {
    let mut c =
        context(session, "audit", "attempt").with_prefix_scope(PrefixScope::Shared("full".into()));
    c.fixed = vec![ModelContent::user_text("prefix")];
    c
}

#[tokio::test]
async fn foreground_forks_can_finish_out_of_order_and_drain_cancelled_rpc() {
    let backend = Arc::new(ForkBackend::default());
    let store = Storage::open_in_memory().await.unwrap();
    let session = store
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let owner =
        nekos_inference::SessionLanes::new(store.own_session(&session.id).unwrap()).unwrap();
    let tracker = tokio_util::task::TaskTracker::new();
    let rt = Runtime::new(backend.clone(), store);
    let context = fork_context(&session.id);
    let group = rt
        .prefix_group(request(), context.clone(), &owner, &tracker)
        .unwrap();
    let bypass = rt.execute(request(), &context).await;
    assert!(matches!(bypass, Err(InferenceError::Storage(nekos_storage::Error::SessionBusy(_)))));
    backend.block_fork.store(true, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut first = Box::pin(group.execute(&rt, request(), &context));
        tokio::select! {
            res = &mut first => panic!("first fork completed early: {:?}", res.err()),
            () = backend.fork_entered.notified() => {}
        }
        group.execute(&rt, request(), &context).await.unwrap();
        assert_eq!(backend.syncs.lock().unwrap().len(), 1);
        assert_eq!(backend.forks.lock().unwrap().len(), 1);
        drop(first);
        drop(group);
        tracker.close();
        assert!(futures::poll!(Box::pin(tracker.wait())).is_pending());
        backend.release_fork.notify_one();
        tracker.wait().await;
        assert_eq!(backend.forks.lock().unwrap().len(), 1);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn foreground_rebuilds_a_missing_parent_once_and_retires_an_uncertain_parent() {
    let backend = Arc::new(ForkBackend::default());
    let store = Storage::open_in_memory().await.unwrap();
    let session = store
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let owner =
        nekos_inference::SessionLanes::new(store.own_session(&session.id).unwrap()).unwrap();
    let tracker = tokio_util::task::TaskTracker::new();
    let rt = Runtime::new(backend.clone(), store.clone());
    let ctx = fork_context(&session.id);
    let group = rt
        .prefix_group(request(), ctx.clone(), &owner, &tracker)
        .unwrap();
    group.warm().await.unwrap();
    backend.reject_first_base.store(true, Ordering::SeqCst);
    let (left, right) = tokio::join!(group.execute(&rt, request(), &ctx), group.execute(&rt, request(), &ctx));
    left.unwrap();
    right.unwrap();
    assert_eq!(backend.next_base.load(Ordering::SeqCst), 2);
    assert!(backend.forks.lock().unwrap().iter().all(|(base, _)| base == "base-2"));
    backend.fork_uncertain.store(true, Ordering::SeqCst);
    assert!(matches!(group.execute(&rt, request(), &ctx).await, Err(InferenceError::RequestTimeout(_))));
    drop(group);
    tracker.close();
    tracker.wait().await;
    let rows = store.backend_conversations_for_session(&session.id).await.unwrap();
    assert_eq!(rows[0].state, nekos_inference::ConversationState::Stale);
    assert_eq!(backend.forks.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn base_advance_waits_for_fork_ack_but_overlaps_child_generation() {
    let backend = Arc::new(ForkBackend::default());
    let context = fork_context("fork-order");
    let mut advanced = context.clone();
    advanced.history.push(HistoryEntry::user_text("t1", "next"));
    let rt = Runtime::new(backend.clone(), Storage::open_in_memory().await.unwrap());
    let rt = rt.with_session(&rt.open_session("fork-order").unwrap());
    backend.block_fork.store(true, Ordering::SeqCst);
    backend.block_generate.store(true, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let a = rt.clone();
        let first = tokio::spawn(async move { a.execute(request(), &context).await });
        backend.fork_entered.notified().await;

        let second = rt.execute(request(), &advanced);
        tokio::pin!(second);
        // Poll B through acquisition while A is stopped inside fork creation.
        assert!(futures::poll!(&mut second).is_pending());
        backend.release_fork.notify_one();
        backend.generating.notified().await;

        second.await.unwrap();
        assert_eq!(backend.syncs.lock().unwrap().len(), 2);
        assert!(!first.is_finished());
        backend.release_generate.notify_one();
        first.await.unwrap().unwrap();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn cancelled_base_sync_retires_handle_before_next_owner() {
    for cold in [true, false] {
        let backend = Arc::new(ForkBackend::default());
        let storage = Storage::open_in_memory().await.unwrap();
        let rt = Runtime::new(backend.clone(), storage.clone());
        let rt = rt.with_session(&rt.open_session("cancel-base").unwrap());
        let mut context = fork_context("cancel-base");
        if !cold {
            rt.execute(request(), &context).await.unwrap();
        }
        context.history.push(HistoryEntry::user_text("t1", "next"));
        backend.before_init.store(cold, Ordering::SeqCst);
        backend.block_sync.store(!cold, Ordering::SeqCst);
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            {
                let call = rt.execute(request(), &context);
                tokio::pin!(call);
                tokio::select! {
                    result = &mut call => panic!("unexpected result {result:?}"),
                    () = backend.starting.notified(), if cold => {}
                    () = backend.syncing.notified(), if !cold => {}
                }
            }
            backend.allow_init.notify_one();
            backend.archived.notified().await;
            loop {
                let rows = storage
                    .backend_conversations_for_session("cancel-base")
                    .await
                    .unwrap();
                if rows[0].state == nekos_inference::ConversationState::Stale {
                    break;
                }
                tokio::task::yield_now().await;
            }
            assert_eq!(&*backend.closed.lock().unwrap(), &["base-1"]);
            rt.execute(request(), &context).await.unwrap();
            assert_eq!(backend.forks.lock().unwrap().last().unwrap().0, "base-2");
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn base_prewarm_settles_cold_start_on_discard_or_identity_change() {
    for discard in [true, false] {
        let storage = Storage::open_in_memory().await.unwrap();
        let session = storage
            .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
            .await
            .unwrap();
        let backend = Arc::new(ForkBackend::default());
        backend.before_init.store(true, Ordering::SeqCst);
        let rt = Runtime::new(backend.clone(), storage.clone());
        let ctx = fork_context(&session.id);
        let cancelled = tokio_util::sync::CancellationToken::new();
        let interest = cancelled.clone().drop_guard();
        let mut worker = Box::pin(rt.prewarm_prefix(request(), &ctx, cancelled));
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::select! {
                res = &mut worker => panic!("unexpected {res:?}"),
                () = backend.starting.notified() => {}
            }
            if discard {
                drop(interest);
                assert!(futures::poll!(&mut worker).is_pending());
                backend.allow_init.notify_one();
                assert!(!worker.await.unwrap());
            } else {
                backend.invalid.store(true, Ordering::SeqCst);
                backend.allow_init.notify_one();
                assert!(matches!(
                    worker.await,
                    Err(InferenceError::InvalidConfiguration(_))
                ));
            }
            assert_eq!(*backend.closed.lock().unwrap(), vec!["base-1"]);
            let rows = storage
                .backend_conversations_for_session(&session.id)
                .await
                .unwrap();
            assert_eq!(rows[0].state, nekos_inference::ConversationState::Stale);
        })
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn queued_base_prewarm_rechecks_head_after_fork_releases_lease() {
    let storage = Storage::open_in_memory().await.unwrap();
    let session = storage
        .create_session_with_documents("2026-01-01T00:00:00Z", "player", vec![])
        .await
        .unwrap();
    let backend = Arc::new(ForkBackend::default());
    let rt = Runtime::new(backend.clone(), storage.clone());
    let rt = rt.with_session(&rt.open_session(&session.id).unwrap());
    let ctx = fork_context(&session.id);
    let cancelled = tokio_util::sync::CancellationToken::new();
    backend.block_fork.store(true, Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut live = Box::pin(rt.execute(request(), &ctx));
        tokio::select! {
            res = &mut live => panic!("unexpected {res:?}"),
            () = backend.fork_entered.notified() => {}
        }
        let mut prewarm = Box::pin(rt.prewarm_prefix(request(), &ctx, cancelled));
        assert!(futures::poll!(&mut prewarm).is_pending());
        storage
            .commit_batch(nekos_contracts::persistence::CommitBatch {
                expected: session.boundary(),
                turn_id: "new-head".into(),
                request_id: "request".into(),
                turn_sequence: 1,
                user_input: "advance".into(),
                end_time: "2026-01-01T00:01:00Z".into(),
                usage: vec![],
                attempt_id: "attempt".into(),
                documents: vec![],
            })
            .await
            .unwrap();
        backend.release_fork.notify_one();
        live.await.unwrap();
        assert!(!prewarm.await.unwrap());
        assert!(backend.closed.lock().unwrap().is_empty());
        assert_eq!(backend.syncs.lock().unwrap().len(), 1);
    })
    .await
    .unwrap();
}

struct ContextLimitBackend {
    policy: nekos_inference::ContextLimitPolicy,
    next_physical_tokens: std::sync::atomic::AtomicU64,
    calls: AtomicUsize,
    closed: Mutex<Vec<String>>,
}

impl ContextLimitBackend {
    fn new(window: u64, warn_ratio: f64, error_ratio: f64, initial_tokens: u64) -> Self {
        Self {
            policy: nekos_inference::ContextLimitPolicy::new(window, warn_ratio, error_ratio)
                .unwrap(),
            next_physical_tokens: std::sync::atomic::AtomicU64::new(initial_tokens),
            calls: AtomicUsize::new(0),
            closed: Mutex::new(Vec::new()),
        }
    }
}

impl SingleSessionTransport for ContextLimitBackend {
    fn generate_session<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a LogicalContext,
        handle: Option<&'a str>,
        _: SessionSyncInput<'a>,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            let handle = handle.map_or_else(|| format!("h-{n}"), str::to_owned);
            events.initialized(&handle).await?;
            let tokens = self.next_physical_tokens.load(Ordering::SeqCst);
            let value = json!({"answer": "ok", "messages": []});
            Ok(BackendResponse {
                physical_input_tokens: Some(tokens),
                response: Some(ModelContent {
                    role: "model".into(),
                    parts: vec![json!({"text": serde_json::to_string(&value)?})],
                }),
                handle: Some(handle),
                output: ModelOutput {
                    value,
                    usage: Usage {
                        input_tokens: tokens,
                        output_tokens: 50,
                        total_tokens: tokens + 50,
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics::default(),
                    input: Some("dynamic-input".into()),
                    context: (),
                },
            })
        })
    }
    fn prewarm_session<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a LogicalContext,
        _: SessionSyncInput<'a>,
        _: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async { unreachable!("ContextLimitBackend does not prewarm") })
    }
}
impl Backend for ContextLimitBackend {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::SingleSessionOnly(self)
    }
    fn name(&self) -> &'static str {
        "codex-app-server"
    }
    fn model(&self) -> &'static str {
        "ctx-model"
    }
    fn identity(&self) -> String {
        "ctx-limit-fixture".into()
    }
    fn policy(&self) -> SessionPolicy {
        SessionPolicy::new(self.policy)
    }
    fn close<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async move {
            self.closed.lock().unwrap().push(handle.to_owned());
            Ok(())
        })
    }
}

#[tokio::test]
async fn context_limit_warning_populates_metrics_and_keeps_session_warm() {
    let backend = Arc::new(ContextLimitBackend::new(100_000, 0.80, 0.90, 82_000));
    let storage = Storage::open_in_memory().await.unwrap();
    let rt = Runtime::new(backend.clone(), storage.clone());
    let ctx = context("ctx-warn", "audit", "att-1");

    let res = rt.execute(request(), &ctx).await.unwrap();
    assert_eq!(res.output.metrics.physical_input_tokens, Some(82_000));
    assert_eq!(res.output.metrics.context_window, Some(100_000));
    assert_eq!(
        res.output.metrics.context_warning.as_deref(),
        Some(&nekos_inference::ContextWarning {
            physical_input_tokens: 82_000,
            context_window: 100_000,
            warn_tokens: 80_000,
            error_tokens: 90_000,
        })
    );
    assert!(backend.closed.lock().unwrap().is_empty());
    rt.finish_attempt("att-1", AttemptCompletion::TurnCommitted("turn-1"))
        .await
        .unwrap();
    let rows = storage
        .backend_conversations_for_session("ctx-warn")
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, nekos_inference::ConversationState::Clean);
    assert_eq!(rows[0].last_input_tokens, Some(82_000));
}

#[tokio::test]
async fn context_limit_error_retires_session_and_preserves_billable_stage_usage() {
    let backend = Arc::new(ContextLimitBackend::new(100_000, 0.80, 0.90, 92_000));
    let storage = Storage::open_in_memory().await.unwrap();
    let rt = Runtime::new(backend.clone(), storage.clone());
    let ctx = context("ctx-err", "audit", "att-1");

    let err = rt.execute(request(), &ctx).await.unwrap_err();
    match err {
        InferenceError::ContextLimit(ctx_err) => {
            assert_eq!(
                ctx_err.source,
                nekos_inference::ContextLimitSource::PolicyThreshold
            );
            assert_eq!(ctx_err.physical_input_tokens, Some(92_000));
            assert_eq!(ctx_err.context_window, Some(100_000));
            assert_eq!(ctx_err.error_tokens, Some(90_000));
            let record = ctx_err
                .stage_record
                .expect("billable stage usage must be preserved");
            assert_eq!(record.usage.input_tokens, 92_000);
            assert_eq!(record.metrics.physical_input_tokens, Some(92_000));
            assert_eq!(record.metrics.context_window, Some(100_000));
        }
        other => panic!("expected ContextLimit error, got {other:?}"),
    }
    assert_eq!(*backend.closed.lock().unwrap(), vec!["h-1"]);
    let rows = storage
        .backend_conversations_for_session("ctx-err")
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, nekos_inference::ConversationState::Stale);
}

#[tokio::test]
async fn observed_session_limit_blocks_history_call_before_invoking_backend() {
    let backend = Arc::new(ContextLimitBackend::new(100_000, 0.80, 0.90, 50_000));
    let storage = Storage::open_in_memory().await.unwrap();
    let rt = Runtime::new(backend.clone(), storage.clone());
    let mut ctx = context("ctx-observed", "writer_draft", "att-1");
    ctx.kind = ContextKind::History;

    let first = rt.execute(request(), &ctx).await.unwrap();
    assert_eq!(first.handle.as_deref(), Some("h-1"));
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    rt.finish_attempt("att-1", AttemptCompletion::TurnCommitted("turn-1"))
        .await
        .unwrap();

    let mut changed = rt.policy().clone();
    let identity = rt.identity();
    changed.context_limit = nekos_inference::ContextLimitPolicy::new(100_000, 0.70, 0.90).unwrap();
    let rt = rt.with_policy(changed.clone()).unwrap();
    assert_eq!(rt.identity(), identity);
    changed.context_limit = nekos_inference::ContextLimitPolicy::new(100_000, 0.40, 0.48).unwrap();
    let rt = rt.with_policy(changed).unwrap();
    let mut next_ctx = context("ctx-observed", "writer_draft", "att-2");
    next_ctx.kind = ContextKind::History;
    next_ctx.history = vec![HistoryEntry::new(
        "turn-1",
        vec![
            ModelContent::user_text("current"),
            first.response.expect("history call returns model response"),
        ],
    )];
    next_ctx.input = "turn-2".into();
    next_ctx.authority.as_mut().unwrap().parent_turn_id = Some("turn-1".into());
    let err = rt.execute(request(), &next_ctx).await.unwrap_err();
    match err {
        InferenceError::ContextLimit(ctx_err) => {
            assert_eq!(
                ctx_err.source,
                nekos_inference::ContextLimitSource::ObservedSessionLimit
            );
            assert_eq!(ctx_err.physical_input_tokens, Some(50_000));
            assert_eq!(ctx_err.error_tokens, Some(48_000));
            assert!(ctx_err.stage_record.is_none());
        }
        other => panic!("expected ContextLimit error, got {other:?}"),
    }
    assert_eq!(backend.calls.load(Ordering::SeqCst), 1);
    assert_eq!(*backend.closed.lock().unwrap(), vec!["h-1"]);
    let rows = storage
        .backend_conversations_for_session("ctx-observed")
        .await
        .unwrap();
    assert_eq!(rows[0].state, nekos_inference::ConversationState::Stale);
}

struct ContextForkBackend {
    policy: nekos_inference::ContextLimitPolicy,
    sync_tokens: std::sync::atomic::AtomicU64,
    fork_tokens: std::sync::atomic::AtomicU64,
    next_base: AtomicUsize,
    closed: Mutex<Vec<String>>,
}

impl IncrementalForkTransport for ContextForkBackend {
    fn sync_base_thread<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        handle: Option<&'a str>,
        delta_text: &'a str,
        events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, ModelOutput<Value, String>> {
        Box::pin(async move {
            let id = if let Some(existing) = handle {
                existing.to_owned()
            } else {
                let n = self.next_base.fetch_add(1, Ordering::SeqCst) + 1;
                let id = format!("base-{n}");
                events.initialized(&id).await?;
                id
            };
            let tokens = self.sync_tokens.load(Ordering::SeqCst);
            Ok(ModelOutput {
                value: json!({}),
                usage: Usage {
                    input_tokens: tokens,
                    total_tokens: tokens,
                    ..Usage::ZERO
                },
                metrics: ModelMetrics {
                    physical_input_tokens: Some(tokens),
                    ..ModelMetrics::default()
                },
                input: Some(delta_text.into()),
                context: id,
            })
        })
    }
    fn create_ephemeral_fork<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        base_handle: &'a str,
    ) -> BackendFuture<'a, String> {
        Box::pin(async move { Ok(base_handle.to_owned()) })
    }
    fn generate_ephemeral_fork<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a str,
        _: &'a str,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async move {
            let tokens = self.fork_tokens.load(Ordering::SeqCst);
            Ok(BackendResponse {
                physical_input_tokens: Some(tokens),
                output: ModelOutput {
                    value: json!({"answer": "ok", "messages": []}),
                    usage: Usage {
                        input_tokens: tokens,
                        output_tokens: 20,
                        total_tokens: tokens + 20,
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics {
                        session_reused: Some(true),
                        ..ModelMetrics::default()
                    },
                    input: Some("tail".into()),
                    context: (),
                },
                response: None,
                handle: None,
            })
        })
    }
    fn generate_linear<'a>(
        &'a self,
        _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _: &'a LogicalContext,
        _: Option<&'a str>,
        _: &'a [HistoryEntry],
        _: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async { unreachable!("ephemeral fork path should bypass generate_linear") })
    }
}
impl Backend for ContextForkBackend {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::ExplicitCrossSession(ExplicitCacheTransport::IncrementalFork(self))
    }
    fn name(&self) -> &'static str {
        "codex-app-server"
    }
    fn model(&self) -> &'static str {
        "gpt-6.1-sol"
    }
    fn identity(&self) -> String {
        "ctx-fork-fixture".into()
    }
    fn policy(&self) -> SessionPolicy {
        SessionPolicy::new(self.policy)
    }
    fn close<'a>(&'a self, handle: &'a str) -> BackendFuture<'a, ()> {
        Box::pin(async move {
            self.closed.lock().unwrap().push(handle.to_owned());
            Ok(())
        })
    }
}

#[tokio::test]
async fn ephemeral_base_sync_and_fork_enforce_context_limit_and_track_tokens() {
    let backend = Arc::new(ContextForkBackend {
        policy: nekos_inference::ContextLimitPolicy::new(100_000, 0.80, 0.90).unwrap(),
        sync_tokens: std::sync::atomic::AtomicU64::new(82_000),
        fork_tokens: std::sync::atomic::AtomicU64::new(85_000),
        next_base: AtomicUsize::new(0),
        closed: Mutex::new(Vec::new()),
    });
    let storage = Storage::open_in_memory().await.unwrap();
    let rt = Runtime::new(backend.clone(), storage.clone());
    let usage = Arc::new(SyncUsage::default());
    rt.register_prewarm_recorder(usage.clone());

    let ctx = fork_context("ctx-fork");
    let first = rt.execute(request(), &ctx).await.unwrap();
    assert_eq!(first.output.metrics.physical_input_tokens, Some(85_000));
    assert_eq!(first.output.metrics.context_window, Some(100_000));
    assert!(first.output.metrics.context_warning.is_some());
    assert_eq!(usage.0.lock().unwrap().len(), 1);
    assert_eq!(usage.0.lock().unwrap()[0].input_tokens, 82_000);
    let rows = storage
        .backend_conversations_for_session("ctx-fork")
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, nekos_inference::ConversationState::Clean);
    assert_eq!(rows[0].last_input_tokens, Some(82_000));
    assert_eq!(rows[0].calls, 1);

    // Fork exceeding error threshold fails with billable stage usage while preserving clean base.
    backend.fork_tokens.store(91_000, Ordering::SeqCst);
    let fork_err = rt.execute(request(), &ctx).await.unwrap_err();
    match fork_err {
        InferenceError::ContextLimit(ctx_err) => {
            assert_eq!(
                ctx_err.source,
                nekos_inference::ContextLimitSource::PolicyThreshold
            );
            assert_eq!(ctx_err.physical_input_tokens, Some(91_000));
            assert!(ctx_err.stage_record.is_some());
        }
        other => panic!("expected ContextLimit from fork, got {other:?}"),
    }
    assert!(backend.closed.lock().unwrap().is_empty());

    // Advancing history so base sync itself exceeds error threshold records prewarm usage,
    // retires the base handle, and fails with ContextLimit.
    backend.sync_tokens.store(92_000, Ordering::SeqCst);
    backend.fork_tokens.store(85_000, Ordering::SeqCst);
    let mut advanced = ctx.clone();
    advanced
        .history
        .push(HistoryEntry::user_text("t1", "next-turn"));
    let sync_err = rt.execute(request(), &advanced).await.unwrap_err();
    match sync_err {
        InferenceError::ContextLimit(ctx_err) => {
            assert_eq!(
                ctx_err.source,
                nekos_inference::ContextLimitSource::PolicyThreshold
            );
            assert_eq!(ctx_err.physical_input_tokens, Some(92_000));
        }
        other => panic!("expected ContextLimit from base sync, got {other:?}"),
    }
    assert_eq!(usage.0.lock().unwrap().len(), 2);
    assert_eq!(usage.0.lock().unwrap()[1].input_tokens, 92_000);
    assert_eq!(*backend.closed.lock().unwrap(), vec!["base-1"]);
    let rows = storage
        .backend_conversations_for_session("ctx-fork")
        .await
        .unwrap();
    assert_eq!(rows[0].state, nekos_inference::ConversationState::Stale);
}

#[tokio::test]
async fn missing_usage_preserves_last_measured_input_on_the_same_session() {
    let storage = Storage::open_in_memory().await.unwrap();
    let rt = Runtime::new(
        Arc::new(Fake {
            kind: "codex-app-server",
            calls: Arc::default(),
            delay: false,
            tokens: 100,
        }),
        storage.clone(),
    );
    let mut ctx = context("observations", "audit", "attempt");
    let first = rt.execute(request(), &ctx).await.unwrap();
    ctx.input = "usage-omitted".into();
    let next = rt.execute(request(), &ctx).await.unwrap();
    assert_eq!(next.handle, first.handle);
    assert_eq!(next.output.metrics.physical_input_tokens, None);
    let rows = storage
        .backend_conversations_for_session("observations")
        .await
        .unwrap();
    assert_eq!(rows[0].last_input_tokens, Some(100));
}

#[test]
fn snapshot_wire_input_omits_authority_uuids_and_anchors_only_reused_sessions() {
    let authority = Authority {
        session_id: "01960000-0000-7000-8000-000000000010".into(),
        lane: "audit:continuity".into(),
        context_revision: 5,
        parent_turn_id: Some("01960000-0000-7000-8000-000000000011".into()),
        attempt_id: Some("01960000-0000-7000-8000-000000000012".into()),
        request_id: "01960000-0000-7000-8000-000000000013".into(),
        committed_turn_ids: vec![
            "01960000-0000-7000-8000-000000000014".into(),
            "01960000-0000-7000-8000-000000000015".into(),
            "01960000-0000-7000-8000-000000000016".into(),
        ],
    };
    let mut ctx = LogicalContext::snapshot("payload".into(), Some(authority.clone()));
    ctx.fixed = vec![ModelContent::user_text("fixed-section")];
    ctx.history = vec![HistoryEntry::user_text("t1", "history-section")];

    let cold = ctx.wire_input();
    assert_eq!(cold, ctx.wire_input_for_session(true, false));
    assert_eq!(cold, "fixed-section\n\nhistory-section\n\npayload");
    assert!(!cold.contains("[NEKOS_REQUEST"));
    assert!(!cold.contains("[NEKOS_AUTHORITY"));

    let reused = ctx.wire_input_for_session(true, true);
    let expected_anchor = "[NEKOS_REQUEST rev=5 turns=3]\nKeep the cumulative committed history entries from earlier turns plus the newly appended entries above; ignore earlier request payloads and earlier replies in this thread.\n";
    assert_eq!(
        reused,
        format!("fixed-section\n\nhistory-section\n\n{expected_anchor}payload")
    );
    assert!(!reused.contains("[NEKOS_AUTHORITY"));

    for wire in [&cold, &reused] {
        assert!(!wire.contains(&authority.session_id));
        assert!(!wire.contains(&authority.request_id));
        assert!(!wire.contains(authority.parent_turn_id.as_deref().unwrap()));
        assert!(!wire.contains(authority.attempt_id.as_deref().unwrap()));
        for turn_id in &authority.committed_turn_ids {
            assert!(!wire.contains(turn_id));
        }
    }

    ctx.authority = None;
    assert_eq!(
        ctx.wire_input_for_session(true, true),
        "fixed-section\n\nhistory-section\n\npayload"
    );
}

#[tokio::test]
async fn runtime_session_reuse_anchors_wire_input_while_persisting_full_authority() {
    struct WireRecordingBackend {
        sent: Arc<Mutex<Vec<(bool, String)>>>,
    }

    impl SingleSessionTransport for WireRecordingBackend {
        fn generate_session<'a>(
            &'a self,
            _request: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
            context: &'a LogicalContext,
            handle: Option<&'a str>,
            _sync: SessionSyncInput<'a>,
            events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                let session_reused = handle.is_some();
                let wire = context.wire_input_for_session(true, session_reused);
                self.sent.lock().unwrap().push((session_reused, wire));
                let thread = handle.map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
                events.initialized(&thread).await?;
                Ok(BackendResponse {
                    physical_input_tokens: Some(100),
                    response: None,
                    handle: Some(thread),
                    output: ModelOutput {
                        value: json!({"answer": "ok", "messages": []}),
                        usage: Usage {
                            input_tokens: 100,
                            ..Usage::ZERO
                        },
                        metrics: ModelMetrics {
                            session_reused: Some(session_reused),
                            ..ModelMetrics::default()
                        },
                        input: None,
                        context: (),
                    },
                })
            })
        }
        fn prewarm_session<'a>(
            &'a self,
            _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
            _: &'a LogicalContext,
            _: SessionSyncInput<'a>,
            _: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async { unreachable!("WireRecordingBackend does not prewarm") })
        }
    }
    impl Backend for WireRecordingBackend {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::SingleSessionOnly(self)
        }
        fn name(&self) -> &'static str {
            "codex-app-server"
        }
        fn model(&self) -> &'static str {
            "fixture"
        }
        fn identity(&self) -> String {
            "wire-recording-fixture".into()
        }
        fn policy(&self) -> SessionPolicy {
            SessionPolicy::new(nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap())
        }
    }

    let storage = Storage::open_in_memory().await.unwrap();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let rt = Runtime::new(
        Arc::new(WireRecordingBackend { sent: sent.clone() }),
        storage.clone(),
    );

    let session_uuid = "01960000-0000-7000-8000-000000000101";
    let parent_uuid = "01960000-0000-7000-8000-000000000102";
    let attempt_uuid = "01960000-0000-7000-8000-000000000103";
    let req_1_uuid = "01960000-0000-7000-8000-000000000104";
    let req_2_uuid = "01960000-0000-7000-8000-000000000105";
    let turn_1_uuid = "01960000-0000-7000-8000-000000000106";
    let turn_2_uuid = "01960000-0000-7000-8000-000000000107";

    let mut ctx = LogicalContext::snapshot(
        "current".into(),
        Some(Authority {
            session_id: session_uuid.into(),
            lane: "persona".into(),
            context_revision: 2,
            parent_turn_id: Some(parent_uuid.into()),
            attempt_id: Some(attempt_uuid.into()),
            request_id: req_1_uuid.into(),
            committed_turn_ids: vec![turn_1_uuid.into(), turn_2_uuid.into()],
        }),
    )
    .with_isolation(SnapshotIsolation::Linear);

    // Call 1: cold fresh snapshot session.
    rt.execute(request(), &ctx).await.unwrap();
    // Call 2: reused snapshot session within same boundary and attempt.
    ctx.authority.as_mut().unwrap().request_id = req_2_uuid.into();
    rt.execute(request(), &ctx).await.unwrap();
    // Call 3: revision change forces a fresh cold session.
    ctx.authority.as_mut().unwrap().context_revision = 3;
    rt.execute(request(), &ctx).await.unwrap();

    {
        let recorded = sent.lock().unwrap();
        assert_eq!(recorded.len(), 3);
        assert_eq!(recorded[0], (false, "current".into()));
        assert_eq!(
            recorded[1],
            (
                true,
                "[NEKOS_REQUEST rev=2 turns=2]\nKeep the cumulative committed history entries from earlier turns; ignore earlier request payloads and earlier replies in this thread.\ncurrent".into()
            )
        );
        assert_eq!(recorded[2], (false, "current".into()));
        for (_, wire) in recorded.iter() {
            for secret in [
                "[NEKOS_AUTHORITY",
                session_uuid,
                parent_uuid,
                attempt_uuid,
                req_1_uuid,
                req_2_uuid,
                turn_1_uuid,
                turn_2_uuid,
            ] {
                assert!(!wire.contains(secret));
            }
        }
    }

    let rows = storage
        .backend_conversations_for_session(session_uuid)
        .await
        .unwrap();
    assert!(rows.iter().any(|row| {
        row.authority.session_id == session_uuid
            && row.authority.parent_turn_id.as_deref() == Some(parent_uuid)
            && row.authority.attempt_id.as_deref() == Some(attempt_uuid)
            && row.authority.request_id == req_2_uuid
            && row.authority.committed_turn_ids == vec![turn_1_uuid, turn_2_uuid]
    }));
}

#[tokio::test]
async fn snapshot_fixed_change_creates_new_session_and_omits_fixed_from_wire_input() {
    struct SystemFixedRecordingBackend {
        sent: Arc<Mutex<Vec<(bool, String, String)>>>,
    }

    impl SingleSessionTransport for SystemFixedRecordingBackend {
        fn generate_session<'a>(
            &'a self,
            _request: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
            context: &'a LogicalContext,
            handle: Option<&'a str>,
            _sync: SessionSyncInput<'a>,
            events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                let session_reused = handle.is_some();
                let wire = context.wire_input_for_session(false, session_reused);
                let thread = handle.map_or_else(|| uuid::Uuid::now_v7().to_string(), str::to_owned);
                self.sent
                    .lock()
                    .unwrap()
                    .push((session_reused, thread.clone(), wire));
                events.initialized(&thread).await?;
                Ok(BackendResponse {
                    physical_input_tokens: Some(100),
                    response: None,
                    handle: Some(thread),
                    output: ModelOutput {
                        value: json!({"answer": "ok", "messages": []}),
                        usage: Usage {
                            input_tokens: 100,
                            ..Usage::ZERO
                        },
                        metrics: ModelMetrics {
                            session_reused: Some(session_reused),
                            ..ModelMetrics::default()
                        },
                        input: None,
                        context: (),
                    },
                })
            })
        }
        fn prewarm_session<'a>(
            &'a self,
            _: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
            _: &'a LogicalContext,
            _: SessionSyncInput<'a>,
            _: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async { unreachable!("SystemFixedRecordingBackend does not prewarm") })
        }
    }
    impl Backend for SystemFixedRecordingBackend {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::SingleSessionOnly(self)
        }
        fn name(&self) -> &'static str {
            "antigravity"
        }
        fn model(&self) -> &'static str {
            "fixture"
        }
        fn identity(&self) -> String {
            "system-fixed-recording-fixture".into()
        }
        fn policy(&self) -> SessionPolicy {
            SessionPolicy::new(nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap())
        }
    }

    let storage = Storage::open_in_memory().await.unwrap();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let rt = Runtime::new(
        Arc::new(SystemFixedRecordingBackend { sent: sent.clone() }),
        storage,
    );
    let mut ctx = LogicalContext::snapshot(
        "输入1".into(),
        Some(Authority {
            session_id: "01960000-0000-7000-8000-000000000201".into(),
            lane: "options".into(),
            context_revision: 2,
            parent_turn_id: None,
            attempt_id: Some("01960000-0000-7000-8000-000000000202".into()),
            request_id: "01960000-0000-7000-8000-000000000203".into(),
            committed_turn_ids: vec!["01960000-0000-7000-8000-000000000204".into()],
        }),
    )
    .with_isolation(SnapshotIsolation::Linear);
    ctx.fixed = vec![ModelContent::user_text("固定场景A")];
    ctx.history = vec![HistoryEntry::user_text("t1", "历史1")];

    // Call 1: cold session.
    rt.execute(request(), &ctx).await.unwrap();

    // Call 2: identical fixed reuses the session handle without duplicating fixed in wire input.
    ctx.authority.as_mut().unwrap().request_id = "01960000-0000-7000-8000-000000000205".into();
    ctx.input = "输入2".into();
    rt.execute(request(), &ctx).await.unwrap();

    // Call 3: changed fixed forces a brand-new session handle rather than reusing stale fixed.
    ctx.authority.as_mut().unwrap().request_id = "01960000-0000-7000-8000-000000000206".into();
    ctx.fixed = vec![ModelContent::user_text("固定场景B")];
    ctx.input = "输入3".into();
    rt.execute(request(), &ctx).await.unwrap();

    let recorded = sent.lock().unwrap();
    assert_eq!(recorded.len(), 3);
    assert!(!recorded[0].0);
    assert_eq!(recorded[0].2, "历史1\n\n输入1");
    assert!(recorded[1].0);
    assert_eq!(recorded[1].1, recorded[0].1);
    assert_eq!(
        recorded[1].2,
        "历史1\n\n[NEKOS_REQUEST rev=2 turns=1]\nKeep the cumulative committed history entries from earlier turns plus the newly appended entries above; ignore earlier request payloads and earlier replies in this thread.\n输入2"
    );
    assert!(!recorded[2].0);
    assert_ne!(recorded[2].1, recorded[0].1);
    assert_eq!(recorded[2].2, "历史1\n\n输入3");
    for (_, _, wire) in recorded.iter() {
        assert!(!wire.contains("固定场景A"));
        assert!(!wire.contains("固定场景B"));
    }
}
