use super::*;
use std::sync::OnceLock;
use tokio::sync::{Barrier, Notify};
#[path = "../support/adv_portraits.rs"]
mod portraits;

struct Studio {
    stage: &'static str,
    calls: Arc<AtomicUsize>,
    meet: Arc<Barrier>,
    answers: Vec<Value>,
    pause: Option<Arc<Notify>>,
}
impl StructuredClient for Studio {
    fn backend_name(&self) -> &'static str {
        "antigravity"
    }
    fn model_name(&self) -> &'static str {
        "fixture-studio"
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        assert_eq!(request.name, self.stage);
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            self.meet.wait().await;
            if let Some(paused) = &self.pause {
                paused.notify_one();
                return std::future::pending().await;
            }
            Ok(output(self.answers[call].clone()))
        })
    }
}

fn binding(
    dir: &std::path::Path,
    scenes: Vec<Value>,
    directions: Vec<Value>,
    failure: Failure,
    pause: Option<Arc<Notify>>,
) -> (Binding<Box<dyn StructuredClient>>, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let meet = Arc::new(Barrier::new(2));
    let scene = Studio {
        stage: "adv_selection",
        calls: Arc::new(AtomicUsize::new(0)),
        meet: meet.clone(),
        answers: scenes,
        pause: None,
    };
    let director = Studio {
        stage: "adv_direction",
        calls: calls.clone(),
        meet,
        answers: directions,
        pause,
    };
    let binding = Settings::new("scene".into(), Failure::Abort)
        .bind(Box::new(scene) as Box<dyn StructuredClient>)
        .unwrap()
        .with_direction(
            Box::new(director),
            "direct".into(),
            failure,
            portraits::install(dir, &crate::common::catalog_fixture::catalog()),
        )
        .unwrap();
    (binding, calls)
}

struct Limited {
    input: Arc<OnceLock<String>>,
    provider_rejection: bool,
}

impl StructuredClient for Limited {
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn model_name(&self) -> &'static str {
        "review"
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        let input = request.input.text();
        self.input.set(input.to_string()).expect("exactly one call");
        let error = if self.provider_rejection {
            nekos_inference::Error::ContextLimit(Box::new(
                nekos_inference::ContextLimitError::provider_reported(
                    self.backend_name(),
                    self.model_name(),
                    None,
                    "maximum context length",
                ),
            ))
        } else {
            crate::support::rejected_context(&input, 91)
        };
        Box::pin(async move { Err(error) })
    }
}

#[tokio::test]
async fn adv_context_limits_retain_one_receipt_and_input_on_abort_and_neutral() {
    let (dir, db) = database().await;
    let portraits = portraits::install(dir.path(), &crate::common::catalog_fixture::catalog());
    for (direction, stage) in [(false, "adv_selection"), (true, "adv_direction")] {
        for failure in [Failure::Abort, Failure::Neutral] {
            for provider_rejection in [false, true] {
                let id = create(&db).await;
                let input = Arc::new(OnceLock::new());
                let client: Box<dyn StructuredClient> = Box::new(Limited {
                    input: input.clone(),
                    provider_rejection,
                });
                let binding = if direction {
                    camera(Failure::Abort, vec![json!({"changes":[]})], None)
                        .0
                        .with_direction(client, "direct".into(), failure, portraits.clone())
                        .unwrap()
                } else {
                    Settings::new("scene".into(), failure).bind(client).unwrap()
                };
                let runtime = fixture_runtime_with_adv(
                    db.clone(),
                    FakeWriter::successful(1),
                    FakeReviewClient::passing(1),
                    isolated_turn_prompts(),
                    Some(binding),
                )
                .unwrap();
                let result = runtime.run_turn(&id, "测试画面", "limit").await;
                let attempt = db.attempts(&id).await.unwrap().remove(0);
                let stages = db.stages(&attempt.id).await.unwrap();
                let limits = stages
                    .iter()
                    .filter(|s| s.stage == "context_limit_exceeded")
                    .collect::<Vec<_>>();
                assert_eq!(limits.len(), 1, "{stage}, {failure:?}");
                let payload: Value = serde_json::from_str(&limits[0].output).unwrap();
                assert_eq!(payload["stage"], stage);
                let error_stage = format!("{stage}_error");
                let calls = stages
                    .iter()
                    .filter(|s| s.stage == stage || s.stage == error_stage)
                    .collect::<Vec<_>>();
                assert_eq!(calls.len(), 1, "{stage}, {failure:?}");
                let call = calls[0];
                assert_eq!(call.input.as_ref().unwrap(), input.get().unwrap());
                if provider_rejection {
                    assert_eq!(call.stage, error_stage);
                    assert_eq!(call.usage, nekos_contracts::Usage::ZERO);
                    assert_eq!(payload["source"], "provider_reported");
                } else {
                    assert_eq!(call.stage, stage);
                    assert_eq!(call.usage.total_tokens, 96);
                    assert_eq!(call.usage.cached_input_tokens, 5);
                    assert_eq!(call.physical_input_tokens, Some(91));
                    assert_eq!(call.duration_ms, 7);
                    assert_eq!(payload["source"], "policy_threshold");
                }
                match failure {
                    Failure::Abort => {
                        let error = result.unwrap_err();
                        let limit = nekos::orchestrator::find_context_limit_error(&error).unwrap();
                        assert_eq!(limit.recorded_attempt.as_ref(), Some(&attempt.id));
                        assert!(limit.stage_record.is_none());
                        assert!(db.history(&id).await.unwrap().is_empty());
                        assert_eq!(attempt.status.as_str(), "failed");
                    }
                    Failure::Neutral => {
                        let snapshot = runtime.session_snapshot(&id).await.unwrap();
                        let track = snapshot.adv.get(&result.unwrap().turn_id).unwrap();
                        assert_eq!(track.backgrounds().is_some(), direction);
                        assert!(track.frames().is_none());
                        assert_eq!(attempt.status.as_str(), "completed");
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn adv_neutral_cannot_hide_context_diagnostic_storage_failure() {
    let (dir, db) = database().await;
    let id = create(&db).await;
    tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3"))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER fail_diag BEFORE INSERT ON generation_stages
             WHEN NEW.stage = 'context_limit_exceeded'
             BEGIN SELECT RAISE(ABORT, 'injected ADV diagnostic failure'); END;",
        )
        .unwrap();
    let client: Box<dyn StructuredClient> = Box::new(Limited {
        input: Arc::new(OnceLock::new()),
        provider_rejection: false,
    });
    let runtime = fixture_runtime_with_adv(
        db.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(
            Settings::new("scene".into(), Failure::Neutral)
                .bind(client)
                .unwrap(),
        ),
    )
    .unwrap();
    let error = runtime.run_turn(&id, "", "diag").await.unwrap_err();
    assert!(format!("{error:#}").contains("injected ADV diagnostic failure"));
    assert!(db.history(&id).await.unwrap().is_empty());
    let attempt = db.attempts(&id).await.unwrap().remove(0);
    assert_eq!(attempt.status.as_str(), "failed");
    let stages = db.stages(&attempt.id).await.unwrap();
    assert_eq!(
        stages.iter().filter(|s| s.stage == "adv_selection").count(),
        1
    );
}

#[tokio::test]
async fn parallel_direction_only_uses_visible_pages_replays_on_fork_and_bills_once() {
    let (dir, db) = database().await;
    let id = create(&db).await;
    let (binding, calls) = binding(
        dir.path(),
        vec![json!({"changes":[]}); 3],
        vec![
            json!({
                "edits":[{"p":2,"op":"cut","who":["巧克力","香草"]},{"p":3,"op":"look","who":["香草"]}],
                "expressions":[
                    {"p":4,"who":"巧克力","target":"smile","phrase":null},
                    {"p":4,"who":"香草","target":"surprise","phrase":"给香草的"}
                ]
            }),
            json!({
                "edits":[{"p":1,"op":"out","who":["巧克力"]}],
                "expressions":[{"p":1,"who":"香草","target":"sad","phrase":null}]
            }),
            json!({"edits":[{"p":1,"op":"near","who":["香草"]}],"expressions":[]}),
        ],
        Failure::Abort,
        None,
    );
    let writer = FakeWriter::new(
        [
            "[巧克力和香草站在一起。]\n红豆：*从门外喊*早。\n巧克力：*笑*这盒饼干🍪是给香草的！",
            "[巧克力走了。]",
            "香草：*问*嗯？",
        ]
        .map(|s| Ok(draft(s)))
        .into(),
    );
    let runtime = fixture_runtime_with_adv(
        db.clone(),
        writer,
        FakeReviewClient::passing(3),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let first = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        runtime.run_turn_with_progress(&id, "早", "one", &|p| tx.send(p).unwrap()),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(std::iter::from_fn(|| rx.try_recv().ok()).any(|p| p == TurnProgress::AdvDirection));
    let cold = runtime.session_snapshot(&id).await.unwrap();
    let track = cold.adv.get(&first.turn_id).unwrap();
    let frames = json!(track.frames());
    assert_eq!(frames[0]["actors"], json!([]));
    assert_eq!(
        frames[2]["actors"][1],
        json!({"id":"vanilla","x":69,"focus":true,"expression":{"initial":"neutral","after":null}})
    );
    assert_eq!(frames[2]["actors"][0]["focus"], false);
    assert_eq!(
        frames[3]["actors"],
        json!([
            {"id":"chocola","x":31,"focus":true,"expression":{"initial":"smile","after":null}},
            {"id":"vanilla","x":69,"focus":true,"expression":{
                "initial":"neutral","after":{"target":"surprise","phrase":"给香草的"}
            }}
        ])
    );
    assert_eq!(frames[3]["cue"], "hold");
    let stages = db
        .stages(&db.attempts(&id).await.unwrap()[0].id)
        .await
        .unwrap();
    let stage = stages.iter().find(|s| s.stage == "adv_direction").unwrap();
    let input: Value = serde_json::from_str(stage.input.as_ref().unwrap()).unwrap();
    assert_eq!(input["pages"][0], json!([1, "早"]));
    assert_eq!(input["input_pages"], 1);
    assert_eq!(input["speakers"], json!([null, null, "红豆", "巧克力"]));
    assert_eq!(input["previous_expressions"], json!({}));
    assert_eq!(
        input["expressions"],
        json!({"neutral":"neutral","labels":{"neutral":"平常","smile":"微笑","surprise":"惊讶","sad":"难过"},"overrides":{}})
    );
    assert_eq!(input.as_object().unwrap().len(), 9);
    assert_eq!(
        (
            stage.duration_ms,
            stage.usage.cached_input_tokens,
            stage.usage.visible_output_tokens
        ),
        (7, 5, 4)
    );
    assert_eq!(
        runtime
            .run_turn(&id, "ignored", "one")
            .await
            .unwrap()
            .turn_id,
        first.turn_id
    );
    let other = runtime.run_turn(&id, "", "two").await.unwrap();
    let root = runtime.session_snapshot(&id).await.unwrap();
    let changed = json!(root.adv.get(&other.turn_id).unwrap().frames());
    assert_eq!(changed[0]["actors"][0]["expression"]["initial"], "sad");
    let fork = sessions::fork_at_validating_planning(&db, &id, Some(&first.turn_id))
        .await
        .unwrap();
    let new = runtime.run_turn(&fork.id, "", "branch").await.unwrap();
    let branch = runtime.session_snapshot(&fork.id).await.unwrap();
    assert!(branch.adv.get(&other.turn_id).is_none());
    let frames = json!(branch.adv.get(&new.turn_id).unwrap().frames());
    assert_eq!(frames[0]["camera"], "near");
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({"initial":"surprise","after":null})
    );
    let stages = db
        .stages(&db.attempts(&fork.id).await.unwrap()[0].id)
        .await
        .unwrap();
    let req = stages.iter().find(|s| s.stage == "adv_direction").unwrap();
    let data: Value = serde_json::from_str(req.input.as_ref().unwrap()).unwrap();
    assert_eq!(data["previous"], json!(["巧克力", "香草"]));
    assert_eq!(
        data["previous_expressions"],
        json!({"巧克力":"smile","香草":"surprise"})
    );
    assert_eq!(data["pages"], json!([[1, "香草：*问*嗯？"]]));
    assert!(!data.to_string().contains("给香草的"));
    for stage in stages.iter().filter(|s| s.stage != "adv_direction") {
        let input = stage.input.as_deref().unwrap_or_default();
        assert!(!input.contains("previous_expressions"), "{}", stage.stage);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    drop(runtime);
    drop(db);
    let report = nekos_storage_migrate::audit(dir.path().join("world.sqlite3")).unwrap();
    assert!(report.issues.is_empty(), "{report:?}");
}

#[tokio::test]
async fn invalid_expressions_keep_shots_but_room_and_viewpoint_reset_faces() {
    let (dir, db) = database().await;
    let id = create(&db).await;
    let cut = json!({"p":1,"op":"cut","who":["巧克力"]});
    let (binding, calls) = binding(
        dir.path(),
        vec![
            json!({"changes":[]}),
            json!({"changes":[{"page":1,"background":"living-dawn"}]}),
            json!({"changes":[{"page":1,"background":"shop-day"}]}),
            json!({"changes":[]}),
        ],
        vec![
            json!({"edits":[cut],"expressions":[{"p":1,"who":"巧克力","target":"smile","phrase":null}]}),
            json!({
                "edits":[{"p":1,"op":"near","who":["巧克力"]}],
                "expressions":[
                    {"p":1,"who":"巧克力","target":"surprise","phrase":null},
                    {"p":1,"who":"香草","target":"sad","phrase":null}
                ]
            }),
            json!({"edits":[cut],"expressions":[{"p":1,"who":"巧克力","target":"sad","phrase":"欢迎回来"}]}),
            json!({"edits":[cut],"expressions":[]}),
        ],
        Failure::Abort,
        None,
    );
    let runtime = fixture_runtime_with_adv(
        db.clone(),
        FakeWriter::successful(4),
        FakeReviewClient::passing(4),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    runtime.run_turn(&id, "", "start").await.unwrap();
    let invalid = runtime.run_turn(&id, "", "invalid").await.unwrap();
    let moved = runtime.run_turn(&id, "", "move").await.unwrap();
    let mut active = runtime.open_foreground(&id).unwrap();
    runtime
        .set_foreground_player(&mut active, "香草")
        .await
        .unwrap();
    let switched = runtime
        .run_turn_in(&mut active, "", "switch", &|_| {}, None)
        .await
        .unwrap()
        .turn;
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    let track = snapshot.adv.get(&invalid.turn_id).unwrap();
    assert_eq!(track.backgrounds().unwrap(), [Some("/adv/living-dawn.png")]);
    let frames = json!(track.frames());
    assert_eq!(frames[0]["camera"], "near");
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({"initial":"smile","after":null})
    );
    let frames = json!(snapshot.adv.get(&moved.turn_id).unwrap().frames());
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({
            "initial":"neutral","after":{"phrase":"欢迎回来","target":"sad"}
        })
    );
    let frames = json!(snapshot.adv.get(&switched.turn_id).unwrap().frames());
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({"initial":"neutral","after":null})
    );

    let attempts = db.attempts(&id).await.unwrap();
    let attempt = |name: &str| &attempts.iter().find(|a| a.request_id == name).unwrap().id;
    let stages = db.stages(attempt("invalid")).await.unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "adv_expression_validation" && s.output.contains("表情"))
    );
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "adv_decision" && s.output.contains("表情指令未采用"))
    );
    assert!(!stages.iter().any(|s| s.stage == "adv_direction_validation"));
    let stages = db.stages(attempt("switch")).await.unwrap();
    let req = stages.iter().find(|s| s.stage == "adv_direction").unwrap();
    let input: Value = serde_json::from_str(req.input.as_ref().unwrap()).unwrap();
    assert_eq!(input["viewpoint"], "香草");
    assert_eq!(input["previous"], json!([]));
    assert_eq!(input["previous_expressions"], json!({}));
    assert!(!input["actors"].as_array().unwrap().contains(&json!("香草")));
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn bad_direction_cannot_erase_valid_background_and_cancellation_never_commits() {
    let (dir, db) = database().await;
    let id = create(&db).await;
    let (bad, _) = binding(
        dir.path(),
        vec![json!({"changes":[{"page":1,"background":"shop-day"}]})],
        vec![json!({"edits":[{"p":33,"op":"in","who":["红豆"]}],"expressions":[]})],
        Failure::Neutral,
        None,
    );
    let make = |v| {
        fixture_runtime_with_adv(
            db.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(),
            Some(v),
        )
        .unwrap()
    };
    let runtime = make(bad);
    let first = runtime.run_turn(&id, "", "first").await.unwrap();
    let snap = runtime.session_snapshot(&id).await.unwrap();
    let track = snap.adv.get(&first.turn_id).unwrap();
    assert!(track.frames().is_none());
    assert!(track.summary().contains("立绘分镜不可用"));
    assert_eq!(
        track.backgrounds().unwrap(),
        vec![Some("/adv/shop-day.png")]
    );
    let stages = db
        .stages(&db.attempts(&id).await.unwrap()[0].id)
        .await
        .unwrap();
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "adv_direction_validation" && s.output.contains("分镜页码"))
    );
    let (strict, _) = binding(
        dir.path(),
        vec![json!({"changes":[]})],
        vec![json!({"edits":[{"p":1,"op":"lift","who":["红豆"]}],"expressions":[]})],
        Failure::Abort,
        None,
    );
    assert!(
        make(strict)
            .run_turn(&id, "", "abort")
            .await
            .unwrap_err()
            .to_string()
            .contains("反应")
    );
    let started = Arc::new(Notify::new());
    let (blocked, _) = binding(
        dir.path(),
        vec![json!({"changes":[]})],
        vec![],
        Failure::Neutral,
        Some(started.clone()),
    );
    let runtime = make(blocked);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let turn = runtime.run_turn_cancellable(&id, "", "cancel", &|_| {}, Some(rx));
    let (res, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(turn, async {
            started.notified().await;
            tx.send(()).unwrap();
        })
    })
    .await
    .unwrap();
    assert!(res.unwrap_err().is::<TurnCancelled>());
    assert_eq!(db.history(&id).await.unwrap().len(), 1);
}
