use super::*;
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

#[tokio::test]
async fn parallel_direction_only_uses_visible_pages_replays_on_fork_and_bills_once() {
    let (dir, db) = database().await;
    let id = create(&db).await;
    let (binding, calls) = binding(
        dir.path(),
        vec![json!({"changes":[]}); 3],
        vec![
            json!({"edits":[{"p":2,"op":"cut","who":["巧克力","香草"]},{"p":3,"op":"look","who":["香草"]}]}),
            json!({"edits":[{"p":1,"op":"out","who":["香草"]}]}),
            json!({"edits":[{"p":1,"op":"near","who":["香草"]}]}),
        ],
        Failure::Abort,
        None,
    );
    let writer = FakeWriter::new(
        [
            "[巧克力和香草站在一起。]\n红豆：*从门外喊*早。\n巧克力：*笑*早！",
            "[香草走了。]",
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
    assert!(cold.adv.permits_actor("vanilla"));
    assert!(!cold.adv.permits_actor("azuki"));
    assert!(!cold.adv.permits_actor("../vanilla"));
    let frames = json!(track.frames());
    assert_eq!(frames[0]["actors"], json!([]));
    assert_eq!(
        frames[2]["actors"][1],
        json!({"id":"vanilla","x":69,"focus":true})
    );
    assert_eq!(frames[2]["actors"][0]["focus"], false);
    assert_eq!(frames[3]["actors"], frames[1]["actors"]);
    assert_eq!(frames[3]["cue"], "hold");
    let stages = db
        .stages(&db.attempts(&id).await.unwrap()[0].id)
        .await
        .unwrap();
    let stage = stages.iter().find(|s| s.stage == "adv_direction").unwrap();
    let input: Value = serde_json::from_str(stage.input.as_ref().unwrap()).unwrap();
    assert_eq!(input["pages"][0], json!([1, "早"]));
    assert_eq!(input["input_pages"], 1);
    assert_eq!(input.as_object().unwrap().len(), 6);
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
    let fork = sessions::fork_at_validating_planning(&db, &id, Some(&first.turn_id))
        .await
        .unwrap();
    let new = runtime.run_turn(&fork.id, "", "branch").await.unwrap();
    let branch = runtime.session_snapshot(&fork.id).await.unwrap();
    assert!(branch.adv.get(&other.turn_id).is_none());
    let frames = json!(branch.adv.get(&new.turn_id).unwrap().frames());
    assert_eq!(frames[0]["camera"], "near");
    let stages = db
        .stages(&db.attempts(&fork.id).await.unwrap()[0].id)
        .await
        .unwrap();
    let req = stages.iter().find(|s| s.stage == "adv_direction").unwrap();
    let data: Value = serde_json::from_str(req.input.as_ref().unwrap()).unwrap();
    assert_eq!(data["previous"], json!(["巧克力", "香草"]));
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    drop(runtime);
    drop(db);
    let report = nekos_storage_migrate::audit(dir.path().join("world.sqlite3")).unwrap();
    assert!(report.issues.is_empty(), "{report:?}");
}

#[tokio::test]
async fn bad_direction_cannot_erase_valid_background_and_cancellation_never_commits() {
    let (dir, db) = database().await;
    let id = create(&db).await;
    let (bad, _) = binding(
        dir.path(),
        vec![json!({"changes":[{"page":1,"background":"shop-day"}]})],
        vec![json!({"edits":[{"p":33,"op":"in","who":["红豆"]}]})],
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
        vec![json!({"edits":[{"p":1,"op":"lift","who":["红豆"]}]})],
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
