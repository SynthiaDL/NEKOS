//! A new business result uses unchanged inference and storage implementations.
mod common;
use nekos::Result;
use nekos_contracts::{
    Usage,
    persistence::{Boundary, CommitBatch, CommitReceipt, CommitStore, Document},
};
use nekos_inference::{
    Backend, BackendFuture, BackendResponse, CacheStrategy, HistoryEntry, InferenceClient,
    LogicalContext, SessionEvents, SessionSyncInput, SingleSessionTransport,
    types::{
        CallOptions, ModelContent, ModelMetrics, ModelOutput, StructuredClient, StructuredRequest,
        execute_typed,
    },
};
use nekos_storage::Error as StorageError;
use nekos_storage::Storage;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::Arc;

const MOOD: &str = "example.emotion-audit";
#[derive(Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
struct NewAuditResult {
    mood: String,
    evidence: Vec<String>,
}
struct ProbeBackend;
impl SingleSessionTransport for ProbeBackend {
    fn generate_session<'a>(
        &'a self,
        _request: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _context: &'a LogicalContext,
        _handle: Option<&'a str>,
        _sync: SessionSyncInput<'a>,
        _events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async {
            Ok(BackendResponse {
                sealed_prefix_count: None,
                physical_input_tokens: None,
                handle: None,
                output: ModelOutput {
                    value: json!({"mood":"curious","evidence":["asked a question"]}),
                    usage: Usage {
                        input_tokens: 12,
                        ..Usage::ZERO
                    },
                    metrics: ModelMetrics {
                        request_attempts: 1,
                        ..Default::default()
                    },
                    input: None,
                    context: (),
                },
                response: Some(ModelContent {
                    role: "model".into(),
                    parts: vec![
                        json!({"text":"native result","thoughtSignature":"opaque-signature","providerExtension":42}),
                    ],
                }),
            })
        })
    }

    fn prewarm_session<'a>(
        &'a self,
        _request: &'a nekos_inference::types::Invocation<nekos_inference::types::OptionsChecked>,
        _context: &'a LogicalContext,
        _sync: SessionSyncInput<'a>,
        _events: &'a mut dyn SessionEvents,
    ) -> BackendFuture<'a, BackendResponse> {
        Box::pin(async { unreachable!("prewarm not used") })
    }
}
impl Backend for ProbeBackend {
    fn cache_strategy(&self) -> CacheStrategy<'_> {
        CacheStrategy::SingleSessionOnly(self)
    }
    fn name(&self) -> &'static str {
        "contract-probe"
    }
    fn model(&self) -> &'static str {
        "probe"
    }
    fn policy(&self) -> nekos_inference::SessionPolicy {
        nekos_inference::SessionPolicy::new(
            nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
        )
    }
    fn identity(&self) -> String {
        "probe-v1".into()
    }
}
fn request() -> StructuredRequest {
    StructuredRequest {
        logical_context: None,
        name: "new_emotion_audit".into(),
        instructions: "Classify the supplied interaction.".into(),
        input: "asked a question".into(),
        schema: serde_json::to_value(schemars::schema_for!(NewAuditResult)).unwrap(),
        options: CallOptions::default(),
    }
}
fn batch(boundary: &Boundary, id: &str, sequence: u64, documents: Vec<Document>) -> CommitBatch {
    CommitBatch {
        expected: boundary.clone(),
        turn_id: id.into(),
        request_id: format!("request-{id}"),
        attempt_id: format!("attempt-{id}"),
        turn_sequence: sequence,
        user_input: "input".into(),
        end_time: "2026-10-01T12:00:00Z".into(),
        usage: vec![],
        documents,
    }
}
fn mood(value: &str) -> Document {
    Document::encode(
        MOOD,
        1,
        &NewAuditResult {
            mood: value.into(),
            evidence: vec![],
        },
    )
    .unwrap()
}
async fn read_mood(store: &impl CommitStore, boundary: &Boundary) -> Option<String> {
    store
        .document_at(boundary, MOOD)
        .await
        .unwrap()
        .map(|d| d.decode::<NewAuditResult>(1).unwrap().mood)
}
// The component is generic over stable interfaces, not the SQLite or backend implementations.
async fn run_new_component(
    store: &impl CommitStore,
    inference: &dyn StructuredClient,
    boundary: &Boundary,
) -> Result<CommitReceipt> {
    let result = execute_typed::<NewAuditResult>(inference, request()).await?;
    assert_eq!(result.usage.input_tokens, 12);
    assert_eq!(
        result.context.unwrap().parts[0]["thoughtSignature"],
        "opaque-signature"
    );
    store
        .commit_batch(batch(
            boundary,
            "component",
            1,
            vec![Document::encode(MOOD, 1, &result.value)?],
        ))
        .await
        .map_err(Into::into)
}
#[tokio::test]
async fn arbitrary_component_schema_and_receipt_use_the_same_inference_and_commit_ports() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::open(dir.path().join("store.db")).await.unwrap();
    let session = store
        .create_session_with_documents("2026-10-01T12:00:00Z", "player", vec![])
        .await
        .unwrap();
    let boundary = store.boundary(&session.id).await.unwrap();
    let inference = nekos_inference::types::ConfiguredClient::new(
        InferenceClient::new(Arc::new(ProbeBackend), store.clone()),
        CallOptions {
            reasoning_effort: Some("high".into()),
            ..CallOptions::default()
        },
    );
    let receipt = run_new_component(&store, &inference, &boundary)
        .await
        .unwrap();
    assert!(receipt.inserted);
    assert_eq!(
        read_mood(&store, &store.boundary(&session.id).await.unwrap())
            .await
            .as_deref(),
        Some("curious")
    );
    // Repeated request IDs cannot replace a previously committed component document.
    let duplicate = store
        .commit_batch(batch(&boundary, "component", 1, vec![mood("different")]))
        .await
        .unwrap();
    assert!(!duplicate.inserted);
    assert_eq!(duplicate.turn.id, receipt.turn.id);
    assert_eq!(
        read_mood(&store, &store.boundary(&session.id).await.unwrap())
            .await
            .as_deref(),
        Some("curious")
    );
}
#[tokio::test]
async fn documents_follow_pinned_history_and_forks_including_sparse_updates_and_tombstones() {
    let dir = tempfile::tempdir().unwrap();
    let store = Storage::open(dir.path().join("store.db")).await.unwrap();
    let session = store
        .create_session_with_documents("2026-10-01T12:00:00Z", "player", vec![mood("initial")])
        .await
        .unwrap();
    let initial = store.boundary(&session.id).await.unwrap();
    store
        .commit_batch(batch(&initial, "one", 1, vec![mood("calm")]))
        .await
        .unwrap();
    let one = store.boundary(&session.id).await.unwrap();
    store
        .commit_batch(batch(&one, "two", 2, vec![mood("angry")]))
        .await
        .unwrap();
    let two = store.boundary(&session.id).await.unwrap();
    let fork = store.fork_before(&session.id, "two").await.unwrap();
    assert_eq!(
        fork.fork_origin,
        Some(nekos_contracts::persistence::ForkOrigin {
            session_id: session.id.clone(),
            head: Some("one".into())
        })
    );
    let fork_boundary = store.boundary(&fork.id).await.unwrap();
    assert_eq!(
        read_mood(&store, &initial).await.as_deref(),
        Some("initial")
    );
    assert_eq!(read_mood(&store, &one).await.as_deref(), Some("calm"));
    assert_eq!(read_mood(&store, &two).await.as_deref(), Some("angry"));
    assert_eq!(
        read_mood(&store, &fork_boundary).await.as_deref(),
        Some("calm")
    );
    store
        .commit_batch(batch(&fork_boundary, "fork-two", 2, vec![mood("cheerful")]))
        .await
        .unwrap();
    assert_eq!(
        read_mood(&store, &store.boundary(&fork.id).await.unwrap())
            .await
            .as_deref(),
        Some("cheerful")
    );
    assert_eq!(read_mood(&store, &two).await.as_deref(), Some("angry"));
    let invalid = Boundary {
        head: Some("fork-two".into()),
        ..two.clone()
    };
    assert!(matches!(
        store.document_at(&invalid, MOOD).await,
        Err(StorageError::TurnNotFound(_))
    ));
    store
        .commit_batch(batch(&two, "three", 3, vec![]))
        .await
        .unwrap();
    let three = store.boundary(&session.id).await.unwrap();
    assert_eq!(read_mood(&store, &three).await.as_deref(), Some("angry"));
    store
        .commit_batch(batch(
            &three,
            "four",
            4,
            vec![Document::deleted(MOOD).unwrap()],
        ))
        .await
        .unwrap();
    assert!(
        read_mood(&store, &store.boundary(&session.id).await.unwrap())
            .await
            .is_none()
    );
    assert_eq!(read_mood(&store, &three).await.as_deref(), Some("angry"));
    let empty_fork = store.fork_before(&session.id, "one").await.unwrap();
    assert_eq!(
        empty_fork.fork_origin,
        Some(nekos_contracts::persistence::ForkOrigin {
            session_id: session.id.clone(),
            head: None
        })
    );
    assert_eq!(
        read_mood(&store, &store.boundary(&empty_fork.id).await.unwrap())
            .await
            .as_deref(),
        Some("initial")
    );
}
#[tokio::test]
async fn commit_conflicts_and_partial_write_failures_leave_all_component_documents_uncommitted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.db");
    let store = Storage::open(&path).await.unwrap();
    let session = store
        .create_session_with_documents("2026-10-01T12:00:00Z", "player", vec![])
        .await
        .unwrap();
    let initial = store.boundary(&session.id).await.unwrap();
    store
        .commit_batch(batch(&initial, "one", 1, vec![mood("calm")]))
        .await
        .unwrap();
    assert!(matches!(
        store
            .commit_batch(batch(&initial, "stale", 1, vec![mood("wrong")]))
            .await,
        Err(StorageError::ConcurrentTurnConflict)
    ));
    assert!(store.turn("stale").await.is_err());
    let boundary = store.boundary(&session.id).await.unwrap();
    let db = tokio_rusqlite::rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TRIGGER fail_component BEFORE INSERT ON commit_documents WHEN NEW.kind='example.fail' BEGIN SELECT RAISE(ABORT,'injected component failure'); END;").unwrap();
    let rejected = Document::encode("example.fail", 1, &json!({"value":1})).unwrap();
    assert!(
        store
            .commit_batch(batch(&boundary, "failed", 2, vec![mood("wrong"), rejected]))
            .await
            .is_err()
    );
    assert!(store.turn("failed").await.is_err());
    assert_eq!(store.boundary(&session.id).await.unwrap(), boundary);
    assert!(
        store
            .documents_at_turns(&["failed".into()], MOOD)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(read_mood(&store, &boundary).await.as_deref(), Some("calm"));
    // A same-head context edit also invalidates an old expected boundary.
    store
        .set_player_character(&session.id, "new player")
        .await
        .unwrap();
    assert!(matches!(
        store
            .commit_batch(batch(&boundary, "old-context", 2, vec![mood("wrong")]))
            .await,
        Err(StorageError::ConcurrentTurnConflict)
    ));
}

#[tokio::test]
async fn non_writer_components_get_native_receipts_and_history_from_each_cli_backend() {
    use nekos_test_fakes::{ControlSpec, FakeBackend, FakeCliFixture, TurnControl};
    let control = ControlSpec {
        default_turn: TurnControl {
            response_override: Some(json!({"greeting": "hello"})),
            ..Default::default()
        },
        ..Default::default()
    };
    let agy_fixture = FakeCliFixture::new(FakeBackend::Antigravity, &control);
    let claude_fixture = FakeCliFixture::new(FakeBackend::Claude, &control);
    let cli_environment_1 =
        crate::common::CliEnvironmentFixture::new(agy_fixture.binary_string(), "antigravity");
    let cli_environment_0 =
        crate::common::CliEnvironmentFixture::new(claude_fixture.binary_string(), "claude-code");
    #[derive(Deserialize, JsonSchema)]
    struct Greeting {
        greeting: String,
    }
    let backends: Vec<Arc<dyn Backend>> = vec![
        Arc::new(
            nekos_inference::backends::claude_code::ClaudeTransport::new(
                cli_environment_0.prepared(),
                "model".into(),
                "low".into(),
                nekos_inference::ContextLimitPolicy::new(128_000, 0.8, 0.9).unwrap(),
            )
            .unwrap(),
        ),
        Arc::new(
            nekos_inference::backends::antigravity::AntigravityTransport::new(
                cli_environment_1.prepared(),
                "model".into(),
                "low".into(),
                nekos_inference::ContextLimitPolicy::new(256_000, 0.8, 0.9).unwrap(),
            )
            .unwrap(),
        ),
    ];
    let storage = Storage::open_in_memory().await.unwrap();
    for backend in backends {
        let client = InferenceClient::new(backend, storage.clone());
        let mut request = request();
        request.name = "greeting_component".into();
        request.schema = serde_json::to_value(schemars::schema_for!(Greeting)).unwrap();
        let mut context = LogicalContext::snapshot(request.input.clone(), None);
        context.kind = nekos_inference::ContextKind::History;
        context.history = vec![
            HistoryEntry::new(
                "turn-1",
                vec![
                    ModelContent::user_text("previous question"),
                    ModelContent::model_text("previous answer"),
                ],
            ),
        ];
        request.logical_context = Some(context);
        let output = execute_typed::<Greeting>(&client, request).await.unwrap();
        assert_eq!(output.value.greeting, "hello");
        let receipt = output
            .context
            .expect("native receipts are available outside the Writer role");
        assert!(receipt.parts[0]["text"].as_str().unwrap().contains("hello"));
        assert!(output.usage.input_tokens > 0);
    }
}

#[tokio::test]
async fn derived_caches_are_namespaced_and_can_be_invalidated_without_changing_committed_state() {
    use std::collections::BTreeMap;
    let directory = tempfile::tempdir().unwrap();
    let store = Storage::open(directory.path().join("cache.db"))
        .await
        .unwrap();
    store
        .cache_documents(
            "component-a/v1",
            &BTreeMap::from([("same-key".into(), mood("a"))]),
        )
        .await
        .unwrap();
    store
        .cache_documents(
            "component-b/v1",
            &BTreeMap::from([("same-key".into(), mood("b"))]),
        )
        .await
        .unwrap();
    let keys = vec!["same-key".into()];
    assert_eq!(
        store
            .cached_documents("component-a/v1", &keys)
            .await
            .unwrap()["same-key"]
            .decode::<NewAuditResult>(1)
            .unwrap()
            .mood,
        "a"
    );
    store
        .cache_documents(
            "component-a/v1",
            &BTreeMap::from([("same-key".into(), Document::deleted(MOOD).unwrap())]),
        )
        .await
        .unwrap();
    assert!(
        store
            .cached_documents("component-a/v1", &keys)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .cached_documents("component-b/v1", &keys)
            .await
            .unwrap()["same-key"]
            .decode::<NewAuditResult>(1)
            .unwrap()
            .mood,
        "b"
    );
}

#[tokio::test]
async fn exact_document_reads_cross_batch_limits_without_reading_other_components_or_turns() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("batch.db");
    let store = Storage::open(&path).await.unwrap();
    let session = store
        .create_session_with_documents("2026-10-01T12:00:00Z", "player", vec![])
        .await
        .unwrap();
    let mut db = tokio_rusqlite::rusqlite::Connection::open(path).unwrap();
    let tx = db.transaction().unwrap();
    for index in 0..502 {
        tx.execute("INSERT INTO turns(id,session_id,request_id,turn_sequence,user_input,end_time,usage_json) VALUES(?1,?2,?1,?3,'','2026-10-01T12:00:00Z','[]')",tokio_rusqlite::rusqlite::params![index.to_string(),session.id,index+1]).unwrap();
        let kind = if index == 0 {
            "different-component"
        } else {
            MOOD
        };
        let payload = if index == 501 {
            "unselected-invalid-json".into()
        } else {
            serde_json::to_string(&json!({"mood":index.to_string(),"evidence":[]})).unwrap()
        };
        tx.execute(
            "INSERT INTO commit_documents VALUES(?1,?2,1,?3)",
            tokio_rusqlite::rusqlite::params![index.to_string(), kind, payload],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let mut selected = (0..501).rev().map(|i| i.to_string()).collect::<Vec<_>>();
    selected.push("missing".into());
    let documents = store.documents_at_turns(&selected, MOOD).await.unwrap();
    assert_eq!(documents.len(), 500);
    assert!(!documents.contains_key("0"));
    assert!(!documents.contains_key("501"));
    assert!(!documents.contains_key("missing"));
    assert_eq!(
        documents["500"].decode::<NewAuditResult>(1).unwrap().mood,
        "500"
    );
    assert!(
        store
            .documents_at_turns(&[], MOOD)
            .await
            .unwrap()
            .is_empty()
    );
}
