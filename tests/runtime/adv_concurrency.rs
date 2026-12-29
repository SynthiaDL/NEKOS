use super::*;
use std::{sync::Mutex, time::Duration};
use tokio::sync::oneshot;

// Barriers and notifications enforce ordering. Allow slow CI hosts time to
// finish the entire turn, including SQLite writes, before failing a stalled test.
const TURN_TIMEOUT: Duration = Duration::from_secs(60);

// The slow request cannot complete until the other lane starts its repair.
struct Gated {
    fast: bool,
    repaired: Arc<Notify>,
}

impl StructuredClient for Gated {
    fn model_name(&self) -> &'static str {
        "gated"
    }
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            let input: Value = serde_json::from_str(&request.input.text()).unwrap();
            let correction = input.get("protocol_correction");
            let background = request.name == "adv_selection";
            if !self.fast {
                assert!(correction.is_none());
                self.repaired.notified().await;
            } else if let Some(detail) = correction {
                assert_eq!(
                    detail["scope"],
                    if background {
                        "selection"
                    } else {
                        "expressions"
                    }
                );
                self.repaired.notify_one();
            } else {
                return Ok(output(if background {
                    json!({"changes":[{"page":77,"background":"shop-day","narrative":"door"}]})
                } else {
                    json!({"actions":[], "moves":[], "shots":[{"p":1,"cast":["巧克力"]}],
                           "expressions":[{"p":1,"who":"香草","target":"sad","eye":null,"phrase":null}]})
                }));
            }
            Ok(output(if background {
                json!({"changes":[]})
            } else {
                json!({"actions":[], "moves":[], "shots":[],"expressions":[]})
            }))
        })
    }
}

#[tokio::test]
async fn either_adv_lane_can_correct_while_the_other_is_still_waiting() {
    for fast_background in [true, false] {
        let (dir, db) = database().await;
        let id = create(&db).await;
        let repaired = Arc::new(Notify::new());
        let lane = |fast| Gated {
            fast,
            repaired: repaired.clone(),
        };
        let binding = bind_pair(dir.path(), lane(fast_background), lane(!fast_background));
        let runtime = fixture_runtime_with_adv(
            db.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        tokio::time::timeout(TURN_TIMEOUT, runtime.run_turn(&id, "", "parallel"))
            .await
            .expect("repair must not wait for the other lane")
            .unwrap();
        let stages = db
            .stages(&db.attempts(&id).await.unwrap()[0].id)
            .await
            .unwrap();
        for (name, fast) in [
            ("adv_selection", fast_background),
            ("adv_direction", !fast_background),
        ] {
            assert_eq!(
                stages.iter().filter(|s| s.stage == name).count(),
                1 + usize::from(fast)
            );
        }
    }
}

#[derive(Clone)]
struct CheckedTogether {
    review: FakeReviewClient,
    barrier: Arc<Barrier>,
}

impl StructuredClient for CheckedTogether {
    fn model_name(&self) -> &str {
        self.review.model_name()
    }
    fn backend_name(&self) -> &'static str {
        self.review.backend_name()
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            let context = request.logical_context.as_ref().unwrap();
            if request.name == "verification"
                || context.authority.as_ref().unwrap().lane == "revision_continuity"
            {
                self.barrier.wait().await;
            }
            self.review.complete(request).await
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OldShot {
    Ready,
    Blocked,
    Failed,
}

struct CandidateCamera {
    barrier: Arc<Barrier>,
    old: OldShot,
    calls: AtomicUsize,
}

impl StructuredClient for CandidateCamera {
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn model_name(&self) -> &'static str {
        "candidate"
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            let first = self.calls.fetch_add(1, Ordering::SeqCst) == 0;
            let input: Value = serde_json::from_str(&request.input.text()).unwrap();
            assert!(input.get("protocol_correction").is_none());
            let background = request.name == "adv_selection";
            let text = if background {
                &input["pages"][0]
            } else {
                &input["pages"][0][1]
            };
            assert_eq!(
                text,
                if first {
                    "香草：第一版。"
                } else {
                    "巧克力：第二版。"
                }
            );
            self.barrier.wait().await;
            if background {
                return Ok(output(if first {
                    json!({"changes":[{"page":1,"background":"shop-day","narrative":"door"}]})
                } else {
                    json!({"changes":[]})
                }));
            }
            assert_eq!(input["previous"], json!([]));
            if first {
                match self.old {
                    OldShot::Blocked => return std::future::pending().await,
                    OldShot::Failed => {
                        return Err(nekos_inference::Error::RequestTimeout(
                            "discarded revision".into(),
                        ));
                    }
                    OldShot::Ready => {}
                }
            }
            let actor = if first { "香草" } else { "巧克力" };
            Ok(output(
                json!({"actions":[], "moves":[], "shots":[{"p":1,"cast":[actor]}],"expressions":[]}),
            ))
        })
    }
}

#[tokio::test]
async fn both_checks_and_both_adv_calls_overlap_and_only_the_accepted_revision_is_published() {
    for (old, first_passes) in [
        (OldShot::Ready, false),
        (OldShot::Blocked, false),
        (OldShot::Failed, false),
        (OldShot::Failed, true),
    ] {
        let (dir, db) = database().await;
        let id = create(&db).await;
        let barrier = Arc::new(Barrier::new(4));
        let camera = || CandidateCamera {
            barrier: barrier.clone(),
            old,
            calls: AtomicUsize::new(0),
        };
        let binding = bind_pair(dir.path(), camera(), camera());
        let writer = FakeWriter::new(
            ["初稿", "香草：第一版。", "巧克力：第二版。"]
                .map(|line| Ok(draft(line)))
                .into(),
        );
        let review = FakeReviewClient::passing(2);
        review.audits.lock().unwrap()[0]
            .as_mut()
            .unwrap()
            .requires_revision = true;
        for passed in [first_passes, true] {
            review
                .verification
                .lock()
                .unwrap()
                .push_back(Ok(VerificationResult::new(VerificationResultData {
                    passed,
                    proposal_rejections: vec![],
                    review: if passed { "通过" } else { "继续修改" }.into(),
                })));
        }
        let runtime = fixture_runtime_with_adv(
            db.clone(),
            writer,
            CheckedTogether { review, barrier },
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        let result = tokio::time::timeout(TURN_TIMEOUT, runtime.run_turn(&id, "", "versions"))
            .await
            .expect(
                "all four calls must start together and a rejected track cannot delay revision",
            );
        let stages = db
            .stages(&db.attempts(&id).await.unwrap()[0].id)
            .await
            .unwrap();
        let count = |name| stages.iter().filter(|s| s.stage == name).count();
        if first_passes {
            // The same failed call is fatal when its candidate was accepted.
            assert!(result.unwrap_err().is::<nekos_inference::Error>());
            assert!(db.history(&id).await.unwrap().is_empty());
            assert_eq!(count("verification"), 1);
            assert_eq!(count("revision_continuity_1"), 1);
            assert_eq!(count("adv_direction_error"), 1);
            assert_eq!(count("adv_discarded") + count("adv_decision"), 0);
            continue;
        }
        let turn = result.unwrap();
        let snapshot = runtime.session_snapshot(&id).await.unwrap();
        assert_eq!(turn.narrative, "巧克力：第二版。");
        let track = snapshot.adv.get(&turn.turn_id).unwrap();
        assert_eq!(
            track.backgrounds().unwrap(),
            [Some("/adv/living-morning.png")]
        );
        assert_eq!(json!(track.transitions()), json!([null]));
        assert_eq!(json!(track.frames())[0]["actors"][0]["id"], "chocola");
        assert_eq!(count("adv_selection"), 2);
        assert_eq!(
            count("adv_direction"),
            1 + usize::from(old == OldShot::Ready)
        );
        assert_eq!(
            count("adv_direction_error"),
            usize::from(old == OldShot::Failed)
        );
        assert_eq!(count("adv_decision"), 1);
        assert_eq!(count("adv_discarded"), 1);
        let discarded = stages.iter().find(|s| s.stage == "adv_discarded").unwrap();
        let detail: Value = serde_json::from_str(&discarded.output).unwrap();
        assert_eq!(detail["round"], 1);
        assert_eq!(detail["pending"], usize::from(old == OldShot::Blocked));
        let summary = detail["summary"].as_str().unwrap();
        if old == OldShot::Blocked {
            assert!(summary.contains("停止等待 1 个在途请求"), "{summary}");
        } else {
            assert!(summary.ends_with("已放弃该版演出。"), "{summary}");
            assert!(!summary.contains("停止等待 0"), "{summary}");
        }
        assert_billed_receipts(dir.path(), &turn.turn_id, &stages);
    }
}

fn revision_review(
    verifications: impl IntoIterator<Item = nekos::Result<VerificationResult>>,
) -> FakeReviewClient {
    let review = FakeReviewClient::passing(2);
    review.audits.lock().unwrap()[0]
        .as_mut()
        .unwrap()
        .requires_revision = true;
    review.verification.lock().unwrap().extend(verifications);
    review
}

fn verification_decision(passed: bool) -> VerificationResult {
    VerificationResult::new(VerificationResultData {
        passed,
        proposal_rejections: vec![],
        review: if passed { "通过" } else { "继续修改" }.into(),
    })
}

#[derive(Clone)]
struct GatedVerification {
    review: FakeReviewClient,
    gate: Arc<Notify>,
}

impl StructuredClient for GatedVerification {
    fn model_name(&self) -> &str {
        self.review.model_name()
    }
    fn backend_name(&self) -> &'static str {
        self.review.backend_name()
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(async move {
            if request.name == "verification" {
                self.gate.notified().await;
            }
            self.review.complete(request).await
        })
    }
}

struct PendingAdv {
    started: Option<Arc<Notify>>,
}

impl StructuredClient for PendingAdv {
    fn backend_name(&self) -> &'static str {
        "fixture"
    }
    fn model_name(&self) -> &'static str {
        "pending-adv"
    }
    fn complete(&self, _request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        let started = self.started.clone();
        Box::pin(async move {
            if let Some(started) = started {
                started.notify_one();
            }
            std::future::pending().await
        })
    }
}

#[tokio::test]
async fn rejected_revision_never_launches_new_adv_repair_after_checks_complete() {
    struct InvalidSelectionOnFirstRevision {
        barrier: Arc<Barrier>,
        calls: Arc<AtomicUsize>,
    }

    impl StructuredClient for InvalidSelectionOnFirstRevision {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "invalid-first-selection"
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            assert_eq!(request.name, "adv_selection");
            let input: Value = serde_json::from_str(&request.input.text()).unwrap();
            assert!(
                input.get("protocol_correction").is_none(),
                "rejected revision must not launch ADV selection repair: {input}"
            );
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            let barrier = self.barrier.clone();
            Box::pin(async move {
                barrier.wait().await;
                Ok(output(if call == 0 {
                    json!({"changes":[{"page":77,"background":"shop-day","narrative":"door"}]})
                } else {
                    json!({"changes":[]})
                }))
            })
        }
    }

    struct BlockedDirectionOnFirstRevision {
        barrier: Arc<Barrier>,
        calls: Arc<AtomicUsize>,
    }

    impl StructuredClient for BlockedDirectionOnFirstRevision {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "blocked-first-direction"
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            assert_eq!(request.name, "adv_direction");
            let input: Value = serde_json::from_str(&request.input.text()).unwrap();
            assert!(input.get("protocol_correction").is_none());
            let call = self.calls.fetch_add(1, Ordering::SeqCst);
            let barrier = self.barrier.clone();
            Box::pin(async move {
                barrier.wait().await;
                if call == 0 {
                    return std::future::pending().await;
                }
                Ok(output(
                    json!({"actions":[], "moves":[], "shots":[{"p":1,"cast":["巧克力"]}],"expressions":[]}),
                ))
            })
        }
    }

    let (dir, db) = database().await;
    let id = create(&db).await;
    let barrier = Arc::new(Barrier::new(4));
    let selection_calls = Arc::new(AtomicUsize::new(0));
    let direction_calls = Arc::new(AtomicUsize::new(0));
    let binding = bind_pair(
        dir.path(),
        InvalidSelectionOnFirstRevision {
            barrier: barrier.clone(),
            calls: selection_calls.clone(),
        },
        BlockedDirectionOnFirstRevision {
            barrier: barrier.clone(),
            calls: direction_calls.clone(),
        },
    );
    let writer = FakeWriter::new(
        ["初稿", "香草：第一版。", "巧克力：第二版。"]
            .map(|line| Ok(draft(line)))
            .into(),
    );
    let review = revision_review([
        Ok(verification_decision(false)),
        Ok(verification_decision(true)),
    ]);
    let runtime = fixture_runtime_with_adv(
        db.clone(),
        writer,
        CheckedTogether { review, barrier },
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let turn = tokio::time::timeout(
        TURN_TIMEOUT,
        runtime.run_turn_with_progress(&id, "", "no-repair-after-reject", &|p| {
            tx.send(p).unwrap();
        }),
    )
    .await
    .expect("rejected revision must not block on ADV repair or pending sibling")
    .unwrap();
    let progress = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        !progress
            .iter()
            .any(|p| matches!(p, TurnProgress::AdvSelectionRepair { .. })),
        "unexpected ADV selection repair progress: {progress:?}"
    );
    assert_eq!(turn.narrative, "巧克力：第二版。");
    assert_eq!(selection_calls.load(Ordering::SeqCst), 2);
    assert_eq!(direction_calls.load(Ordering::SeqCst), 2);
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    let track = snapshot.adv.get(&turn.turn_id).unwrap();
    assert_eq!(
        track.backgrounds().unwrap(),
        [Some("/adv/living-morning.png")]
    );
    assert_eq!(json!(track.frames())[0]["actors"][0]["id"], "chocola");
    let stages = db
        .stages(&db.attempts(&id).await.unwrap()[0].id)
        .await
        .unwrap();
    let count = |name| stages.iter().filter(|s| s.stage == name).count();
    assert_eq!(count("adv_selection"), 2);
    assert_eq!(count("adv_direction"), 1);
    assert_eq!(count("adv_decision"), 1);
    assert_eq!(count("adv_discarded"), 1);
    let discarded = stages.iter().find(|s| s.stage == "adv_discarded").unwrap();
    let detail: Value = serde_json::from_str(&discarded.output).unwrap();
    assert_eq!(detail["round"], 1);
    assert_eq!(detail["pending"], 1);
    assert_billed_receipts(dir.path(), &turn.turn_id, &stages);
}

#[tokio::test]
async fn revision_check_failure_aborts_adv_without_recording_rejection_discard() {
    struct SelectionThenNotify {
        wait: Arc<Notify>,
        done: Arc<Notify>,
    }

    impl StructuredClient for SelectionThenNotify {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "selection-then-notify"
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            assert_eq!(request.name, "adv_selection");
            let wait = self.wait.clone();
            let done = self.done.clone();
            Box::pin(async move {
                wait.notified().await;
                done.notify_one();
                Ok(output(json!({"changes":[]})))
            })
        }
    }

    // Subcase A: verification fails after adv_selection finishes while adv_direction is pending.
    {
        let (dir, db) = database().await;
        let id = create(&db).await;
        let direction_started = Arc::new(Notify::new());
        let selection_done = Arc::new(Notify::new());
        let binding = bind_pair(
            dir.path(),
            SelectionThenNotify {
                wait: direction_started.clone(),
                done: selection_done.clone(),
            },
            PendingAdv {
                started: Some(direction_started),
            },
        );
        let writer = FakeWriter::new(
            ["初稿", "香草：第一版。"]
                .map(|line| Ok(draft(line)))
                .into(),
        );
        let review = GatedVerification {
            review: revision_review([Err(nekos_inference::Error::RequestTimeout(
                "verify failed".into(),
            )
            .into())]),
            gate: selection_done,
        };
        let runtime = fixture_runtime_with_adv(
            db.clone(),
            writer,
            review,
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        let error = tokio::time::timeout(TURN_TIMEOUT, runtime.run_turn(&id, "", "verify-error"))
            .await
            .expect("verification failure must abort ADV without waiting on pending sibling")
            .unwrap_err();
        assert!(
            matches!(
                error.downcast_ref::<nekos_inference::Error>(),
                Some(nekos_inference::Error::RequestTimeout(message)) if message == "verify failed"
            ),
            "{error:#}"
        );
        assert!(db.history(&id).await.unwrap().is_empty());
        let attempt = db.attempts(&id).await.unwrap().remove(0);
        assert_eq!(attempt.status.as_str(), "failed");
        let stages = db.stages(&attempt.id).await.unwrap();
        let count = |name| stages.iter().filter(|s| s.stage == name).count();
        assert_eq!(count("adv_selection"), 1);
        assert_eq!(count("adv_direction"), 0);
        assert_eq!(count("adv_discarded"), 0);
        assert_eq!(count("adv_decision"), 0);
    }

    // Subcase B: diagnostic persistence failure during ADV propagates without recording discard.
    {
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
        let binding = bind_pair(
            dir.path(),
            Limited {
                input: Arc::new(OnceLock::new()),
                provider_rejection: false,
                started: None,
                wait: None,
            },
            PendingAdv { started: None },
        );
        let writer = FakeWriter::new(
            ["初稿", "香草：第一版。"]
                .map(|line| Ok(draft(line)))
                .into(),
        );
        let review = GatedVerification {
            review: revision_review([Ok(verification_decision(false))]),
            gate: Arc::new(Notify::new()),
        };
        let runtime = fixture_runtime_with_adv(
            db.clone(),
            writer,
            review,
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        let error = tokio::time::timeout(TURN_TIMEOUT, runtime.run_turn(&id, "", "diag-error"))
            .await
            .expect("ADV diagnostic storage failure must propagate immediately")
            .unwrap_err();
        assert!(
            format!("{error:#}").contains("injected ADV diagnostic failure"),
            "{error:#}"
        );
        assert!(db.history(&id).await.unwrap().is_empty());
        let attempt = db.attempts(&id).await.unwrap().remove(0);
        assert_eq!(attempt.status.as_str(), "failed");
        let stages = db.stages(&attempt.id).await.unwrap();
        let count = |name| stages.iter().filter(|s| s.stage == name).count();
        assert_eq!(count("adv_selection"), 1);
        assert_eq!(count("adv_discarded"), 0);
        assert_eq!(count("adv_decision"), 0);
    }
}

#[tokio::test]
async fn sibling_async_failure_suppresses_later_adv_repair() {
    struct FailingSelection {
        direction_started: Arc<Notify>,
        selection_failed: Arc<Notify>,
        calls: Arc<AtomicUsize>,
    }

    impl StructuredClient for FailingSelection {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "failing-selection"
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            assert_eq!(request.name, "adv_selection");
            self.calls.fetch_add(1, Ordering::SeqCst);
            let direction_started = self.direction_started.clone();
            let selection_failed = self.selection_failed.clone();
            Box::pin(async move {
                direction_started.notified().await;
                selection_failed.notify_one();
                Err(nekos_inference::Error::RequestTimeout(
                    "selection timed out".into(),
                ))
            })
        }
    }

    struct InvalidDirectionAfterSiblingFailure {
        started: Arc<Notify>,
        selection_failed: Arc<Notify>,
        calls: Arc<AtomicUsize>,
    }

    impl StructuredClient for InvalidDirectionAfterSiblingFailure {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "invalid-direction"
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            assert_eq!(request.name, "adv_direction");
            let input: Value = serde_json::from_str(&request.input.text()).unwrap();
            assert!(
                input.get("protocol_correction").is_none(),
                "sibling failure must suppress ADV direction repair: {input}"
            );
            self.calls.fetch_add(1, Ordering::SeqCst);
            let started = self.started.clone();
            let selection_failed = self.selection_failed.clone();
            Box::pin(async move {
                started.notify_one();
                selection_failed.notified().await;
                Ok(output(
                    json!({"actions":[], "moves":[], "shots":[{"p":33,"cast":["巧克力"]}],"expressions":[]}),
                ))
            })
        }
    }

    let (dir, db) = database().await;
    let id = create(&db).await;
    let direction_started = Arc::new(Notify::new());
    let selection_failed = Arc::new(Notify::new());
    let selection_calls = Arc::new(AtomicUsize::new(0));
    let direction_calls = Arc::new(AtomicUsize::new(0));
    let binding = bind_pair(
        dir.path(),
        FailingSelection {
            direction_started: direction_started.clone(),
            selection_failed: selection_failed.clone(),
            calls: selection_calls.clone(),
        },
        InvalidDirectionAfterSiblingFailure {
            started: direction_started,
            selection_failed,
            calls: direction_calls.clone(),
        },
    );
    let runtime = fixture_runtime_with_adv(
        db.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let error = tokio::time::timeout(
        TURN_TIMEOUT,
        runtime.run_turn_with_progress(&id, "", "sibling-failure", &|p| {
            tx.send(p).unwrap();
        }),
    )
    .await
    .expect("sibling failure must finish without launching direction repair")
    .unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<nekos_inference::Error>(),
            Some(nekos_inference::Error::RequestTimeout(message))
                if message == "selection timed out"
        ),
        "{error:#}"
    );
    let progress = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        !progress.iter().any(|p| matches!(
            p,
            TurnProgress::AdvSelectionRepair { .. }
                | TurnProgress::AdvDirectionRepair { .. }
                | TurnProgress::AdvExpressionRepair { .. }
        )),
        "sibling failure must not emit repair progress: {progress:?}"
    );
    assert_eq!(selection_calls.load(Ordering::SeqCst), 1);
    assert_eq!(direction_calls.load(Ordering::SeqCst), 1);
    assert!(db.history(&id).await.unwrap().is_empty());
    let attempt = db.attempts(&id).await.unwrap().remove(0);
    assert_eq!(attempt.status.as_str(), "failed");
    let stages = db.stages(&attempt.id).await.unwrap();
    let count = |name| stages.iter().filter(|s| s.stage == name).count();
    assert_eq!(count("adv_selection_error"), 1);
    assert_eq!(count("adv_direction"), 1);
    assert_eq!(count("adv_direction_validation"), 1);
    assert_eq!(count("adv_decision"), 0);
    assert_eq!(count("adv_discarded"), 0);
    let selection_error_pos = stages
        .iter()
        .position(|s| s.stage == "adv_selection_error")
        .unwrap();
    let direction_pos = stages
        .iter()
        .position(|s| s.stage == "adv_direction")
        .unwrap();
    let direction_validation_pos = stages
        .iter()
        .position(|s| s.stage == "adv_direction_validation")
        .unwrap();
    assert!(selection_error_pos < direction_pos);
    assert!(direction_pos < direction_validation_pos);
}

#[tokio::test]
async fn progress_restores_revision_when_adv_finishes_before_checks() {
    struct ImmediateAdv;

    impl StructuredClient for ImmediateAdv {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "immediate-adv"
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            Box::pin(async move {
                Ok(output(if request.name == "adv_selection" {
                    json!({"changes":[]})
                } else {
                    json!({"actions":[], "moves":[], "shots":[{"p":1,"cast":["巧克力"]}],"expressions":[]})
                }))
            })
        }
    }

    let (dir, db) = database().await;
    let id = create(&db).await;
    let prompts = isolated_turn_prompts();
    let max_rounds = prompts.workflow.max_revision_rounds;
    let restored = Arc::new(Notify::new());
    let binding = bind_pair(dir.path(), ImmediateAdv, ImmediateAdv);
    let writer = FakeWriter::new(
        ["初稿", "巧克力：返修稿。"]
            .map(|line| Ok(draft(line)))
            .into(),
    );
    let review = GatedVerification {
        review: revision_review([Ok(verification_decision(true))]),
        gate: restored.clone(),
    };
    let runtime =
        fixture_runtime_with_adv(db.clone(), writer, review, prompts, Some(binding)).unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let revision = TurnProgress::Revision {
        round: 1,
        max_rounds,
    };
    let progress_events = events.clone();
    let expected_revision = revision.clone();
    let turn = tokio::time::timeout(
        TURN_TIMEOUT,
        runtime.run_turn_with_progress(&id, "", "restore-revision-progress", &move |progress| {
            let mut log = progress_events.lock().unwrap();
            log.push(progress);
            let seen_adv = log.contains(&TurnProgress::AdvSelection)
                && log.contains(&TurnProgress::AdvDirection);
            let revision_count = log
                .iter()
                .filter(|event| **event == expected_revision)
                .count();
            if seen_adv && revision_count == 2 {
                restored.notify_one();
            }
        }),
    )
    .await
    .expect("AdvRun::during must restore Revision progress once ADV finishes before checks")
    .unwrap();
    assert_eq!(turn.narrative, "巧克力：返修稿。");
    {
        let log = events.lock().unwrap();
        let revision_positions = log
            .iter()
            .enumerate()
            .filter_map(|(index, event)| (*event == revision).then_some(index))
            .collect::<Vec<_>>();
        assert_eq!(revision_positions.len(), 2, "{log:?}");
        let adv_selection = log
            .iter()
            .position(|event| *event == TurnProgress::AdvSelection)
            .unwrap();
        let adv_direction = log
            .iter()
            .position(|event| *event == TurnProgress::AdvDirection)
            .unwrap();
        assert!(revision_positions[0] < adv_selection, "{log:?}");
        assert!(revision_positions[0] < adv_direction, "{log:?}");
        assert!(adv_selection < revision_positions[1], "{log:?}");
        assert!(adv_direction < revision_positions[1], "{log:?}");
    }
    let stages = db
        .stages(&db.attempts(&id).await.unwrap()[0].id)
        .await
        .unwrap();
    let count = |name| stages.iter().filter(|s| s.stage == name).count();
    assert_eq!(count("adv_selection"), 1);
    assert_eq!(count("adv_direction"), 1);
    assert_eq!(count("adv_decision"), 1);
    assert_eq!(count("adv_discarded"), 0);
    assert_billed_receipts(dir.path(), &turn.turn_id, &stages);
}

#[tokio::test]
async fn cancellation_during_revision_checks_and_adv_never_commits_or_discards() {
    #[derive(Clone)]
    struct BlockingChecks {
        review: FakeReviewClient,
        barrier: Arc<Barrier>,
    }

    impl StructuredClient for BlockingChecks {
        fn model_name(&self) -> &str {
            self.review.model_name()
        }
        fn backend_name(&self) -> &'static str {
            self.review.backend_name()
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            Box::pin(async move {
                let context = request.logical_context.as_ref().unwrap();
                if request.name == "verification"
                    || context.authority.as_ref().unwrap().lane == "revision_continuity"
                {
                    self.barrier.wait().await;
                    return std::future::pending().await;
                }
                self.review.complete(request).await
            })
        }
    }

    struct BlockingAdv {
        barrier: Arc<Barrier>,
        cancel: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    }

    impl StructuredClient for BlockingAdv {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "blocking-adv"
        }
        fn complete(&self, _request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            let barrier = self.barrier.clone();
            let cancel = self.cancel.clone();
            Box::pin(async move {
                barrier.wait().await;
                let tx = cancel.lock().unwrap().take();
                if let Some(tx) = tx {
                    tx.send(()).unwrap();
                }
                std::future::pending().await
            })
        }
    }

    let (dir, db) = database().await;
    let id = create(&db).await;
    let barrier = Arc::new(Barrier::new(4));
    let (tx, rx) = oneshot::channel();
    let cancel = Arc::new(Mutex::new(Some(tx)));
    let binding = bind_pair(
        dir.path(),
        BlockingAdv {
            barrier: barrier.clone(),
            cancel: cancel.clone(),
        },
        BlockingAdv {
            barrier: barrier.clone(),
            cancel,
        },
    );
    let writer = FakeWriter::new(
        ["初稿", "香草：第一版。"]
            .map(|line| Ok(draft(line)))
            .into(),
    );
    let review = BlockingChecks {
        review: revision_review([]),
        barrier,
    };
    let runtime = fixture_runtime_with_adv(
        db.clone(),
        writer,
        review,
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let mut active = runtime.open_foreground(&id).unwrap();
    let error = tokio::time::timeout(
        TURN_TIMEOUT,
        runtime.run_turn_in(&mut active, "", "cancel-revision", &|_| {}, Some(rx)),
    )
    .await
    .expect("cancellation must interrupt concurrent revision checks and ADV")
    .unwrap_err();
    active.close().await;
    assert!(error.is::<TurnCancelled>(), "{error:#}");
    assert!(db.history(&id).await.unwrap().is_empty());
    let attempts = db.attempts(&id).await.unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].status.as_str(), "cancelled");
    let stages = db.stages(&attempts[0].id).await.unwrap();
    let count = |name| stages.iter().filter(|s| s.stage == name).count();
    assert_eq!(count("writer_revision"), 1);
    assert_eq!(count("verification"), 0);
    assert_eq!(count("revision_continuity_1"), 0);
    assert_eq!(count("adv_selection"), 0);
    assert_eq!(count("adv_direction"), 0);
    assert_eq!(count("adv_discarded"), 0);
    assert_eq!(count("adv_decision"), 0);
}

#[tokio::test]
async fn synchronous_first_lane_failure_skips_unstarted_sibling() {
    struct SyncFailure;
    impl StructuredClient for SyncFailure {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "sync-failure"
        }
        fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            assert_eq!(request.name, "adv_selection");
            Box::pin(async {
                Err(nekos_inference::Error::RequestTimeout(
                    "selection failed immediately".into(),
                ))
            })
        }
    }

    struct UnexpectedDirection(Arc<AtomicUsize>);
    impl StructuredClient for UnexpectedDirection {
        fn backend_name(&self) -> &'static str {
            "fixture"
        }
        fn model_name(&self) -> &'static str {
            "unexpected-direction"
        }
        fn complete(&self, _request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { std::future::pending().await })
        }
    }

    let (dir, db) = database().await;
    let id = create(&db).await;
    let direction_calls = Arc::new(AtomicUsize::new(0));
    let binding = bind_pair(
        dir.path(),
        SyncFailure,
        UnexpectedDirection(direction_calls.clone()),
    );
    let runtime = fixture_runtime_with_adv(
        db.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let error = tokio::time::timeout(
        TURN_TIMEOUT,
        runtime.run_turn_with_progress(&id, "", "sync-first-fail", &|p| tx.send(p).unwrap()),
    )
    .await
    .expect("synchronous first-lane failure must not launch or wait for unstarted sibling")
    .unwrap_err();
    assert!(
        matches!(
            error.downcast_ref::<nekos_inference::Error>(),
            Some(nekos_inference::Error::RequestTimeout(message))
                if message == "selection failed immediately"
        ),
        "{error:#}"
    );
    let progress = std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    assert!(
        !progress.contains(&TurnProgress::AdvDirection),
        "{progress:?}"
    );
    assert_eq!(direction_calls.load(Ordering::SeqCst), 0);
}
