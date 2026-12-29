use super::*;
use std::sync::OnceLock;
use tokio::sync::{Barrier, Notify};
#[path = "adv_concurrency.rs"]
mod concurrency;
#[path = "../support/adv_portraits.rs"]
mod portraits;

struct Studio {
    stage: &'static str,
    calls: Arc<AtomicUsize>,
    meet: Arc<Barrier>,
    answers: Vec<Value>,
    pause: Option<Arc<Notify>>,
    schema: OnceLock<Value>,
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
        assert_eq!(
            request.logical_context.as_ref().unwrap().input.text(),
            request.input.text()
        );
        assert_eq!(
            self.schema.get_or_init(|| request.schema.clone()),
            &request.schema
        );
        let input: Value = serde_json::from_str(&request.input.text()).unwrap();
        let initial = input.get("protocol_correction").is_none();
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if initial {
                tokio::time::timeout(std::time::Duration::from_secs(5), self.meet.wait())
                    .await
                    .expect("scene and direction must start in parallel");
            }
            if let Some(paused) = &self.pause
                && call == self.answers.len()
            {
                paused.notify_one();
                return std::future::pending().await;
            }
            Ok(output(self.answers[call].clone()))
        })
    }
}

fn bind_pair(
    dir: &std::path::Path,
    background: impl StructuredClient + 'static,
    foreground: impl StructuredClient + 'static,
) -> Binding<Box<dyn StructuredClient>> {
    Settings::new("scene".into(), repair("fix background"))
        .bind(Box::new(background) as Box<dyn StructuredClient>)
        .unwrap()
        .with_direction(
            std::num::NonZeroUsize::new(2).unwrap(),
            Box::new(foreground),
            "direct".into(),
            repair("fix direction"),
            portraits::install(dir, &crate::common::catalog_fixture::catalog()),
        )
        .unwrap()
}

fn assert_billed_receipts(dir: &std::path::Path, turn_id: &str, stages: &[GenerationStage]) {
    let connection = tokio_rusqlite::rusqlite::Connection::open(dir.join("world.sqlite3")).unwrap();
    let billed: String = connection
        .query_row(
            "SELECT usage_json FROM turns WHERE id=?1",
            [turn_id],
            |row| row.get(0),
        )
        .unwrap();
    let usage: Vec<nekos_contracts::Usage> = serde_json::from_str(&billed).unwrap();
    let receipts = stages
        .iter()
        .filter(|s| s.usage.total_tokens > 0)
        .map(|s| &s.usage)
        .collect::<Vec<_>>();
    assert_eq!(usage.iter().collect::<Vec<_>>(), receipts);
}

fn binding(
    dir: &std::path::Path,
    scenes: Vec<Value>,
    directions: Vec<Value>,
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
        schema: OnceLock::new(),
    };
    let director = Studio {
        stage: "adv_direction",
        calls: calls.clone(),
        meet,
        answers: directions,
        pause,
        schema: OnceLock::new(),
    };
    let binding = bind_pair(dir, scene, director);
    (binding, calls)
}

struct Limited {
    input: Arc<OnceLock<String>>,
    provider_rejection: bool,
    started: Option<Arc<Notify>>,
    wait: Option<Arc<Notify>>,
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
        let started = self.started.clone();
        let wait = self.wait.clone();
        Box::pin(async move {
            if let Some(started) = started {
                started.notify_one();
            }
            if let Some(wait) = wait {
                wait.notified().await;
            }
            Err(error)
        })
    }
}

#[tokio::test]
async fn adv_context_limits_abort_without_retry_and_keep_one_receipt_and_input() {
    let (dir, db) = database().await;
    let portraits = portraits::install(dir.path(), &crate::common::catalog_fixture::catalog());
    for (direction, stage) in [(false, "adv_selection"), (true, "adv_direction")] {
        for provider_rejection in [false, true] {
            let id = create(&db).await;
            let input = Arc::new(OnceLock::new());
            let client: Box<dyn StructuredClient> = Box::new(Limited {
                input: input.clone(),
                provider_rejection,
                started: None,
                wait: None,
            });
            let binding = if direction {
                // Even an independently invalid response must be recorded, but
                // there is no point in repairing it once its sibling failed.
                let scene = if provider_rejection {
                    json!({"changes":[{"page":999,"background":"shop-day","narrative":"door"}]})
                } else {
                    json!({"changes":[]})
                };
                camera(vec![scene], None)
                    .0
                    .with_direction(
                        std::num::NonZeroUsize::new(2).unwrap(),
                        client,
                        "direct".into(),
                        repair("fix direction"),
                        portraits.clone(),
                    )
                    .unwrap()
            } else {
                Settings::new("scene".into(), repair("fix background"))
                    .bind(client)
                    .unwrap()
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
            assert_eq!(limits.len(), 1, "{stage}, provider={provider_rejection}");
            let payload: Value = serde_json::from_str(&limits[0].output).unwrap();
            assert_eq!(payload["stage"], stage);
            let error_stage = format!("{stage}_error");
            let calls = stages
                .iter()
                .filter(|s| s.stage == stage || s.stage == error_stage)
                .collect::<Vec<_>>();
            assert_eq!(calls.len(), 1, "{stage}, provider={provider_rejection}");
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
            let error = result.unwrap_err();
            let limit = nekos::orchestrator::find_context_limit_error(&error).unwrap();
            assert_eq!(limit.recorded_attempt.as_ref(), Some(&attempt.id));
            assert!(limit.stage_record.is_none());
            assert!(db.history(&id).await.unwrap().is_empty());
            assert_eq!(attempt.status.as_str(), "failed");
            if direction {
                assert_eq!(
                    stages.iter().any(|s| s.stage == "adv_validation"),
                    provider_rejection
                );
                assert!(!stages.iter().any(|s| s.stage == "adv_selection_error"));
                assert_eq!(
                    stages
                        .iter()
                        .filter(|s| s.stage == "adv_selection" && s.usage.total_tokens == 15)
                        .count(),
                    1
                );
            }
        }
    }
}

#[tokio::test]
async fn adv_context_diagnostic_storage_failure_is_propagated() {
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
        started: None,
        wait: None,
    });
    let runtime = fixture_runtime_with_adv(
        db.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(
            Settings::new("scene".into(), repair("fix background"))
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
async fn context_limit_takes_precedence_over_earlier_sibling_transport_failure() {
    struct FailingSelection {
        direction_started: Arc<Notify>,
        failed: Arc<Notify>,
    }

    impl StructuredClient for FailingSelection {
        fn backend_name(&self) -> &'static str {
            "antigravity"
        }
        fn model_name(&self) -> &'static str {
            "fake-camera"
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            assert_eq!(request.name, "adv_selection");
            let direction_started = self.direction_started.clone();
            let failed = self.failed.clone();
            Box::pin(async move {
                direction_started.notified().await;
                failed.notify_one();
                Err(nekos_inference::Error::Antigravity(
                    "fixture transport failure".into(),
                ))
            })
        }
    }

    let (dir, db) = database().await;
    let portraits = portraits::install(dir.path(), &crate::common::catalog_fixture::catalog());
    for provider_rejection in [false, true] {
        let id = create(&db).await;
        let direction_started = Arc::new(Notify::new());
        let selection_failed = Arc::new(Notify::new());
        let direction_input = Arc::new(OnceLock::new());
        let binding = Settings::new("scene".into(), repair("fix background"))
            .bind(Box::new(FailingSelection {
                direction_started: direction_started.clone(),
                failed: selection_failed.clone(),
            }) as Box<dyn StructuredClient>)
            .unwrap()
            .with_direction(
                std::num::NonZeroUsize::new(2).unwrap(),
                Box::new(Limited {
                    input: direction_input.clone(),
                    provider_rejection,
                    started: Some(direction_started),
                    wait: Some(selection_failed),
                }),
                "direct".into(),
                repair("fix direction"),
                portraits.clone(),
            )
            .unwrap();
        let runtime = fixture_runtime_with_adv(
            db.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        let error = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            runtime.run_turn(&id, "测试并发错误优先级", "precedence"),
        )
        .await
        .expect("selection and direction must complete without deadlock")
        .unwrap_err();
        let limit = nekos::orchestrator::find_context_limit_error(&error)
            .expect("context limit error must take precedence over earlier sibling failure");
        let attempt = db.attempts(&id).await.unwrap().remove(0);
        assert_eq!(attempt.status.as_str(), "failed");
        assert_eq!(limit.recorded_attempt.as_ref(), Some(&attempt.id));
        assert!(limit.stage_record.is_none());
        assert!(db.history(&id).await.unwrap().is_empty());

        let stages = db.stages(&attempt.id).await.unwrap();
        let selection_error_pos = stages
            .iter()
            .position(|s| s.stage == "adv_selection_error")
            .expect("adv_selection_error must be recorded");
        assert!(
            stages[selection_error_pos]
                .output
                .contains("fixture transport failure")
        );
        let limit_pos = stages
            .iter()
            .position(|s| s.stage == "context_limit_exceeded")
            .expect("context_limit_exceeded must be recorded");
        assert!(
            selection_error_pos < limit_pos,
            "selection error must be recorded before direction context limit"
        );
        let payload: Value = serde_json::from_str(&stages[limit_pos].output).unwrap();
        assert_eq!(payload["stage"], "adv_direction");
        assert_eq!(
            payload["source"],
            if provider_rejection {
                "provider_reported"
            } else {
                "policy_threshold"
            }
        );
        let direction_stage = if provider_rejection {
            "adv_direction_error"
        } else {
            "adv_direction"
        };
        let direction_call = stages
            .iter()
            .find(|s| s.stage == direction_stage)
            .expect("direction failure receipt must be recorded");
        assert_eq!(
            direction_call.input.as_ref().unwrap(),
            direction_input.get().unwrap()
        );
        assert!(!stages.iter().any(|s| s.stage == "adv_decision"));
    }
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
                "moves":[
                    {"p":4,"op":"toward","who":"巧克力","to":"玩家","side":"auto","evidence":"这盒饼干🍪"},
                    {"p":4,"op":"lean_hold","who":"香草","to":"物件","side":"auto","evidence":"给香草的"}
                ],
                "shots":[{"p":2,"cast":["巧克力","香草"]}],"actions":[{"p":3,"op":"lift","who":"香草"}],
                "expressions":[
                    {"p":4,"who":"巧克力","target":"smile","eye":null,"phrase":null},
                    {"p":4,"who":"香草","target":"sad","eye":null,"phrase":"饼干🍪"},
                    {"p":4,"who":"巧克力","target":"neutral","eye":null,"phrase":"给香草的"},
                    {"p":4,"who":"香草","target":"surprise","eye":null,"phrase":"给香草的"}
                ]
            }),
            json!({
                "actions":[],
                "moves":[{"p":1,"op":"exit","who":"巧克力","to":null,"side":"auto","evidence":"走了"}],
                "shots":[{"p":1,"cast":["香草"]}],
                "expressions":[{"p":1,"who":"香草","target":"sad","eye":null,"phrase":null}]
            }),
            json!({"actions":[], "moves":[], "shots":[{"p":1,"cast":["香草"]}],"expressions":[]}),
        ],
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
        json!({"id":"vanilla","x":69,"focus":true,"expression":{"initial":"neutral","initial_eye":null,"after":[]}})
    );
    assert_eq!(frames[2]["actors"][0]["focus"], false);
    assert_eq!(
        frames[3]["actors"],
        json!([
            {"id":"chocola","x":31,"focus":true,"expression":{"initial":"smile","initial_eye":null,"after":[{"target":"neutral","eye":null,"phrase":"给香草的"}]}},
            {"id":"vanilla","x":69,"focus":true,"expression":{
                "initial":"neutral","initial_eye":null,"after":[{"target":"sad","eye":null,"phrase":"饼干🍪"},{"target":"surprise","eye":null,"phrase":"给香草的"}]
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
        json!({
            "neutral":"neutral",
            "labels":{"neutral":"平常","smile":"微笑","surprise":"惊讶","sad":"难过"},
            "overrides":{},
            "eyes":{
                "labels":{"circle_eyes":"空心圆眼","star_eyes":"星眼"},
                "actors":{"巧克力":["circle_eyes","star_eyes"],"香草":["circle_eyes"]},
                "overrides":{"香草":{"circle_eyes":"冷面空心圆眼"}}
            }
        })
    );
    assert_eq!(input.as_object().unwrap().len(), 11);
    assert_eq!(
        input["state"],
        json!({"playerNear":null,"nearPlayer":[],"facing":null,"leaning":[]})
    );
    assert_eq!(input["history"], json!([]));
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
    assert_eq!(changed[0]["cue"], "exit");
    assert_eq!(changed[0]["actors"][0]["expression"]["initial"], "sad");
    assert_eq!(
        changed[0]["staging"]["state"],
        json!({"playerNear":null,"nearPlayer":[],"facing":null,"pan":0,"leaning":[{"id":"vanilla","dir":-1}]})
    );
    let fork = sessions::fork_at_validating_planning(&db, &id, Some(&first.turn_id))
        .await
        .unwrap();
    let new = runtime.run_turn(&fork.id, "", "branch").await.unwrap();
    let branch = runtime.session_snapshot(&fork.id).await.unwrap();
    assert!(branch.adv.get(&other.turn_id).is_none());
    let frames = json!(branch.adv.get(&new.turn_id).unwrap().frames());
    assert_eq!(frames[0]["camera"], "normal");
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({"initial":"surprise","initial_eye":null,"after":[]})
    );
    assert_eq!(
        frames[0]["staging"]["start"],
        json!({"playerNear":null,"nearPlayer":["chocola"],"facing":null,"pan":0,"leaning":[{"id":"vanilla","dir":-1}]})
    );
    assert_eq!(frames[0]["staging"]["state"], frames[0]["staging"]["start"]);
    let stages = db
        .stages(&db.attempts(&fork.id).await.unwrap()[0].id)
        .await
        .unwrap();
    let req = stages.iter().find(|s| s.stage == "adv_direction").unwrap();
    let data: Value = serde_json::from_str(req.input.as_ref().unwrap()).unwrap();
    assert_eq!(data["previous"], json!(["巧克力", "香草"]));
    assert_eq!(
        data["state"],
        json!({"playerNear":null,"nearPlayer":["巧克力"],"facing":null,"leaning":["香草"]})
    );
    assert_eq!(
        data["previous_expressions"],
        json!({"巧克力":{"target":"neutral","eye":null},"香草":{"target":"surprise","eye":null}})
    );
    assert_eq!(data["pages"], json!([[1, "香草：*问*嗯？"]]));
    assert_eq!(
        data["history"],
        json!([{"input_pages":1,"pages":["早","[巧克力和香草站在一起。]","红豆：*从门外喊*早。","巧克力：*笑*这盒饼干🍪是给香草的！"]}])
    );
    assert!(!data.to_string().contains("巧克力走了"));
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
async fn expression_repairs_lock_the_camera_and_only_viewpoint_changes_reset_faces() {
    let (dir, db) = database().await;
    let id = create(&db).await;
    let cut = json!({"p":1,"cast":["巧克力"]});
    let single = json!({"p":1,"cast":["巧克力"]});
    let locked_move =
        json!({"p":1,"op":"bow","who":"巧克力","to":"玩家","side":"auto","evidence":"欢迎回来"});
    let (binding, calls) = binding(
        dir.path(),
        vec![
            json!({"changes":[]}),
            json!({"changes":[{"page":1,"background":"living-dawn","narrative":"continuous"}]}),
            json!({"changes":[{"page":1,"background":"shop-day","narrative":"door"}]}),
            json!({"changes":[]}),
        ],
        vec![
            json!({"actions":[], "moves":[], "shots":[cut],"expressions":[{"p":1,"who":"巧克力","target":"smile","eye":null,"phrase":null}]}),
            json!({
                "actions":[], "moves":[locked_move.clone()], "shots":[single],
                "expressions":[
                    {"p":1,"who":"巧克力","target":"surprise","eye":null,"phrase":null},
                    {"p":1,"who":"香草","target":"sad","eye":null,"phrase":null}
                ]
            }),
            // Changing to another legal shot is itself an invalid repair.
            json!({"actions":[], "moves":[], "shots":[cut],"expressions":[]}),
            json!({"moves":[], "shots":[],"actions":[],"expressions":[{"p":1,"who":"巧克力","target":"surprise","eye":null,"phrase":null}]}),
            json!({"moves":[], "shots":[],"actions":[{"p":1,"op":"lift","who":"巧克力"}],
                "expressions":[{"p":1,"who":"巧克力","target":"sad","eye":null,"phrase":"欢迎回来"}]}),
            json!({"actions":[], "moves":[], "shots":[cut],"expressions":[]}),
        ],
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
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let corrected = runtime
        .run_turn_with_progress(&id, "", "invalid", &|p| tx.send(p).unwrap())
        .await
        .unwrap();
    let rounds = std::iter::from_fn(|| rx.try_recv().ok())
        .filter_map(|p| match p {
            TurnProgress::AdvExpressionRepair { round, max_rounds } => Some((round, max_rounds)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(rounds, [(1, 2), (2, 2)]);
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
    let track = snapshot.adv.get(&corrected.turn_id).unwrap();
    assert_eq!(track.backgrounds().unwrap(), [Some("/adv/living-dawn.png")]);
    assert_eq!(json!(track.transitions()), json!(["gradual"]));
    let frames = json!(track.frames());
    assert_eq!(frames[0]["camera"], "normal");
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({"initial":"surprise","initial_eye":null,"after":[]})
    );
    let moved = snapshot.adv.get(&moved.turn_id).unwrap();
    assert_eq!(moved.backgrounds().unwrap(), [Some("/adv/shop-day.png")]);
    assert_eq!(json!(moved.transitions()), json!(["door"]));
    let frames = json!(moved.frames());
    assert_eq!(frames[0]["camera"], "normal");
    assert_eq!(frames[0]["action"], "lift");
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({
            "initial":"surprise","initial_eye":null,"after":[{"phrase":"欢迎回来","target":"sad","eye":null}]
        })
    );
    let frames = json!(snapshot.adv.get(&switched.turn_id).unwrap().frames());
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({"initial":"neutral","initial_eye":null,"after":[]})
    );

    let attempts = db.attempts(&id).await.unwrap();
    let attempt = |name: &str| &attempts.iter().find(|a| a.request_id == name).unwrap().id;
    let stages = db.stages(attempt("invalid")).await.unwrap();
    let requests = stages
        .iter()
        .filter(|s| s.stage == "adv_direction")
        .collect::<Vec<_>>();
    assert_eq!(requests.len(), 3);
    for pair in requests.windows(2) {
        let detail = check_repair(
            requests[0],
            pair[0],
            pair[1],
            "expressions",
            "fix direction",
        );
        assert_eq!(detail["locked_shots"], json!([single]));
        assert_eq!(detail["locked_moves"], json!([locked_move]));
        assert_eq!(detail["locked_actions"], json!([]));
    }
    assert_eq!(
        stages
            .iter()
            .filter(|s| s.stage == "adv_expression_validation")
            .count(),
        2
    );
    assert_eq!(
        stages.iter().filter(|s| s.stage == "adv_selection").count(),
        1
    );
    assert_eq!(
        stages.iter().filter(|s| s.stage == "adv_decision").count(),
        1
    );
    assert!(!stages.iter().any(|s| s.stage == "adv_direction_validation"));
    let stages = db.stages(attempt("switch")).await.unwrap();
    let req = stages.iter().find(|s| s.stage == "adv_direction").unwrap();
    let input: Value = serde_json::from_str(req.input.as_ref().unwrap()).unwrap();
    assert_eq!(input["viewpoint"], "香草");
    assert_eq!(input["previous"], json!([]));
    assert_eq!(input["previous_expressions"], json!({}));
    assert!(!input["actors"].as_array().unwrap().contains(&json!("香草")));
    assert_eq!(calls.load(Ordering::SeqCst), 6);
}

#[tokio::test]
async fn protocol_corrections_only_repeat_invalid_branches_and_bill_each_call_once() {
    for (background, direction) in [(true, false), (false, true), (true, true)] {
        let (dir, db) = database().await;
        let id = create(&db).await;
        let mut scenes = vec![];
        if background {
            scenes
                .push(json!({"changes":[{"page":33,"background":"shop-day","narrative":"door"}]}));
        }
        scenes.push(json!({"changes":[{"page":1,"background":"shop-day","narrative":"door"}]}));
        let mut directions = vec![];
        if direction {
            directions.push(
                json!({"actions":[], "moves":[], "shots":[{"p":33,"cast":["红豆"]}],"expressions":[]}),
            );
        }
        directions.push(
            json!({"actions":[], "moves":[], "shots":[{"p":1,"cast":["巧克力"]}],"expressions":[]}),
        );
        let (binding, _) = binding(dir.path(), scenes, directions, None);
        let writer = FakeWriter::successful(1);
        let runtime = fixture_runtime_with_adv(
            db.clone(),
            writer.clone(),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let turn = runtime
            .run_turn_with_progress(&id, "", "corrected", &|p| tx.send(p).unwrap())
            .await
            .unwrap();
        let progress = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        assert_eq!(
            progress.contains(&TurnProgress::AdvSelectionRepair {
                round: 1,
                max_rounds: 2
            }),
            background
        );
        assert_eq!(
            progress.contains(&TurnProgress::AdvDirectionRepair {
                round: 1,
                max_rounds: 2
            }),
            direction
        );
        assert_eq!(writer.writes.lock().unwrap().len(), 1);
        let snapshot = runtime.session_snapshot(&id).await.unwrap();
        let track = snapshot.adv.get(&turn.turn_id).unwrap();
        assert_eq!(track.backgrounds().unwrap(), [Some("/adv/shop-day.png")]);
        assert_eq!(json!(track.frames())[0]["actors"][0]["id"], "chocola");
        let attempts = db.attempts(&id).await.unwrap();
        assert_eq!(attempts.len(), 1);
        assert_eq!(attempts[0].status.as_str(), "completed");
        let stages = db.stages(&attempts[0].id).await.unwrap();
        for (stage, validation, scope, instruction, invalid) in [
            (
                "adv_selection",
                "adv_validation",
                "selection",
                "fix background",
                background,
            ),
            (
                "adv_direction",
                "adv_direction_validation",
                "direction",
                "fix direction",
                direction,
            ),
        ] {
            let calls = stages
                .iter()
                .filter(|s| s.stage == stage)
                .collect::<Vec<_>>();
            assert_eq!(calls.len(), 1 + usize::from(invalid));
            assert_eq!(
                stages.iter().filter(|s| s.stage == validation).count(),
                usize::from(invalid)
            );
            if invalid {
                let detail = check_repair(calls[0], calls[0], calls[1], scope, instruction);
                assert!(detail["error"].as_str().unwrap().contains("页码"));
                assert!(detail.get("locked_shots").is_none());
            }
        }
        assert_billed_receipts(dir.path(), &turn.turn_id, &stages);
    }
}

#[tokio::test]
async fn offscreen_action_repairs_only_the_direction_and_saves_the_corrected_shots() {
    let (dir, db) = database().await;
    let id = create(&db).await;
    let (binding, calls) = binding(
        dir.path(),
        vec![json!({"changes":[]}); 2],
        vec![
            json!({"actions":[], "moves":[], "shots":[{"p":1,"cast":["巧克力","香草"]}],"expressions":[]}),
            json!({"moves":[], "shots":[{"p":1,"cast":["桂"]}],"actions":[{"p":1,"op":"lift","who":"枫"}],"expressions":[]}),
            json!({
                "actions":[], "moves":[], "shots":[{"p":1,"cast":["桂"]},{"p":2,"cast":["桂","枫"]}],
                "expressions":[{"p":2,"who":"枫","target":"smile","eye":null,"phrase":null}]
            }),
        ],
        None,
    );
    let writer = FakeWriter::new(vec![
        Ok(draft("[巧克力和香草走到桌边。]")),
        Ok(draft("枫：*笑*我先来。")),
    ]);
    let runtime = fixture_runtime_with_adv(
        db.clone(),
        writer.clone(),
        FakeReviewClient::passing(2),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    runtime.run_turn(&id, "", "opening").await.unwrap();
    let turn = runtime
        .run_turn(&id, "桂，你们俩谁先来？", "pair")
        .await
        .unwrap();
    assert_eq!(writer.writes.lock().unwrap().len(), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    let frames = json!(snapshot.adv.get(&turn.turn_id).unwrap().frames());
    assert_eq!(frames[0]["actors"].as_array().unwrap().len(), 1);
    assert_eq!(frames[0]["actors"][0]["id"], "cinnamon");
    assert_eq!(frames[1]["actors"][1]["id"], "maple");
    assert_eq!(frames[1]["actors"][1]["expression"]["initial"], "smile");
    let attempt = db
        .attempts(&id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.request_id == "pair")
        .unwrap();
    let stages = db.stages(&attempt.id).await.unwrap();
    assert_eq!(
        stages.iter().filter(|s| s.stage == "adv_selection").count(),
        1
    );
    let directions = stages
        .iter()
        .filter(|s| s.stage == "adv_direction")
        .collect::<Vec<_>>();
    let detail = check_repair(
        directions[0],
        directions[0],
        directions[1],
        "direction",
        "fix direction",
    );
    assert!(
        detail["error"]
            .as_str()
            .unwrap()
            .contains("第 1 页动作必须指向一位镜内演员")
    );
    assert!(
        stages
            .iter()
            .any(|s| s.stage == "adv_decision" && s.output.contains("纠错 1 次后通过"))
    );
}

#[tokio::test]
async fn direction_and_expression_repairs_share_a_finite_budget_and_never_commit_invalid_results() {
    for bad_expression in [false, true] {
        let (dir, db) = database().await;
        let id = create(&db).await;
        let bad_shot = json!({"moves":[], "shots":[],"actions":[{"p":1,"op":"lift","who":"红豆"}],"expressions":[]});
        let mut replies = vec![bad_shot];
        if bad_expression {
            replies.push(
                json!({"actions":[], "moves":[], "shots":[{"p":1,"cast":["巧克力"]}],"expressions":"malformed"}),
            );
            replies.push(json!({"actions":[], "moves":[], "shots":[],"expressions":[{"p":1,"who":"巧克力","target":"smile","eye":null,"phrase":"不在原文"}]}));
        } else {
            replies.resize(3, replies[0].clone());
        }
        let (binding, calls) = binding(dir.path(), vec![json!({"changes":[]})], replies, None);
        let runtime = fixture_runtime_with_adv(
            db.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        let error = runtime.run_turn(&id, "", "abort").await.unwrap_err();
        let formatted = format!("{error:#}");
        let (reason, exhaustion) = if bad_expression {
            ("短语", "立绘分镜与表情合计纠错 2 次后仍未通过")
        } else {
            ("动作必须指向一位镜内演员", "立绘分镜纠错 2 次后仍未通过")
        };
        assert!(
            formatted.contains(reason) && formatted.contains(exhaustion),
            "{formatted}"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert!(db.history(&id).await.unwrap().is_empty());
        let attempt = db.attempts(&id).await.unwrap().remove(0);
        assert_eq!(attempt.status.as_str(), "failed");
        let stages = db.stages(&attempt.id).await.unwrap();
        assert_eq!(
            stages.iter().filter(|s| s.stage == "adv_selection").count(),
            1
        );
        assert!(!stages.iter().any(|s| s.stage == "adv_decision"));
        let requests = stages
            .iter()
            .filter(|s| s.stage == "adv_direction")
            .collect::<Vec<_>>();
        assert_eq!(requests.len(), 3);
        let first = check_repair(
            requests[0],
            requests[0],
            requests[1],
            "direction",
            "fix direction",
        );
        assert!(first.get("locked_shots").is_none());
        let scope = if bad_expression {
            "expressions"
        } else {
            "direction"
        };
        let last = check_repair(
            requests[0],
            requests[1],
            requests[2],
            scope,
            "fix direction",
        );
        if bad_expression {
            assert_eq!(last["locked_shots"], json!([{"p":1,"cast":["巧克力"]}]));
            assert_eq!(last["locked_moves"], json!([]));
            assert_eq!(
                stages
                    .iter()
                    .filter(|s| s.stage == "adv_expression_validation")
                    .count(),
                2
            );
        }
    }
}

#[tokio::test]
async fn cancellation_during_direction_or_its_repair_never_commits() {
    for during_repair in [false, true] {
        let (dir, db) = database().await;
        let id = create(&db).await;
        let started = Arc::new(Notify::new());
        let replies = if during_repair {
            vec![json!({"actions":[], "moves":[], "shots":[{"p":33,"cast":[]}],"expressions":[]})]
        } else {
            vec![]
        };
        let (blocked, calls) = binding(
            dir.path(),
            vec![json!({"changes":[]})],
            replies,
            Some(started.clone()),
        );
        let runtime = fixture_runtime_with_adv(
            db.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(),
            Some(blocked),
        )
        .unwrap();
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
        assert!(db.history(&id).await.unwrap().is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 1 + usize::from(during_repair));
        let attempt = db.attempts(&id).await.unwrap().remove(0);
        assert_eq!(attempt.status.as_str(), "cancelled");
        if during_repair {
            let stages = db.stages(&attempt.id).await.unwrap();
            assert_eq!(
                stages.iter().filter(|s| s.stage == "adv_direction").count(),
                1
            );
            assert!(stages.iter().any(|s| s.stage == "adv_direction_validation"));
        }
    }
}
