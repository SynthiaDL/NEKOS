use super::support::{FakeReviewClient, FakeWriter, database, isolated_turn_prompts};
use crate::common::fixture_runtime;
use nekos::components::sessions::create_session;
use nekos::components::writing::persistence::writer_response;

#[tokio::test]
async fn inline_writer_skips_explicit_cache_and_replays_full_history() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2).inline();
    let histories = writer.histories.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(2),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();

    runtime
        .run_turn(&session.id, "第一轮", "inline-1")
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "第二轮", "inline-2")
        .await
        .unwrap();

    {
        let histories = histories.lock().unwrap();
        assert!(!histories[0].is_empty());
        assert_eq!(histories[1].len(), 3);
    }
    let attempts = storage.attempts(&session.id).await.unwrap();
    for attempt in attempts {
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert!(
            stages
                .iter()
                .all(|stage| !stage.stage.starts_with("cache_"))
        );
        assert!(
            stages
                .iter()
                .any(|stage| { stage.stage == "writer_draft" && stage.backend == "claude-code" })
        );
    }
}

#[tokio::test]
async fn committed_signature_is_stripped_from_storage_and_later_history() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2);
    let histories = writer.histories.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(2),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();

    let first = runtime
        .run_turn(&session.id, "第一轮", "signature-off-1")
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "第二轮", "signature-off-2")
        .await
        .unwrap();

    let stored = writer_response(&storage, &first.turn_id, "fake-writer")
        .await
        .unwrap()
        .unwrap();
    assert!(stored.parts[0].get("thoughtSignature").is_none());
    let histories = histories.lock().unwrap();
    assert_eq!(histories[1].len(), 3);
    assert!(histories[1][2].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn writer_component_context_is_independent_of_explicit_cache_capability() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let (_directory, storage) = database().await;
    let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
        .await
        .unwrap();
    let writer = FakeWriter::successful(2);
    let captured_inputs = writer.writes.clone();
    let histories = writer.histories.clone();
    let runtime = fixture_runtime(
        storage.clone(),
        writer,
        FakeReviewClient::passing(2),
        isolated_turn_prompts(&runtime_fixture),
    )
    .unwrap();

    let turn = runtime
        .run_turn(&session.id, "嘉祥：继续。", "cache-fallback")
        .await
        .unwrap();
    runtime
        .run_turn(&session.id, "嘉祥：再继续。", "cache-fallback-2")
        .await
        .unwrap();

    assert_eq!(turn.narrative, "巧克力：主人，欢迎回来！");
    {
        let inputs = captured_inputs.lock().unwrap();
        assert!(inputs[0].contains("## 本轮用户输入"));
        assert!(!inputs[0].contains("## 已提交对话记录"));
    }
    let attempt = storage.attempts(&session.id).await.unwrap().remove(0);
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert!(
        stages
            .iter()
            .all(|stage| !stage.stage.starts_with("cache_"))
    );
    let histories = histories.lock().unwrap();
    assert!(
        histories[0][0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("## 主控人物")
    );
    assert!(
        !histories[1][1].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("已提交对话记录\n\n（无）")
    );
    assert_eq!(histories[1].len(), 3);
    assert!(histories[1][2].parts[0].get("thoughtSignature").is_none());
}

#[tokio::test]
async fn draft_waits_for_its_registered_history_preparation() {
    use nekos_inference::types::{Invocation, ModelContent, OptionsChecked};
    use nekos_inference::{
        Backend, BackendFuture, BackendResponse, CacheStrategy, LogicalContext, SessionEvents,
        SessionPolicy, SessionSyncInput, SingleSessionTransport,
    };
    use std::sync::Arc;
    use tokio::sync::Notify;

    #[derive(Default)]
    struct Writer {
        fail_prewarm: bool,
        cleaned: std::sync::atomic::AtomicBool,
        started: Notify,
        release: Notify,
    }
    fn response() -> BackendResponse {
        let value = serde_json::json!({"narrative":"巧克力：主人，欢迎回来！"});
        BackendResponse {
            physical_input_tokens: None,
            response: Some(ModelContent::model_text(value.to_string())),
            output: super::support::output(value),
            handle: Some("prepared-writer".into()),
            sealed_prefix_count: None,
        }
    }
    impl SingleSessionTransport for Writer {
        fn prewarm_session<'a>(
            &'a self,
            _: &'a Invocation<OptionsChecked>,
            _: &'a LogicalContext,
            _: SessionSyncInput<'a>,
            events: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async {
                events.initialized("prepared-writer").await?;
                self.started.notify_one();
                self.release.notified().await;
                if self.fail_prewarm {
                    return Err(nekos_inference::Error::Incomplete(
                        "fixture history ACK failed".into(),
                    ));
                }
                Ok(response())
            })
        }
        fn generate_session<'a>(
            &'a self,
            _: &'a Invocation<OptionsChecked>,
            _: &'a LogicalContext,
            handle: Option<&'a str>,
            _: SessionSyncInput<'a>,
            _: &'a mut dyn SessionEvents,
        ) -> BackendFuture<'a, BackendResponse> {
            Box::pin(async move {
                if self.fail_prewarm {
                    assert!(handle.is_none());
                    assert!(self.cleaned.load(std::sync::atomic::Ordering::SeqCst));
                } else {
                    assert_eq!(handle, Some("prepared-writer"));
                }
                Ok(response())
            })
        }
    }
    impl Backend for Writer {
        fn cache_strategy(&self) -> CacheStrategy<'_> {
            CacheStrategy::SingleSessionOnly(self)
        }
        fn name(&self) -> &'static str {
            "fixture"
        }
        fn model(&self) -> &'static str {
            "writer"
        }
        fn identity(&self) -> String {
            "history-preparation".into()
        }
        fn policy(&self) -> SessionPolicy {
            SessionPolicy::new(
                nekos_inference::ContextLimitPolicy::new(512_000, 0.8, 0.9).unwrap(),
            )
        }
        fn close<'a>(&'a self, _: &'a str) -> BackendFuture<'a, ()> {
            Box::pin(async {
                self.cleaned
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            })
        }
    }
    let fixture = crate::common::RuntimeFixture::new();
    for fail_prewarm in [false, true] {
        let (_dir, storage) = database().await;
        let session = create_session(&storage, "2026-09-03T12:00:00+09:00", "嘉祥")
            .await
            .unwrap();
        let writer = Arc::new(Writer {
            fail_prewarm,
            ..Writer::default()
        });
        let runtime = Arc::new(
            fixture_runtime(
                storage.clone(),
                nekos_inference::InferenceClient::new(writer.clone(), storage),
                FakeReviewClient::passing(1),
                isolated_turn_prompts(&fixture),
            )
            .unwrap(),
        );
        let mut selected = runtime.open_foreground(&session.id).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let worker = runtime
            .prewarm_writer_draft(&mut selected)
            .await
            .unwrap()
            .unwrap();
        writer.started.notified().await;
        let reached_draft = Notify::new();
        let progress = |stage| {
            if stage == nekos::orchestrator::TurnProgress::DraftGeneration {
                reached_draft.notify_one();
            }
        };
        let turn = runtime.run_turn_in(&mut selected, "继续", "wait-for-writer", &progress, None);
        tokio::pin!(turn);
        tokio::select! {
            result = &mut turn => panic!("turn completed before writer preparation: {result:?}"),
            () = reached_draft.notified() => {}
        }
        writer.release.notify_one();
        turn.await.unwrap();
        assert_eq!(worker.await.is_err(), fail_prewarm);
    })
    .await
    .unwrap();
    }
}
