use super::{
    FakeReviewClient, FakeWriter, ImageState, create, database, fixture_png, fixture_runtime,
    fixture_runtime_with_adv, images, isolated_turn_prompts, read_authorized, selector, solid_png,
    visit,
};
use nekos::components::{adv::Catalog, sessions};
use nekos_test_fakes::{ControlSpec, TurnControl, sidecar_path};
use serde_json::{Value, json};
use std::{fs, io::Cursor, path::Path, sync::Arc, time::Duration};

fn variation(id: &str, reference: &str) -> Value {
    json!({
        "changes":[{"page":1, "background":id, "narrative":"continuous"}],
        "additions":[{"id":id, "title":"晚景", "mode":"variation",
                      "reference":reference, "space":null, "condition":"夜晚"}],
        "predictions":[]
    })
}

fn reference_catalog(root: &Path) -> Arc<Catalog> {
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/config/assets");
    let manifest = root.join("manifest.json");
    fs::copy(assets.join("backgrounds/manifest.json"), &manifest).unwrap();
    for (name, shade) in [
        ("living-morning", 21),
        ("living-dawn", 42),
        ("shop-day", 63),
    ] {
        fs::write(root.join(format!("{name}.png")), solid_png(shade)).unwrap();
    }
    Catalog::load(
        &manifest,
        &assets.join("characters/v1-internal/manifest.json"),
        "fixture",
        "Offline fixture",
    )
    .unwrap()
}

fn check_attachment(dir: &Path, shade: u8, mode: &str) {
    let request: Value =
        serde_json::from_slice(&fs::read(dir.join("request.json")).unwrap()).unwrap();
    let input = request["turn"]["input"].as_array().unwrap();
    assert_eq!(input.len(), 2);
    let prompt = input[0]["text"].as_str().unwrap();
    let visual: Value = serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
    assert_eq!(visual["mode"], mode);
    assert_eq!(visual["space"].is_null(), mode == "variation");
    if mode == "new_angle" {
        assert_eq!(visual["reference_view"], "facing the table");
        assert_eq!(visual["space"], "从桌边面向大门");
    } else {
        assert!(visual.get("reference_view").is_none());
    }
    assert!(visual.get("original_view").is_none());
    for private in ["秘密剧情", "嘉祥", "local-", "data:image/", ".png"] {
        assert!(!prompt.contains(private));
    }
    let bytes = fs::read(dir.join("reference.png")).unwrap();
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels).unwrap();
    assert_eq!((frame.width, frame.height), (1024, 576));
    assert!(pixels[..frame.buffer_size()].iter().all(|&v| v == shade));
}

#[tokio::test]
async fn legacy_background_becomes_an_independent_base_only_after_offline_upgrade() {
    let (dir, storage) = database().await;
    let path = dir.path().join("world.sqlite3");
    let id = create(&storage).await;
    let runtime = fixture_runtime(
        storage,
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
    )
    .unwrap();
    let turn = runtime.run_turn(&id, "", "old").await.unwrap();
    let asset = uuid::Uuid::now_v7();
    let record = json!({
        "route":{"status":"selected", "start":"living-morning", "pages":1, "input_pages":0,
            "changes":[{"page":1,"background":"local-old-room"}]},
        "locations":{"predictions":[], "additions":[{"asset":asset, "visual":{
            "id":"local-old-room","title":"原房间","space":"靠墙的长桌","condition":"白天"
        }}]}
    });
    tokio_rusqlite::rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO commit_documents VALUES (?1,'nekos.adv.scenery',1,?2)",
            [&turn.turn_id, &record.to_string()],
        )
        .unwrap();
    let cache = dir.path().join("world.sqlite3.adv");
    fs::create_dir_all(&cache).unwrap();
    fs::write(cache.join(format!("{asset}.png")), solid_png(80)).unwrap();
    let Err(error) = runtime.session_snapshot(&id).await else {
        panic!("runtime accepted legacy scenery without explicit migration");
    };
    assert!(
        error
            .to_string()
            .contains("nekos.adv.scenery: unsupported version 1"),
        "{error}"
    );
    runtime.shutdown().await;
    drop(runtime);
    nekos_storage_migrate::apply(&path).unwrap();

    let evidence = dir.path().join("evidence");
    let spec = ControlSpec {
        evidence_dir: Some(evidence.clone()),
        ..ControlSpec::default()
    };
    let (_fake, binding) = images::binding(
        dir.path(),
        &fixture_png(),
        selector(vec![variation("local-rain", "local-old-room")]),
        &spec,
        images::policy(),
    );
    let runtime = fixture_runtime_with_adv(
        nekos_storage::Storage::open(&path).await.unwrap(),
        FakeWriter::successful(1),
        FakeReviewClient::passing(1),
        isolated_turn_prompts(),
        Some(binding),
    )
    .unwrap();
    let child = runtime.run_turn(&id, "", "after-upgrade").await.unwrap();
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    assert!(snapshot.adv.arrived(asset));
    let old = snapshot.adv.get(&turn.turn_id).unwrap();
    let variation = snapshot.adv.get(&child.turn_id).unwrap();
    assert_eq!(json!(old.transitions()), json!(["cut"]));
    assert_eq!(json!(variation.transitions()), json!(["gradual"]));
    let child_id = variation.jobs().next().unwrap().id();
    assert!(
        read_authorized(runtime.image_access(), &snapshot.adv, child_id)
            .await
            .is_some()
    );
    check_attachment(&evidence, 80, "variation");
    runtime.shutdown().await;
}

#[tokio::test]
async fn reference_follows_original_camera_pixels_and_branch_history() {
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let spec = ControlSpec {
        evidence_dir: Some(dir.path().join("evidence")),
        ..ControlSpec::default()
    };
    let evidence = spec.evidence_dir.as_ref().unwrap();
    let angle = json!({
        "changes":[{"page":1,"background":"local-reverse","narrative":"continuous"}],
        "additions":[{"id":"local-reverse","title":"反向","mode":"new_angle",
            "reference":"local-night","space":"从桌边面向大门","condition":"白天"}],
        "predictions":[]
    });
    let night = variation("local-reverse-night", "local-reverse");
    let camera = selector(vec![
        variation("local-night", "living-dawn"),
        angle,
        night.clone(),
        // The sibling still cannot use this camera after correction.
        night.clone(),
        night,
    ]);
    let (fake, binding) =
        images::binding(dir.path(), &solid_png(84), camera, &spec, images::policy());
    let mut prompts = isolated_turn_prompts();
    prompts.catalog = reference_catalog(dir.path());
    let runtime = fixture_runtime_with_adv(
        storage.clone(),
        FakeWriter::successful(4),
        FakeReviewClient::passing(4),
        prompts,
        Some(binding),
    )
    .unwrap();
    // A built-in variation points to a different PNG. A later change of
    // camera must not use the generated variation as its source, either.
    let mut fork = None;
    for (key, expected, shade, mode, transition) in [
        ("night", "living-morning", 21, "variation", "gradual"),
        ("reverse", "living-morning", 21, "new_angle", "cut"),
        (
            "reverse-night",
            "local-reverse",
            105,
            "variation",
            "gradual",
        ),
    ] {
        if key == "reverse" {
            fs::write(
                sidecar_path(fake.binary_path(), "image.png"),
                solid_png(105),
            )
            .unwrap();
        }
        let turn = runtime.run_turn(&id, "秘密剧情", key).await.unwrap();
        let snapshot = runtime.session_snapshot(&id).await.unwrap();
        let track = snapshot.adv.get(&turn.turn_id).unwrap();
        assert_eq!(json!(track.transitions()), json!([transition, null]));
        let asset = track.jobs().next().unwrap().id();
        assert_eq!(
            track.details()["locations"]["additions"][0]["visual"]["reference"],
            expected
        );
        assert!(
            read_authorized(runtime.image_access(), &snapshot.adv, asset)
                .await
                .is_some()
        );
        check_attachment(evidence, shade, mode);
        if key == "night" {
            fork = Some(
                sessions::fork_at_validating_planning(&storage, &id, Some(&turn.turn_id))
                    .await
                    .unwrap(),
            );
        }
    }
    // Sibling has the shared first turn but neither the new camera nor its ID.
    let sibling = fork.unwrap();
    let error = runtime
        .run_turn(&sibling.id, "", "unknown-reference")
        .await
        .unwrap_err();
    assert!(format!("{error:#}").contains("未登记的参考背景"), "{error}");
    assert_eq!(storage.history(&sibling.id).await.unwrap().len(), 1);
    runtime.shutdown().await;
    assert_eq!(
        fs::read_to_string(sidecar_path(fake.binary_path(), "turn-count")).unwrap(),
        "3"
    );
    let mut references = vec![];
    for attempt in storage.attempts(&id).await.unwrap() {
        for stage in storage.stages(&attempt.id).await.unwrap() {
            assert!(
                !stage
                    .input
                    .as_deref()
                    .unwrap_or_default()
                    .contains("data:image/")
            );
            assert!(!stage.output.contains("data:image/"));
            if stage.stage == "adv_image" {
                let output: Value = serde_json::from_str(&stage.output).unwrap();
                references.push(output["reference"].as_str().unwrap().to_owned());
            }
            if stage.stage == "adv_selection" && attempt.request_id == "reverse-night" {
                let input: Value = serde_json::from_str(stage.input.as_ref().unwrap()).unwrap();
                let local = input["locations"].as_array().unwrap();
                assert_eq!(local.len(), 2);
                for picture in local {
                    assert_eq!(picture["site"], "living");
                    for private in ["asset", "url", "path"] {
                        assert!(picture.get(private).is_none());
                    }
                    if picture["id"] == "local-night" {
                        assert_eq!(picture["base"], "living-morning");
                        assert_eq!(picture["view"], "facing the table");
                    } else {
                        assert_eq!(picture["base"], "local-reverse");
                    }
                }
            }
        }
    }
    references.sort();
    assert_eq!(
        references,
        ["living-morning", "living-morning", "local-reverse"]
    );
    drop(runtime);
    drop(storage);
    let audit = nekos_storage_migrate::audit(dir.path().join("world.sqlite3")).unwrap();
    assert!(audit.issues.is_empty(), "{audit:?}");
}

#[tokio::test]
async fn missing_base_blocks_submission_and_retry_waits_for_the_correct_png() {
    let (dir, storage) = database().await;
    let id = create(&storage).await;
    let gate = dir.path().join("release");
    let ready = dir.path().join("retry-started");
    let evidence = dir.path().join("evidence");
    let spec = ControlSpec {
        evidence_dir: Some(evidence.clone()),
        turns: vec![
            TurnControl {
                eof: true,
                ..TurnControl::default()
            },
            TurnControl {
                ready_file: Some(ready.clone()),
                start_reply_gate: Some(gate.clone()),
                ..TurnControl::default()
            },
        ],
        ..ControlSpec::default()
    };
    let mut policy = images::policy();
    // One failed submission and two successful ones exhaust the budget.
    policy["budget"] = 3.into();
    let camera = selector(vec![
        visit("local-pier"),
        variation("local-pier-night", "local-pier"),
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
    let base = runtime.run_turn(&id, "", "base").await.unwrap();
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    let base_id = snapshot
        .adv
        .get(&base.turn_id)
        .unwrap()
        .jobs()
        .next()
        .unwrap()
        .id();
    assert!(
        read_authorized(runtime.image_access(), &snapshot.adv, base_id)
            .await
            .is_none()
    );
    assert_eq!(
        runtime.image_access().state(base_id).await,
        ImageState::Failed
    );
    let night = runtime.run_turn(&id, "", "night").await.unwrap();
    let snapshot = runtime.session_snapshot(&id).await.unwrap();
    let night_id = snapshot
        .adv
        .get(&night.turn_id)
        .unwrap()
        .jobs()
        .next()
        .unwrap()
        .id();
    assert!(
        read_authorized(runtime.image_access(), &snapshot.adv, night_id)
            .await
            .is_none()
    );
    assert_eq!(
        runtime.image_access().state(night_id).await,
        ImageState::ReferenceUnavailable
    );
    let count = sidecar_path(fake.binary_path(), "turn-count");
    assert_eq!(fs::read_to_string(&count).unwrap(), "1");
    assert!(
        !dir.path()
            .join(format!("world.sqlite3.adv/{night_id}.submitted"))
            .exists()
    );
    let session = runtime.open_foreground(&id).unwrap();
    runtime.retry_images(&session, &base.turn_id).await.unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        while !ready.exists() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    runtime
        .retry_images(&session, &night.turn_id)
        .await
        .unwrap();
    assert_eq!(
        runtime.image_access().state(night_id).await,
        ImageState::Queued
    );
    assert_eq!(fs::read_to_string(&count).unwrap(), "2");
    fs::write(gate, "ok").unwrap();
    assert!(
        read_authorized(runtime.image_access(), &snapshot.adv, night_id)
            .await
            .is_some()
    );
    assert_eq!(fs::read_to_string(&count).unwrap(), "3");
    check_attachment(&evidence, 17, "variation");
    session.close().await;
    runtime.shutdown().await;
}
