use super::*;

#[tokio::test]
async fn an_error_after_recognition_takeover_is_returned_to_the_foreground() {
    let (sender, result) = oneshot::channel();
    let mut adopted = Box::pin(
        PrewarmReceiver {
            input: String::new(),
            result,
        }
        .adopt(std::time::Instant::now()),
    );
    assert!(adopted.as_mut().now_or_never().is_none());
    assert!(
        sender
            .send(RecognitionDelivery {
                published_at: std::time::Instant::now(),
                result: Err(
                    nekos_inference::Error::RequestTimeout("in-flight failure".into()).into()
                )
            })
            .is_ok()
    );
    assert!(
        matches!(adopted.await, Err(error) if matches!(error.downcast_ref::<nekos_inference::Error>(), Some(nekos_inference::Error::RequestTimeout(_))))
    );
}

#[test]
fn merge_earliest_required_entry_keeps_earliest_pin_across_members() {
    let history = vec![
        nekos_inference::HistoryEntry::user_text("t1", "first"),
        nekos_inference::HistoryEntry::user_text("t2", "second"),
        nekos_inference::HistoryEntry::user_text("t3", "third"),
        nekos_inference::HistoryEntry::user_text("t4", "fourth"),
    ];
    let mut required = None;
    merge_earliest_required_entry(&mut required, Some("t3"), &history);
    assert_eq!(required.as_deref(), Some("t3"));
    merge_earliest_required_entry(&mut required, None, &history);
    assert_eq!(required.as_deref(), Some("t3"));
    merge_earliest_required_entry(&mut required, Some("t4"), &history);
    assert_eq!(required.as_deref(), Some("t3"));
    merge_earliest_required_entry(&mut required, Some("t2"), &history);
    assert_eq!(required.as_deref(), Some("t2"));
    merge_earliest_required_entry(&mut required, Some("missing"), &history);
    assert_eq!(required.as_deref(), Some("t2"));
    let mut missing_first = Some("missing".to_owned());
    merge_earliest_required_entry(&mut missing_first, Some("t4"), &history);
    assert_eq!(missing_first.as_deref(), Some("t4"));
}

#[tokio::test]
async fn prefix_group_dedup_key_ignores_required_from_and_compares_fixed_directly() {
    use nekos_inference::{
        Authority, Backend, BackendFuture, BackendResponse, BaseSyncInput, CacheStrategy,
        CompactionPolicy, ContextLimitPolicy, HistoryEntry, IncrementalForkTransport,
        LogicalContext, PrefixScope, Runtime, SessionEvents, SessionPolicy,
        types::{
            CallOptions, Invocation, ModelContent, ModelOutput, OptionsChecked,
            StructuredRequest,
        },
    };
    use serde_json::{Value, json};

    struct DummyForkBackend;
    impl IncrementalForkTransport for DummyForkBackend {
        fn sync_base_thread<'a>(
            &'a self,
            _: &'a Invocation<OptionsChecked>,
            _: Option<&'a str>,
            _: &'a BaseSyncInput,
            _: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, ModelOutput<Value, String>> {
            unreachable!()
        }
        fn create_ephemeral_fork<'a>(
            &'a self,
            _: &'a Invocation<OptionsChecked>,
            _: &'a str,
        ) -> BackendFuture<'a, String> {
            unreachable!()
        }
        fn generate_ephemeral_fork<'a>(
            &'a self,
            _: &'a Invocation<OptionsChecked>,
            _: &'a str,
            _: &'a str,
        ) -> BackendFuture<'a, BackendResponse> {
            unreachable!()
        }
        fn generate_linear<'a>(
            &'a self,
            _: &'a Invocation<OptionsChecked>,
            _: &'a LogicalContext,
            _: Option<&'a str>,
            _: &'a [HistoryEntry],
            _: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            unreachable!()
        }
    }
    impl Backend for DummyForkBackend {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::ExplicitCrossSession(self)
        }
        fn name(&self) -> &'static str {
            "dummy-fork"
        }
        fn model(&self) -> &'static str {
            "dummy-model"
        }
        fn identity(&self) -> String {
            "dummy-identity".into()
        }
        fn policy(&self) -> SessionPolicy {
            SessionPolicy::new(ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap())
        }
    }

    let storage = nekos_storage::Storage::open_in_memory().await.unwrap();
    let rt = Runtime::new(Arc::new(DummyForkBackend), storage);
    let request = StructuredRequest {
        logical_context: None,
        name: "audit".into(),
        instructions: "shared instructions".into(),
        input: "".into(),
        schema: json!({"type": "object", "properties": {"ok": {"type": "boolean"}}}),
        options: CallOptions::default(),
    };
    let authority = Authority {
        session_id: "s1".into(),
        lane: "audit:a".into(),
        context_revision: 0,
        parent_turn_id: None,
        attempt_id: None,
        request_id: "r1".into(),
        committed_turn_ids: vec!["t1".into(), "t2".into()],
    };
    let mut ctx_a = LogicalContext::snapshot("".into(), Some(authority));
    ctx_a.prefix_scope = PrefixScope::Shared("review_full".into());
    ctx_a.compaction = CompactionPolicy::compact(40_000, 4).unwrap();
    ctx_a.fixed = vec![ModelContent::user_text("scene-a")];
    ctx_a.history = vec![
        HistoryEntry::user_text("t1", "first"),
        HistoryEntry::user_text("t2", "second"),
    ];
    ctx_a.required_from_entry_id = Some("t1".into());

    let mut ctx_b = ctx_a.clone();
    ctx_b.required_from_entry_id = Some("t2".into());

    let key_a = prefix_group_dedup_key(&rt, &request, &ctx_a).unwrap();
    let key_b = prefix_group_dedup_key(&rt, &request, &ctx_b).unwrap();
    assert_eq!(
        key_a, key_b,
        "different required_from_entry_id must deduplicate to the same fork base key"
    );

    let mut ctx_c = ctx_a.clone();
    ctx_c.fixed = vec![ModelContent::user_text("scene-b")];
    let key_c = prefix_group_dedup_key(&rt, &request, &ctx_c).unwrap();
    assert_ne!(
        key_a, key_c,
        "distinct fixed context must not share a prefix group"
    );
}

#[test]
fn wish_origin_matches_checks_ancestors_from_tail() {
    let origin = WishOrigin {
        root_session_id: "root-1".into(),
        origin_head: Some("t3".into()),
        player_character: "嘉祥".into(),
    };
    let chain = ["t1", "t2", "t3", "t4"];
    assert!(origin.matches("嘉祥", "root-1", chain.iter().copied()));
    assert!(!origin.matches("时雨", "root-1", chain.iter().copied()));
    assert!(!origin.matches("嘉祥", "root-2", chain.iter().copied()));
    assert!(!origin.matches("嘉祥", "root-1", ["t1", "t2"].iter().copied()));

    let initial_origin = WishOrigin {
        root_session_id: "root-1".into(),
        origin_head: None,
        player_character: "嘉祥".into(),
    };
    assert!(initial_origin.matches("嘉祥", "root-1", std::iter::empty()));
}
