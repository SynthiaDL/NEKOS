#[path = "adv_direction.rs"]
mod direction;
#[path = "adv_references.rs"]
mod references;
use super::support::{
    FakeReviewClient, FakeWriter, database, draft, fixture_runtime, fixture_runtime_with_adv,
    isolated_turn_prompts, output,
};
use nekos::{
    components::{
        adv::{Binding, Checked, Repair, Settings},
        review::types::{VerificationResult, VerificationResultData},
        scenes::SceneFile,
        sessions,
    },
    orchestrator::{ImageState, TurnCancelled, TurnProgress},
};
use nekos_contracts::persistence::GenerationStage;
use nekos_inference::types::{CacheFuture, ModelOutput, StructuredClient, StructuredRequest};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

struct Camera {
    responses: Vec<Value>,
    calls: Arc<AtomicUsize>,
    waiting: Option<Arc<tokio::sync::Notify>>,
}

fn repair(instruction: &str) -> Repair<Checked> {
    Repair::new(std::num::NonZeroUsize::new(2).unwrap(), instruction.into())
        .check()
        .unwrap()
}

fn check_repair(
    original: &GenerationStage,
    previous: &GenerationStage,
    correction: &GenerationStage,
    scope: &str,
    instruction: &str,
) -> Value {
    assert_eq!(correction.stage, original.stage);
    assert_eq!(correction.usage, output::<_, ()>(()).usage);
    assert_eq!(correction.duration_ms, 7);
    let input =
        |s: &GenerationStage| serde_json::from_str::<Value>(s.input.as_deref().unwrap()).unwrap();
    let mut corrected = input(correction);
    let detail = corrected
        .as_object_mut()
        .unwrap()
        .remove("protocol_correction")
        .unwrap();
    assert_eq!(corrected, input(original));
    assert_eq!(detail["scope"], scope);
    assert_eq!(detail["instruction"], instruction);
    assert!(!detail["error"].as_str().unwrap().is_empty());
    assert_eq!(
        detail["rejected_output"],
        serde_json::from_str::<Value>(&previous.output).unwrap()
    );
    detail
}

impl StructuredClient for Camera {
    fn backend_name(&self) -> &'static str {
        "antigravity"
    }
    fn model_name(&self) -> &'static str {
        "fake-camera"
    }
    fn complete(&self, request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        assert_eq!(request.name, "adv_selection");
        let index = self.calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move {
            if let Some(waiting) = &self.waiting {
                waiting.notify_one();
                return std::future::pending().await;
            }
            let response = self.responses.get(index).ok_or_else(|| {
                nekos_inference::Error::InvalidModelOutput("fixture transport failure".into())
            })?;
            Ok(output(response.clone()))
        })
    }
}

fn camera(
    responses: Vec<Value>,
    waiting: Option<Arc<tokio::sync::Notify>>,
) -> (Binding<Box<dyn StructuredClient>>, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let client = Camera {
        responses,
        calls: calls.clone(),
        waiting,
    };
    (
        Settings::new("fixture selection".into(), repair("fix background"))
            .bind(Box::new(client) as Box<dyn StructuredClient>)
            .unwrap(),
        calls,
    )
}

async fn create(storage: &nekos_storage::Storage) -> String {
    let scene = SceneFile::new(
        2,
        "la-soleil-friday".into(),
        "测试".into(),
        "2026-09-03T12:00:00+09:00".into(),
        "开场".into(),
    )
    .check()
    .unwrap();
    sessions::create_session_from_scene(storage, &scene, "嘉祥")
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn adv_skips_the_original_draft_when_revising_and_replay_follows_the_fork() {
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let (binding, calls) = camera(
        vec![
            json!({"changes":[{"page":2,"background":"shop-day","narrative":"travel"}]}),
            json!({"changes":[{"page":1,"background":"unlisted","narrative":"continuous"}]}),
            json!({"changes":[]}),
        ],
        None,
    );
    let writer = FakeWriter::new(
        ["初稿", "终稿", "外出", "留下"]
            .map(|s| Ok(draft(s)))
            .into(),
    );
    let review = FakeReviewClient::passing(4);
    review.audits.lock().unwrap()[0]
        .as_mut()
        .unwrap()
        .requires_revision = true;
    review
        .verification
        .lock()
        .unwrap()
        .push_back(Ok(VerificationResult::new(VerificationResultData {
            proposal_rejections: vec![],
            passed: true,
            review: "通过".into(),
        })));
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        writer,
        review,
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let mut active = runtime.open_foreground(&id).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let first = runtime
        .run_turn_in(&mut active, "进店", "first", &|p| tx.send(p).unwrap(), None)
        .await
        .unwrap()
        .turn;
    assert_eq!(first.narrative, "终稿");
    assert!(std::iter::from_fn(|| rx.try_recv().ok()).any(|p| p == TurnProgress::AdvSelection));
    let cached = runtime.foreground_snapshot(&mut active).await.unwrap();
    let track = cached.adv.get(&first.turn_id).unwrap();
    assert_eq!(
        track.backgrounds().unwrap(),
        [Some("/adv/living-morning.png"), Some("/adv/shop-day.png")]
    );
    assert_eq!(json!(track.transitions()), json!([null, "travel"]));
    let attempts = storage.attempts(&id).await.unwrap();
    let stages = storage.stages(&attempts[0].id).await.unwrap();
    let stage = stages.iter().find(|s| s.stage == "adv_selection").unwrap();
    assert_eq!((stage.usage.cached_input_tokens, stage.duration_ms), (5, 7));
    let input: Value = serde_json::from_str(stage.input.as_ref().unwrap()).unwrap();
    assert_eq!(input["pages"], json!(["进店", "终稿"]));
    let decision = stages.iter().find(|s| s.stage == "adv_decision").unwrap();
    let details: Value = serde_json::from_str(&decision.output).unwrap();
    assert_eq!(details["track"]["transitions"], json!([null, "travel"]));
    assert_eq!(
        runtime
            .run_turn_in(&mut active, "忽略", "first", &|_| {}, None)
            .await
            .unwrap()
            .turn,
        first
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let second = runtime
        .run_turn_in(&mut active, "", "second", &|_| {}, None)
        .await
        .unwrap()
        .turn;
    let root = runtime.session_snapshot(&id).await.unwrap();
    let unlisted = root.adv.get(&second.turn_id).unwrap();
    assert_eq!(unlisted.backgrounds().unwrap(), [None]);
    assert_eq!(json!(unlisted.transitions()), json!([null]));
    let fork = sessions::fork_at_validating_planning(&storage, &id, Some(&first.turn_id))
        .await
        .unwrap();
    let branch = runtime.run_turn(&fork.id, "", "branch").await.unwrap();
    let cold = runtime.session_snapshot(&fork.id).await.unwrap();
    let inherited = cold.adv.get(&first.turn_id).unwrap();
    assert_eq!(json!(inherited.transitions()), json!([null, "travel"]));
    let stayed = cold.adv.get(&branch.turn_id).unwrap();
    assert_eq!(stayed.backgrounds().unwrap(), [Some("/adv/shop-day.png")]);
    assert_eq!(json!(stayed.transitions()), json!([null]));
    assert!(cold.adv.get(&second.turn_id).is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    drop(active);
    drop(runtime);
    drop(storage);
    let report = nekos_storage_migrate::audit(dir.path().join("world.sqlite3")).unwrap();
    assert!(
        report.data_checked && report.issues.is_empty(),
        "{report:?}"
    );
    assert_eq!(report.legacy_records, 0);
}

#[tokio::test]
async fn background_replay_distinguishes_time_skips_from_continuous_light_and_same_image_pages() {
    let (_dir, storage) = database().await;
    let id = create(&storage).await;
    let (binding, calls) = camera(
        vec![
            // A missing judgment and a cross-room light change both need correction.
            json!({"changes":[{"page":1,"background":"living-dawn"}]}),
            json!({"changes":[{"page":1,"background":"shop-day","narrative":"light"}]}),
            json!({"changes":[{"page":1,"background":"living-dawn","narrative":"light"}]}),
            json!({"changes":[{"page":1,"background":"living-morning","narrative":"continuous"}]}),
            json!({"changes":[
                {"page":1,"background":"living-morning","narrative":"skip"},
                {"page":3,"background":"living-morning","narrative":"skip"}
            ]}),
        ],
        None,
    );
    let writer = FakeWriter::new(
        [
            "[只剩下一点窗光。]",
            "[我看着天一点点亮了起来。]",
            "[敲门声把我惊醒了。]\n[已经早上了。]\n[一周后的早晨，我又在这里醒来。]",
        ]
        .map(|s| Ok(draft(s)))
        .into(),
    );
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        writer,
        FakeReviewClient::passing(3),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let light = runtime.run_turn(&id, "关灯。", "light").await.unwrap();
    let awake = runtime.run_turn(&id, "", "awake").await.unwrap();
    let fork = sessions::fork_at_validating_planning(&storage, &id, Some(&light.turn_id))
        .await
        .unwrap();
    let asleep = runtime.run_turn(&fork.id, "", "asleep").await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 5);

    let root = runtime.session_snapshot(&id).await.unwrap();
    let branch = runtime.session_snapshot(&fork.id).await.unwrap();
    for snapshot in [&root, &branch] {
        let first = snapshot.adv.get(&light.turn_id).unwrap();
        assert_eq!(
            first.backgrounds().unwrap(),
            [Some("/adv/living-dawn.png"); 2]
        );
        assert_eq!(json!(first.transitions()), json!(["light", null]));
        assert!(first.frames().is_none());
    }
    let sunrise = root.adv.get(&awake.turn_id).unwrap();
    let waking = branch.adv.get(&asleep.turn_id).unwrap();
    assert_eq!(
        sunrise.backgrounds().unwrap(),
        [Some("/adv/living-morning.png")]
    );
    assert_eq!(
        waking.backgrounds().unwrap(),
        [Some("/adv/living-morning.png"); 3]
    );
    assert_eq!(json!(sunrise.transitions()), json!(["gradual"]));
    assert_eq!(json!(waking.transitions()), json!(["skip", null, "skip"]));
    assert!(branch.adv.get(&awake.turn_id).is_none());
    assert!(root.adv.get(&asleep.turn_id).is_none());
}

#[tokio::test]
async fn committed_transitions_are_rechecked_on_both_background_routes() {
    for (kind, path) in [
        ("nekos.adv.backgrounds", "/changes/0"),
        ("nekos.adv.scenery", "/route/changes/0"),
    ] {
        let (dir, storage) = database().await;
        let id = create(&storage).await;
        let changes = json!([{"page":1,"background":"living-dawn","narrative":"continuous"}]);
        let (_fake, binding) = if kind == "nekos.adv.scenery" {
            let (fake, binding) = images::binding(
                dir.path(),
                &fixture_png(),
                selector(vec![
                    json!({"changes":changes,"additions":[],"predictions":[]}),
                ]),
                &nekos_test_fakes::ControlSpec::default(),
                images::policy(),
            );
            (Some(fake), binding)
        } else {
            (None, camera(vec![json!({"changes":changes})], None).0)
        };
        let runtime = fixture_runtime_with_adv(
            storage.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        let turn = runtime.run_turn(&id, "", "commit").await.unwrap();
        let snapshot = runtime.session_snapshot(&id).await.unwrap();
        let track = snapshot.adv.get(&turn.turn_id).unwrap();
        assert_eq!(json!(track.transitions()), json!(["gradual"]));
        let docs = storage
            .documents_at_turns(std::slice::from_ref(&turn.turn_id), kind)
            .await
            .unwrap();
        let original = docs[&turn.turn_id].payload().as_ref().unwrap();
        for (value, reason) in [
            (None, "missing field `narrative`"),
            (Some("gradual"), "unknown variant"),
            (Some("door"), "不同地点"),
        ] {
            let mut bad = original.clone();
            let change = bad.pointer_mut(path).unwrap().as_object_mut().unwrap();
            assert_eq!(change.remove("narrative"), Some(json!("continuous")));
            if let Some(value) = value {
                change.insert("narrative".into(), json!(value));
            }
            let changed =
                tokio_rusqlite::rusqlite::Connection::open(dir.path().join("world.sqlite3"))
                    .unwrap()
                    .execute(
                        "UPDATE commit_documents SET payload_json=?1 WHERE turn_id=?2 AND kind=?3",
                        [bad.to_string().as_str(), &turn.turn_id, kind],
                    )
                    .unwrap();
            assert_eq!(changed, 1);
            let Err(error) = runtime.session_snapshot(&id).await else {
                panic!("accepted invalid {kind} transition {value:?}");
            };
            assert!(format!("{error:#}").contains(reason), "{kind}: {error:#}");
        }
        runtime.shutdown().await;
    }
}

#[tokio::test]
async fn old_turns_remain_neutral_but_failed_selection_repairs_never_advance_the_head() {
    let (_dir, storage) = database().await;
    let id = create(&storage).await;
    let off = fixture_runtime(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
    )
    .unwrap();
    let old = off.run_turn(&id, "", "old").await.unwrap();
    let (binding, calls) = camera(
        [999, 888, 777]
            .map(|p| json!({"changes":[{"page":p,"background":"shop-day","narrative":"continuous"}]}))
            .into(),
        None,
    );
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let result = runtime.run_turn(&id, "", "bad").await;
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    assert!(snapshot.adv.get(&old.turn_id).is_none());
    let attempt = storage
        .attempts(&id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.request_id == "bad")
        .unwrap();
    let stages = storage.stages(&attempt.id).await.unwrap();
    let selections = stages
        .iter()
        .filter(|s| s.stage == "adv_selection")
        .collect::<Vec<_>>();
    assert_eq!(selections.len(), 3);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let input: Value = serde_json::from_str(selections[0].input.as_deref().unwrap()).unwrap();
    assert_eq!(input["start"], "unlisted");
    for pair in selections.windows(2) {
        let detail = check_repair(
            selections[0],
            pair[0],
            pair[1],
            "selection",
            "fix background",
        );
        assert!(detail["error"].as_str().unwrap().contains("换景页码"));
        assert!(detail.get("locked_shots").is_none());
    }
    assert_eq!(
        stages
            .iter()
            .filter(|s| s.stage == "adv_validation" && s.output.contains("换景页码"))
            .count(),
        3
    );
    assert!(!stages.iter().any(|s| s.stage == "adv_decision"));
    assert!(format!("{:#}", result.unwrap_err()).contains("换景页码"));
    assert_eq!(snapshot.story.session.last_turn_id, Some(old.turn_id));
    assert_eq!(attempt.status.as_str(), "failed");
}

#[tokio::test]
async fn cancellation_during_selection_never_publishes_a_turn() {
    let (_dir, storage) = database().await;
    let id = create(&storage).await;
    let started = Arc::new(tokio::sync::Notify::new());
    let (binding, _) = camera(vec![], Some(started.clone()));
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let turn = runtime.run_turn_cancellable(&id, "", "cancel", &|_| {}, Some(rx));
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        tokio::join!(turn, async {
            started.notified().await;
            tx.send(()).unwrap();
        })
    })
    .await
    .unwrap();
    assert!(result.unwrap_err().is::<TurnCancelled>());
    assert!(storage.history(&id).await.unwrap().is_empty());
    assert_eq!(
        storage.attempts(&id).await.unwrap()[0].status.as_str(),
        "cancelled"
    );
}

#[tokio::test]
async fn failed_call_is_traced_without_retry_or_stale_image() {
    let (_dir, storage) = database().await;
    let session = create(&storage).await;
    let (binding, calls) = camera(vec![], None);
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let config = runtime.debug_config();
    let settings = config.adv.as_ref().unwrap();
    assert_eq!(settings.binding.model, "fake-camera");
    assert_eq!(settings.protocol_repair_attempts, 2);
    assert!(
        !serde_json::to_string(&config)
            .unwrap()
            .contains("fixture selection")
    );
    assert!(
        !serde_json::to_string(&config)
            .unwrap()
            .contains("fix background")
    );
    let error = runtime
        .run_turn(&session, "测试输入", "error")
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("fixture transport failure"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(storage.history(&session).await.unwrap().is_empty());
    let attempts = storage.attempts(&session).await.unwrap();
    assert_eq!(attempts[0].status.as_str(), "failed");
    let stages = storage.stages(&attempts[0].id).await.unwrap();
    let failure = stages
        .iter()
        .find(|s| s.stage == "adv_selection_error")
        .unwrap();
    assert!(failure.input.as_ref().unwrap().contains("测试输入"));
    assert!(failure.output.contains("fixture transport failure"));
    assert_eq!(failure.usage.total_tokens, 0);
}

#[path = "../support/adv_images.rs"]
mod images;

fn fixture_png() -> Vec<u8> {
    solid_png(17)
}

fn solid_png(shade: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 1024, 576);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&vec![shade; 1024 * 576 * 3])
            .unwrap();
    }
    bytes
}

fn location(id: &str) -> Value {
    json!({"id":id,"title":id,"mode":"new_place","reference":null,
        "space":"木质栈桥与两排栏杆","condition":"清晨"})
}
fn stay() -> Value {
    json!({"changes":[],"additions":[],"predictions":[]})
}

fn visit(id: &str) -> Value {
    json!({"changes":[{"page":1,"background":id,"narrative":"travel"}],
        "additions":[location(id)],"predictions":[]})
}
fn selector(responses: Vec<Value>) -> Camera {
    Camera {
        responses,
        calls: Arc::default(),
        waiting: None,
    }
}

async fn read_authorized(
    access: nekos::orchestrator::ImageAccess,
    timeline: &nekos::components::adv::Timeline,
    asset: uuid::Uuid,
) -> Option<Vec<u8>> {
    access
        .for_branch(timeline)
        .await
        .unwrap()
        .read(asset)
        .expect("asset should be authorized on branch")
        .await
        .unwrap()
}

#[tokio::test]
async fn invalid_forecasts_never_retry_or_replace_the_actual_route() {
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let replies = [
        json!({
            "changes":[{"page":1,"background":"shop-day","narrative":"door"}],
            "additions":[], "predictions":["local-missing"]
        }),
        json!({
            "changes":[{"page":1,"background":"living-dawn","narrative":"travel"}],
            "additions":[{"id":"local-forecast"}], "predictions":["local-forecast"]
        }),
        json!({
            "changes":[], "additions":[], "predictions":{"unexpected":true}
        }),
    ];
    let camera = selector(replies.to_vec());
    let calls = camera.calls.clone();
    let (_fake, binding) = images::binding(
        dir.path(),
        &fixture_png(),
        camera,
        &nekos_test_fakes::ControlSpec::default(),
        images::policy(),
    );
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(replies.len()),
        FakeReviewClient::passing(replies.len()),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    for (i, (key, expected, transition)) in [
        ("unknown", "/adv/shop-day.png", Some("door")),
        ("incomplete", "/adv/living-dawn.png", Some("travel")),
        ("malformed", "/adv/living-dawn.png", None),
    ]
    .into_iter()
    .enumerate()
    {
        let turn = runtime.run_turn(&id, "", key).await.unwrap();
        let snapshot = runtime.session_snapshot(&id).await.unwrap();
        let track = snapshot.adv.get(&turn.turn_id).unwrap();
        assert_eq!(track.backgrounds().unwrap(), [Some(expected)]);
        assert_eq!(json!(track.transitions()), json!([transition]));
        assert_eq!(track.jobs().count(), 0);
        let locations = &track.details()["locations"];
        assert_eq!(locations["predictions"], json!([]));
        assert_eq!(locations["additions"], json!([]));
        let attempts = storage.attempts(&id).await.unwrap();
        let attempt = attempts.iter().find(|a| a.request_id == key).unwrap();
        let stages = storage.stages(&attempt.id).await.unwrap();
        let raw = stages.iter().find(|s| s.stage == "adv_selection").unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&raw.output).unwrap(),
            replies[i]
        );
        assert_eq!(
            serde_json::from_str::<Value>(raw.input.as_deref().unwrap()).unwrap()["locations"],
            json!([])
        );
        assert!(
            stages
                .iter()
                .any(|s| s.stage == "adv_prediction_validation")
        );
        assert!(!stages.iter().any(|s| s.stage == "adv_validation"));
    }
    assert_eq!(calls.load(Ordering::SeqCst), replies.len());
    runtime.shutdown().await;
}

#[tokio::test]
async fn committed_prediction_can_preload_on_its_branch_without_arrival_or_repeat() {
    use nekos_test_fakes::{ControlSpec, TurnControl, sidecar_path};
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let gate = dir.path().join("go");
    let ready = dir.path().join("ready");
    let spec = ControlSpec {
        evidence_dir: Some(dir.path().join("evidence")),
        default_turn: TurnControl {
            ready_file: Some(ready.clone()),
            start_reply_gate: Some(gate.clone()),
            ..TurnControl::default()
        },
        ..ControlSpec::default()
    };
    let camera = selector(vec![
        json!({"changes":[],"additions":[location("local-pier")],"predictions":["local-pier"]}),
        json!({"changes":[{"page":2,"background":"local-pier","narrative":"travel"}],
            "additions":[],"predictions":[]}),
        json!({"changes":[],"additions":[],"predictions":["living-dawn"]}),
    ]);
    let (fake, binding) =
        images::binding(dir.path(), &fixture_png(), camera, &spec, images::policy());
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(3),
        FakeReviewClient::passing(3),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let first = runtime.run_turn(&id, "秘密剧情", "one").await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while !ready.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(matches!(
        storage.own_session(&id),
        Err(nekos_storage::Error::SessionBusy(_))
    ));
    let initial = runtime.session_snapshot(&id).await.unwrap();
    let first_track = initial.adv.get(&first.turn_id).unwrap();
    let asset = first_track.jobs().next().unwrap().id();
    assert!(!initial.adv.arrived(asset));
    let mut images = runtime
        .image_access()
        .for_branch(&initial.adv)
        .await
        .unwrap();
    assert!(images.read(asset).is_some());
    assert!(images.ready().next().is_none());
    assert_eq!(images.pending().collect::<Vec<_>>(), [asset]);
    let unrelated = create(&storage).await;
    let unrelated = runtime.session_snapshot(&unrelated).await.unwrap();
    assert!(
        runtime
            .image_access()
            .for_branch(&unrelated.adv)
            .await
            .unwrap()
            .read(asset)
            .is_none()
    );
    assert_eq!(
        first_track.backgrounds().unwrap(),
        [Some("/adv/living-morning.png"); 2]
    );
    assert_eq!(json!(first_track.transitions()), json!([null, null]));
    let second = runtime.run_turn(&id, "出发", "two").await.unwrap();
    let arrived = runtime.session_snapshot(&id).await.unwrap();
    assert!(arrived.adv.arrived(asset));
    let arrival = arrived.adv.get(&second.turn_id).unwrap();
    assert_eq!(
        arrival.backgrounds().unwrap()[1].unwrap(),
        format!("/api/adv/{asset}")
    );
    assert_eq!(json!(arrival.transitions()), json!([null, "travel"]));
    let fork = sessions::fork_at_validating_planning(&storage, &id, Some(&first.turn_id))
        .await
        .unwrap();
    let inherited = runtime.session_snapshot(&fork.id).await.unwrap();
    assert!(!inherited.adv.arrived(asset));
    assert!(
        runtime
            .image_access()
            .for_branch(&inherited.adv)
            .await
            .unwrap()
            .read(asset)
            .is_some()
    );
    // A second runtime arriving on the fork competes for the same file lease.
    let (other_fake, other_binding) = images::binding(
        dir.path(),
        &fixture_png(),
        selector(vec![
            json!({"changes":[{"page":1,"background":"local-pier","narrative":"continuous"}],
                "additions":[],"predictions":[]}),
        ]),
        &ControlSpec::default(),
        images::policy(),
    );
    let other = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(other_binding),
    )
    .unwrap();
    // A reader on the shared prediction has no local queue entry at all.
    let mut observer = other
        .image_access()
        .for_branch(&inherited.adv)
        .await
        .unwrap();
    assert_eq!(observer.pending().collect::<Vec<_>>(), [asset]);
    let turn = other.run_turn(&fork.id, "", "arrival").await.unwrap();
    let other_fork = other.session_snapshot(&fork.id).await.unwrap();
    assert_eq!(
        json!(other_fork.adv.get(&turn.turn_id).unwrap().transitions()),
        json!(["cut"])
    );
    assert!(
        read_authorized(other.image_access(), &other_fork.adv, asset)
            .await
            .is_none()
    );
    assert_eq!(
        other.image_access().state(asset).await,
        ImageState::AnotherProcess
    );
    let mut peer = other
        .image_access()
        .for_branch(&other_fork.adv)
        .await
        .unwrap();
    assert_eq!(peer.pending().collect::<Vec<_>>(), [asset]);
    assert!(peer.ready().next().is_none());
    std::fs::write(gate, "ok").unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), images.wait_for_images())
        .await
        .unwrap();
    assert_eq!(images.ready().collect::<Vec<_>>(), [asset]);
    assert!(images.pending().next().is_none());
    let png = images.read(asset).unwrap().await.unwrap().unwrap();
    // No new turn or snapshot is needed on either reader.
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(observer.wait_for_images(), peer.wait_for_images());
    })
    .await
    .unwrap();
    for branch in [&peer, &observer] {
        assert_eq!(branch.ready().collect::<Vec<_>>(), [asset]);
        assert!(branch.pending().next().is_none());
        assert_eq!(branch.read(asset).unwrap().await.unwrap().unwrap(), png);
    }
    assert_eq!(other.image_access().state(asset).await, ImageState::Ready);
    assert!(!sidecar_path(other_fake.binary_path(), "turn-count").exists());
    other.shutdown().await;
    drop(other);
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let third = runtime.run_turn(&id, "", "three").await.unwrap();
    let resumed = runtime.session_snapshot(&id).await.unwrap();
    assert_eq!(
        resumed
            .adv
            .get(&third.turn_id)
            .unwrap()
            .jobs()
            .next()
            .unwrap()
            .id(),
        asset
    );
    assert_eq!(
        read_authorized(runtime.image_access(), &resumed.adv, asset)
            .await
            .unwrap(),
        png
    );
    runtime.shutdown().await;
    // On reload the cache alone grants nothing. Shared ancestor predictions
    // are eligible only with predictions enabled; arrivals remain readable.
    let sibling = sessions::fork_at_validating_planning(&storage, &id, Some(&first.turn_id))
        .await
        .unwrap();
    let (_reloaded_fake, reloaded_binding) = images::binding(
        dir.path(),
        &fixture_png(),
        selector(vec![]),
        &ControlSpec::default(),
        images::policy(),
    );
    let reloaded = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(0),
        FakeReviewClient::passing(0),
        isolated_turn_prompts(),
        Some(reloaded_binding),
    )
    .unwrap();
    let reloaded_fork = reloaded.session_snapshot(&sibling.id).await.unwrap();
    assert!(!reloaded_fork.adv.arrived(asset));
    let restored = reloaded
        .image_access()
        .for_branch(&reloaded_fork.adv)
        .await
        .unwrap();
    assert!(restored.read(asset).is_some());
    assert_eq!(restored.ready().collect::<Vec<_>>(), [asset]);
    reloaded.shutdown().await;
    drop(reloaded);
    let mut disabled = images::policy();
    disabled["predict"] = false.into();
    let (_disabled_fake, binding) = images::binding(
        dir.path(),
        &fixture_png(),
        selector(vec![]),
        &ControlSpec::default(),
        disabled,
    );
    let disabled = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(0),
        FakeReviewClient::passing(0),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let forked = disabled.session_snapshot(&sibling.id).await.unwrap();
    assert!(!forked.adv.arrived(asset));
    let denied = disabled
        .image_access()
        .for_branch(&forked.adv)
        .await
        .unwrap();
    assert!(denied.read(asset).is_none());
    assert!(denied.ready().next().is_none());
    let arrived = disabled.session_snapshot(&id).await.unwrap();
    let replay = arrived.adv.get(&third.turn_id).unwrap();
    assert_eq!(json!(replay.transitions()), json!([null]));
    assert_eq!(replay.details()["locations"]["predictions"], json!([]));
    assert_eq!(
        replay.backgrounds().unwrap(),
        [Some(format!("/api/adv/{asset}").as_str())]
    );
    let allowed = disabled
        .image_access()
        .for_branch(&arrived.adv)
        .await
        .unwrap();
    assert!(allowed.read(asset).is_some());
    assert_eq!(allowed.ready().collect::<Vec<_>>(), [asset]);
    disabled.shutdown().await;
    drop(disabled);
    assert_eq!(
        std::fs::read_to_string(sidecar_path(fake.binary_path(), "turn-count")).unwrap(),
        "1"
    );
    let input = std::fs::read_to_string(dir.path().join("evidence/request.json")).unwrap();
    assert!(input.contains("木质栈桥"));
    let request: Value = serde_json::from_str(&input).unwrap();
    assert_eq!(request["turn"]["input"].as_array().unwrap().len(), 1);
    assert!(input.contains("new_place"));
    for private in ["秘密剧情", "出发", "巧克力", "嘉祥", "local-pier"] {
        assert!(!input.contains(private));
    }
    let attempts = storage.attempts(&id).await.unwrap();
    let third_attempt = attempts.iter().find(|a| a.request_id == "three").unwrap();
    let stages = storage.stages(&third_attempt.id).await.unwrap();
    let selection = stages.iter().find(|s| s.stage == "adv_selection").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&selection.output).unwrap()["predictions"],
        json!(["living-dawn"])
    );
    assert!(!stages.iter().any(|s| s.stage == "adv_validation"));
    let attempt = attempts
        .iter()
        .find(|a| a.kind == nekos_contracts::persistence::AttemptKind::Prewarm)
        .unwrap();
    assert_eq!(attempt.status.as_str(), "completed");
    assert_eq!(
        attempt.parent_turn_id.as_deref(),
        Some(first.turn_id.as_str())
    );
    let stages = storage.stages(&attempt.id).await.unwrap();
    assert_eq!(stages[0].stage, "adv_image");
    assert_eq!(stages[0].usage.total_tokens, 20);
    assert_eq!(stages[0].instructions_bytes, Some(0));
    assert_eq!(stages[0].physical_input_tokens, Some(17));
    assert!(stages[0].input.as_ref().unwrap().contains("木质栈桥"));
    drop(runtime);
    drop(storage);
    let audit = nekos_storage_migrate::audit(dir.path().join("world.sqlite3")).unwrap();
    assert!(audit.issues.is_empty(), "{audit:?}");
}

#[tokio::test]
async fn budget_reserves_demand_and_retries_only_before_submission() {
    use nekos_test_fakes::{ControlSpec, InitControl, sidecar_path};
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let spec = ControlSpec {
        init: InitControl {
            fail_first: true,
            ..InitControl::default()
        },
        ..ControlSpec::default()
    };
    let mut policy = images::policy();
    policy["budget"] = 3.into();
    policy["forecast_budget"] = 1.into();
    let camera = selector(vec![
        json!({"changes":[{"page":1,"background":"local-z","narrative":"travel"}],
        "additions":[location("local-a"),location("local-z"),location("local-b")],"predictions":["local-a","local-b"]}),
        visit("local-sea"),
    ]);
    let (fake, binding) = images::binding(dir.path(), &fixture_png(), camera, &spec, policy);
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(2),
        FakeReviewClient::passing(2),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let first = runtime.run_turn(&id, "", "one").await.unwrap();
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    let branch = runtime
        .image_access()
        .for_branch(&snapshot.adv)
        .await
        .unwrap();
    let mut states = std::collections::BTreeMap::new();
    for job in snapshot.adv.get(&first.turn_id).unwrap().jobs() {
        let _ = branch.read(job.id()).unwrap().await.unwrap();
        states.insert(job.title(), runtime.image_access().state(job.id()).await);
    }
    assert_eq!(states["local-z"], ImageState::Ready);
    assert_eq!(states["local-a"], ImageState::Ready);
    assert_eq!(states["local-b"], ImageState::Limited);
    let second = runtime.run_turn(&id, "", "two").await.unwrap();
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    let asset = snapshot
        .adv
        .get(&second.turn_id)
        .unwrap()
        .jobs()
        .next()
        .unwrap()
        .id();
    assert!(
        read_authorized(runtime.image_access(), &snapshot.adv, asset)
            .await
            .is_none()
    );
    assert_eq!(
        runtime.image_access().state(asset).await,
        ImageState::Limited
    );
    runtime.shutdown().await;
    assert_eq!(
        std::fs::read_to_string(sidecar_path(fake.binary_path(), "turn-count")).unwrap(),
        "2"
    );
}

#[tokio::test]
async fn ambiguous_submission_needs_explicit_retry_and_shutdown_reaps_peer() {
    use nekos_test_fakes::{ControlSpec, TurnControl, sidecar_path};
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let ready = dir.path().join("blocked");
    let control = ControlSpec {
        turns: vec![
            TurnControl {
                eof: true,
                ..TurnControl::default()
            },
            TurnControl {
                emit_forbidden_tool: true,
                ..TurnControl::default()
            },
            TurnControl {
                ready_file: Some(ready.clone()),
                start_reply_gate: Some(dir.path().join("never")),
                ..TurnControl::default()
            },
        ],
        ..ControlSpec::default()
    };
    let (fake, binding) = images::binding(
        dir.path(),
        &fixture_png(),
        selector(vec![visit("local-station"), stay()]),
        &control,
        images::policy(),
    );
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(2),
        FakeReviewClient::passing(2),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let first = runtime.run_turn(&id, "", "one").await.unwrap();
    let mut session = runtime.open_foreground(&id).unwrap();
    let snapshot = runtime.foreground_snapshot(&mut session).await.unwrap();
    let asset = snapshot
        .adv
        .get(&first.turn_id)
        .unwrap()
        .jobs()
        .next()
        .unwrap()
        .id();
    let counter = sidecar_path(fake.binary_path(), "turn-count");
    for count in [1, 2] {
        assert!(
            read_authorized(runtime.image_access(), &snapshot.adv, asset)
                .await
                .is_none()
        );
        assert_eq!(
            runtime.image_access().state(asset).await,
            ImageState::Failed
        );
        assert_eq!(
            std::fs::read_to_string(&counter).unwrap(),
            count.to_string()
        );
        runtime
            .retry_images(&session, &first.turn_id)
            .await
            .unwrap();
    }
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while !ready.exists() {
            tokio::task::yield_now().await;
        }
        runtime.release_images(&id).await;
    })
    .await
    .unwrap();
    assert_eq!(
        runtime.image_access().state(asset).await,
        ImageState::Cancelled
    );
    let attempts = storage.attempts(&id).await.unwrap();
    let mut charged = Vec::new();
    for a in attempts.iter().filter(|a| a.status.as_str() == "failed") {
        for stage in storage.stages(&a.id).await.unwrap() {
            if stage.stage == "adv_image" {
                charged.push(stage.usage.total_tokens);
            }
        }
    }
    assert_eq!(charged, [20], "the rejected tool still has a receipt");
    session.close().await;
    runtime.run_turn(&id, "", "after-switch").await.unwrap();
    let after = runtime.session_snapshot(&id).await.unwrap();
    assert!(
        read_authorized(runtime.image_access(), &after.adv, asset)
            .await
            .is_none()
    );
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "3");
    runtime.shutdown().await;
    assert_eq!(storage.history(&id).await.unwrap().len(), 2);
    assert!(
        storage
            .attempts(&id)
            .await
            .unwrap()
            .iter()
            .any(|a| a.status.as_str() == "cancelled")
    );
}

#[tokio::test]
async fn concurrent_workers_share_budget_and_queued_arrival_overtakes_forecast() {
    use nekos_test_fakes::{ControlSpec, TurnControl, sidecar_path};
    let (dir, storage) = database().await;
    let session = create(&storage).await;
    let gate = dir.path().join("release");
    let spec = ControlSpec {
        turns: ["first", "second"]
            .map(|name| TurnControl {
                ready_file: Some(dir.path().join(name)),
                start_reply_gate: Some(gate.clone()),
                ..TurnControl::default()
            })
            .into(),
        ..ControlSpec::default()
    };
    let mut policy = images::policy();
    policy["concurrency"] = 2.into();
    policy["forecast_budget"] = 3.into();
    let camera = selector(vec![
        json!({"changes":[],"additions":[location("local-a"),location("local-b"),location("local-c")],
               "predictions":["local-a","local-b","local-c"]}),
        json!({"changes":[{"page":1,"background":"local-c","narrative":"travel"}],
            "additions":[location("local-d")],"predictions":["local-d"]}),
        visit("local-z"),
    ]);
    let (fake, binding) = images::binding(dir.path(), &fixture_png(), camera, &spec, policy);
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(3),
        FakeReviewClient::passing(3),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let first = runtime.run_turn(&session, "", "first").await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while !dir.path().join("first").exists() || !dir.path().join("second").exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let second = runtime.run_turn(&session, "到达", "second").await.unwrap();
    let third = runtime.run_turn(&session, "", "third").await.unwrap();
    assert_eq!(
        std::fs::read_to_string(sidecar_path(fake.binary_path(), "turn-count")).unwrap(),
        "2"
    );
    let snapshot = runtime.session_snapshot(&session).await.unwrap();
    let track = |turn: &str| snapshot.adv.get(turn).unwrap();
    let forecast = track(&first.turn_id)
        .jobs()
        .find(|job| job.title() == "local-c")
        .unwrap();
    let arrival = track(&second.turn_id)
        .jobs()
        .find(|job| !job.predicted())
        .unwrap();
    assert_eq!(forecast.id(), arrival.id());
    assert_eq!(
        runtime.image_access().state(arrival.id()).await,
        ImageState::Queued
    );
    std::fs::write(gate, "ok").unwrap();
    let branch = runtime
        .image_access()
        .for_branch(&snapshot.adv)
        .await
        .unwrap();
    for job in [arrival, track(&third.turn_id).jobs().next().unwrap()] {
        assert!(branch.read(job.id()).unwrap().await.unwrap().is_some());
    }
    let last = track(&second.turn_id)
        .jobs()
        .find(|job| job.predicted())
        .unwrap();
    assert!(branch.read(last.id()).unwrap().await.unwrap().is_none());
    assert_eq!(
        runtime.image_access().state(last.id()).await,
        ImageState::Limited
    );
    runtime.shutdown().await;
}

#[tokio::test]
async fn timed_out_picture_keeps_the_committed_turn_and_does_not_resubmit() {
    use nekos_test_fakes::{ControlSpec, TurnControl, sidecar_path};
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let spec = ControlSpec {
        default_turn: TurnControl {
            start_reply_gate: Some(dir.path().join("never")),
            ..TurnControl::default()
        },
        ..ControlSpec::default()
    };
    let mut policy = images::policy();
    policy["predict"] = false.into();
    policy["budget"] = 1.into();
    policy["timeout_seconds"] = 3.into();
    let (fake, binding) = images::binding(
        dir.path(),
        &fixture_png(),
        selector(vec![visit("local-road")]),
        &spec,
        policy,
    );
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let first = runtime.run_turn(&id, "", "one").await.unwrap();
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    let asset = snapshot
        .adv
        .get(&first.turn_id)
        .unwrap()
        .jobs()
        .next()
        .unwrap()
        .id();
    assert!(
        read_authorized(runtime.image_access(), &snapshot.adv, asset)
            .await
            .is_none()
    );
    assert_eq!(
        runtime.image_access().state(asset).await,
        ImageState::Failed
    );
    runtime.shutdown().await;
    assert_eq!(storage.history(&id).await.unwrap().len(), 1);
    assert_eq!(
        std::fs::read_to_string(sidecar_path(fake.binary_path(), "turn-count")).unwrap(),
        "1"
    );
    let attempts = storage.attempts(&id).await.unwrap();
    let failed = attempts
        .iter()
        .find(|a| a.status.as_str() == "failed")
        .unwrap();
    let stages = storage.stages(&failed.id).await.unwrap();
    assert!(stages[0].output.contains("超时"));
}

#[tokio::test]
async fn image_context_thresholds_keep_the_receipt_and_never_replay_on_restart() {
    use nekos_test_fakes::{ControlSpec, sidecar_path};
    for (window, upstream_limit, expected, published) in [
        (20, false, "context_limit_exceeded", false),
        (22, false, "context_warning", true),
        (128_000, true, "context_limit_exceeded", false),
    ] {
        let (dir, storage) = database().await;
        let id = create(&storage).await;
        let limit = nekos_inference::ContextLimitPolicy::new(window, 0.8, 0.85).unwrap();
        let control = ControlSpec {
            default_turn: nekos_test_fakes::TurnControl {
                image_context_exceeded: upstream_limit,
                ..Default::default()
            },
            ..ControlSpec::default()
        };
        let (fake, binding) = images::binding_with_limit(
            dir.path(),
            &fixture_png(),
            selector(vec![visit("local-square")]),
            &control,
            images::policy(),
            limit,
        );
        let runtime = fixture_runtime_with_adv(
            storage.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        let turn = runtime.run_turn(&id, "", "first").await.unwrap();
        let snapshot = runtime.session_snapshot(&id).await.unwrap();
        let asset = snapshot
            .adv
            .get(&turn.turn_id)
            .unwrap()
            .jobs()
            .next()
            .unwrap()
            .id();
        assert_eq!(
            read_authorized(runtime.image_access(), &snapshot.adv, asset)
                .await
                .is_some(),
            published
        );
        runtime.shutdown().await;
        drop(runtime);
        let attempt = storage
            .attempts(&id)
            .await
            .unwrap()
            .into_iter()
            .find(|a| a.kind == nekos_contracts::persistence::AttemptKind::Prewarm)
            .unwrap();
        let stages = storage.stages(&attempt.id).await.unwrap();
        assert_eq!(stages[0].context_window, Some(window));
        assert_eq!(stages.iter().map(|s| s.usage.total_tokens).sum::<u64>(), 20);
        assert!(stages.iter().any(|s| s.stage == expected));
        assert_eq!(
            std::fs::read_to_string(sidecar_path(fake.binary_path(), "turn-count")).unwrap(),
            "1"
        );

        let (second, binding) = images::binding(
            dir.path(),
            &fixture_png(),
            selector(vec![stay()]),
            &ControlSpec::default(),
            images::policy(),
        );
        let runtime = fixture_runtime_with_adv(
            storage.clone(),
            FakeWriter::successful(1),
            FakeReviewClient::passing(1),
            isolated_turn_prompts(),
            Some(binding),
        )
        .unwrap();
        runtime.run_turn(&id, "", "restart").await.unwrap();
        let restarted = runtime.session_snapshot(&id).await.unwrap();
        assert_eq!(
            read_authorized(runtime.image_access(), &restarted.adv, asset)
                .await
                .is_some(),
            published
        );
        let counter = sidecar_path(second.binary_path(), "turn-count");
        assert!(!counter.exists());
        if !published {
            let session = runtime.open_foreground(&id).unwrap();
            runtime.retry_images(&session, &turn.turn_id).await.unwrap();
            assert!(
                read_authorized(runtime.image_access(), &restarted.adv, asset)
                    .await
                    .is_some()
            );
            assert_eq!(std::fs::read_to_string(counter).unwrap(), "1");
        }
        runtime.shutdown().await;
    }
}

#[tokio::test]
async fn changing_credentials_discards_inflight_picture_without_losing_usage() {
    use nekos_test_fakes::{ControlSpec, TurnControl, sidecar_path};
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let root = dir.path();
    let ready = root.join("submitted");
    let gate = root.join("reply");
    let spec = ControlSpec {
        default_turn: TurnControl {
            ready_file: Some(ready.clone()),
            start_reply_gate: Some(gate.clone()),
            ..TurnControl::default()
        },
        ..ControlSpec::default()
    };
    let (fake, binding) = images::binding(
        root,
        &fixture_png(),
        selector(vec![visit("local-cafe")]),
        &spec,
        images::policy(),
    );
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let turn = runtime.run_turn(&id, "", "start").await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while !ready.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let env = nekos_inference::backends::environment::CliEnvironment::new(
        root.join("profile"),
        root.join("work"),
        vec![],
    )
    .resolve(root, "codex-app-server")
    .unwrap();
    let prior = env
        .prepare(&fake.binary_string(), "codex-app-server")
        .unwrap();
    prior
        .begin_authentication_change()
        .unwrap()
        .finish()
        .unwrap();
    assert!(prior.check_identity().is_err());
    std::fs::write(gate, "go").unwrap();
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    let asset = snapshot
        .adv
        .get(&turn.turn_id)
        .unwrap()
        .jobs()
        .next()
        .unwrap()
        .id();
    assert!(
        read_authorized(runtime.image_access(), &snapshot.adv, asset)
            .await
            .is_none()
    );
    runtime.shutdown().await;
    assert_eq!(
        std::fs::read_to_string(sidecar_path(fake.binary_path(), "turn-count")).unwrap(),
        "1"
    );
    let attempt = storage
        .attempts(&id)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.kind == nekos_contracts::persistence::AttemptKind::Prewarm)
        .unwrap();
    assert_eq!(attempt.status.as_str(), "failed");
    assert_eq!(
        storage.stages(&attempt.id).await.unwrap()[0]
            .usage
            .total_tokens,
        20
    );
}

#[tokio::test]
async fn invalid_and_equivalent_player_changes_preserve_inflight_pictures() {
    use nekos_test_fakes::{ControlSpec, TurnControl, sidecar_path};
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let ready = dir.path().join("submitted");
    let spec = ControlSpec {
        default_turn: TurnControl {
            ready_file: Some(ready.clone()),
            start_reply_gate: Some(dir.path().join("never")),
            ..TurnControl::default()
        },
        ..ControlSpec::default()
    };
    let (fake, binding) = images::binding(
        dir.path(),
        &fixture_png(),
        selector(vec![visit("local-lake")]),
        &spec,
        images::policy(),
    );
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let mut session = runtime.open_foreground(&id).unwrap();
    let execution = runtime
        .run_turn_in(&mut session, "", "lake", &|_| {}, None)
        .await
        .unwrap();
    let before = runtime.foreground_snapshot(&mut session).await.unwrap();
    let asset = before
        .adv
        .get(&execution.turn.turn_id)
        .unwrap()
        .jobs()
        .next()
        .unwrap()
        .id();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while !ready.exists() {
            tokio::task::yield_now().await;
        }
        let error = runtime
            .set_foreground_player(&mut session, " \t")
            .await
            .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<nekos_storage::Error>(),
            Some(nekos_storage::Error::InvalidPlayerCharacter)
        ));
        assert_eq!(
            runtime.image_access().state(asset).await,
            ImageState::Generating
        );
        runtime
            .set_foreground_player(&mut session, " 嘉祥 ")
            .await
            .unwrap();
        assert_eq!(
            runtime.image_access().state(asset).await,
            ImageState::Generating
        );
        let preserved = runtime.foreground_snapshot(&mut session).await.unwrap();
        assert!(Arc::ptr_eq(&before.story, &preserved.story));
        assert_eq!(
            storage.boundary(&id).await.unwrap(),
            before.story.session.boundary()
        );
        runtime
            .set_foreground_player(&mut session, " 香草 ")
            .await
            .unwrap();
    })
    .await
    .unwrap();
    assert_eq!(
        runtime.image_access().state(asset).await,
        ImageState::Cancelled
    );
    let after = runtime.foreground_snapshot(&mut session).await.unwrap();
    assert_eq!(after.story.session.player_character, "香草");
    assert_eq!(
        after.story.session.context_revision,
        before.story.session.context_revision + 1
    );
    assert_eq!(
        after.story.session.last_turn_id,
        before.story.session.last_turn_id
    );
    assert_eq!(
        std::fs::read_to_string(sidecar_path(fake.binary_path(), "turn-count")).unwrap(),
        "1"
    );
    session.close().await;
    runtime.shutdown().await;
}

#[tokio::test]
async fn reused_locations_respect_the_current_player_on_selection_and_manual_retry() {
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let mut park = visit("local-park");
    park["additions"][0]["space"] = json!("香草花园");
    let (_fake, binding) = images::binding(
        dir.path(),
        &fixture_png(),
        selector(vec![park, stay(), stay()]),
        &nekos_test_fakes::ControlSpec::default(),
        images::policy(),
    );
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(2),
        FakeReviewClient::passing(2),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let first = runtime.run_turn(&id, "", "one").await.unwrap();
    let mut session = runtime.open_foreground(&id).unwrap();
    runtime
        .set_foreground_player(&mut session, "香草")
        .await
        .unwrap();
    let error = runtime
        .retry_images(&session, &first.turn_id)
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("主控名"));
    let error = runtime
        .run_turn_in(&mut session, "", "two", &|_| {}, None)
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("主控名"));
    assert_eq!(storage.history(&id).await.unwrap().len(), 1);
    runtime.shutdown().await;
}

#[tokio::test]
async fn assembly_requires_transport_for_enabled_image_generation() {
    use nekos::components::adv::{Painting, Policy};
    let (_dir, storage) = database().await;
    let painting = Painting::new(
        "model".into(),
        "medium".into(),
        "draw".into(),
        images::policy()
            .try_into::<Policy>()
            .unwrap()
            .check()
            .unwrap(),
    )
    .check()
    .unwrap();
    let binding = Settings::new("discover".into(), repair("fix background"))
        .with_painting(painting)
        .bind(Box::new(selector(vec![])) as Box<dyn StructuredClient>)
        .unwrap();
    let Err(err) = fixture_runtime_with_adv(
        storage,
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    ) else {
        panic!("missing image client accepted")
    };
    assert!(err.to_string().contains("prepared image client"));
}
