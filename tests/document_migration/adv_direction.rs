#[path = "../support/catalog.rs"]
mod catalog_fixture;

use nekos::{
    components::{
        options::config::file::OptionsConfigFile, review::config::file::load_review_config,
        scenes::SceneFile, sessions::create_session_from_scene,
        writing::config::file::WritingConfigFile,
    },
    orchestrator::{
        Clients, Orchestrator,
        config::{WorkflowConfig, WorkflowConfigData},
    },
};
use nekos_contracts::persistence::{CommitBatch, Document};
use nekos_inference::types::{CacheFuture, ModelOutput, StructuredClient, StructuredRequest};
use nekos_storage::Storage;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};
use tokio_rusqlite::rusqlite::{Connection, params};

#[derive(Clone)]
struct OfflineClient;

impl StructuredClient for OfflineClient {
    fn model_name(&self) -> &'static str {
        "offline"
    }

    fn backend_name(&self) -> &'static str {
        "offline"
    }

    fn complete(&self, _request: StructuredRequest) -> CacheFuture<'_, ModelOutput<Value>> {
        Box::pin(std::future::ready(Err(
            nekos_inference::Error::InvalidModelOutput("offline test client".into()),
        )))
    }
}

fn offline_runtime(storage: Storage) -> Orchestrator<OfflineClient, OfflineClient, OfflineClient> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/config");
    let writing = WritingConfigFile::load(&root.join("writing.toml")).unwrap();
    let workflow = WorkflowConfig::new(WorkflowConfigData {
        max_revision_rounds: 3,
    })
    .check()
    .unwrap();
    let writer = writing.draft(&root).unwrap();
    let revision_writer = writing.revision(&root).unwrap();
    let mut review = load_review_config(&root.join("review.toml"))
        .unwrap()
        .into_unchecked();
    review.expression_tasks.clear();
    review.repetition.enabled = false;
    let mut options = OptionsConfigFile::load_checked(&root.join("options.toml"))
        .unwrap()
        .into_unchecked();
    options.enabled = false;
    options.option_count = 1;

    let client = OfflineClient;
    let clients = Clients {
        catalog: catalog_fixture::catalog(),
        adv: None,
        draft: client.clone(),
        revision: client.clone(),
        audits: review
            .audits
            .iter()
            .map(|audit| (audit.id.clone(), client.clone()))
            .collect(),
        verification: client.clone(),
        revision_continuity: client,
        expression_tasks: BTreeMap::new(),
        repetition: None,
        options: None,
        planning: BTreeMap::new(),
    };
    Orchestrator::new(
        storage,
        clients,
        workflow,
        None,
        writer,
        revision_writer,
        review.check().unwrap(),
        options.check().unwrap(),
    )
    .unwrap()
}

fn unchanged_background(pages: usize) -> Document {
    Document::encode(
        "nekos.adv.backgrounds",
        2,
        &json!({
            "status": "selected",
            "start": "living-morning",
            "input_pages": 0,
            "pages": pages,
            "changes": []
        }),
    )
    .unwrap()
}

#[tokio::test]
async fn adv_backgrounds_require_explicit_upgrade_and_keep_only_known_camera_relationships() {
    use nekos::components::adv::Transition::{Cut, Gradual};

    for (kind, old, current, expected) in [
        ("nekos.adv.backgrounds", 1, 2, Gradual),
        ("nekos.adv.scenery", 1, 3, Cut),
        ("nekos.adv.scenery", 2, 3, Gradual),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("adv-background.sqlite3");
        let storage = Storage::open(&path).await.unwrap();
        let scene = SceneFile::new(
            2,
            "la-soleil-friday".into(),
            "测试场景".into(),
            "2026-10-01T08:00:00Z".into(),
            "开场前情".into(),
        )
        .check()
        .unwrap();
        let session = create_session_from_scene(&storage, &scene, "嘉祥")
            .await
            .unwrap();
        let route = |target: &str| {
            json!({"status":"selected", "start":"living-morning", "input_pages":1, "pages":2,
                "changes":[{"page":2, "background":target}]})
        };
        let legacy = if kind == "nekos.adv.backgrounds" {
            route("living-dawn")
        } else {
            let mut visual =
                json!({"id":"local-living-dawn", "title":"living", "condition":"dawn"});
            if old == 1 {
                visual["space"] = json!("table");
            } else {
                visual["space"] = Value::Null;
                visual["mode"] = json!("variation");
                visual["reference"] = json!("living-morning");
            }
            json!({"route":route("local-living-dawn"), "locations":{"predictions":[],
                "additions":[{"asset":"0193210b-abcd-7001-8000-000000000001","visual":visual}]}})
        };
        let document = Document::encode(kind, old, &legacy).unwrap();
        storage
            .commit_batch(CommitBatch {
                expected: storage.boundary(&session.id).await.unwrap(),
                turn_id: "t".into(),
                request_id: "req".into(),
                attempt_id: "att".into(),
                turn_sequence: 1,
                user_input: "晚安。".into(),
                end_time: "2026-10-02T06:00:00Z".into(),
                usage: vec![],
                documents: vec![
                    Document::encode(
                        "nekos.narrative",
                        2,
                        &json!({
                            "elapsed_minutes":1320, "narrative":"一觉醒来，已是次日。"
                        }),
                    )
                    .unwrap(),
                    document.clone(),
                ],
            })
            .await
            .unwrap();
        let runtime = offline_runtime(storage.clone());
        let Err(error) = runtime.session_snapshot(&session.id).await else {
            panic!("runtime accepted legacy {kind} v{old}");
        };
        assert!(
            error.to_string().contains(&format!(
                "{kind}: unsupported version {old} (expected {current})"
            )),
            "{error}"
        );
        assert_eq!(
            storage
                .documents_at_turns(&["t".into()], kind)
                .await
                .unwrap()["t"],
            document
        );
        drop(runtime);
        drop(storage);

        nekos_storage_migrate::apply(&path).unwrap();
        let storage = Storage::open(&path).await.unwrap();
        let migrated = storage
            .documents_at_turns(&["t".into()], kind)
            .await
            .unwrap();
        let runtime = offline_runtime(storage);
        let snapshot = runtime.session_snapshot(&session.id).await.unwrap();
        let track = snapshot.adv.get("t").unwrap();
        assert_eq!(track.transitions().unwrap(), [None, Some(expected)]);
        assert!(track.frames().is_none());
        // Mislabeling old data with the current version must not bypass validation.
        let db = Connection::open(&path).unwrap();
        let mut malformed = migrated["t"].decode::<Value>(current).unwrap();
        let changes = if kind == "nekos.adv.backgrounds" {
            &mut malformed["changes"]
        } else {
            &mut malformed["route"]["changes"]
        };
        assert_eq!(
            changes[0].as_object_mut().unwrap().remove("narrative"),
            Some(json!("continuous"))
        );
        db.execute(
            "UPDATE commit_documents SET payload_json=?1 WHERE kind=?2",
            params![malformed.to_string(), kind],
        )
        .unwrap();
        let Err(error) = runtime.session_snapshot(&session.id).await else {
            panic!("runtime accepted {kind} without narrative");
        };
        assert!(error.to_string().contains("narrative"), "{error}");
    }
}

#[tokio::test]
async fn runtime_rejects_legacy_v2_adv_direction_without_rewriting_then_explicit_apply_upgrades_to_v6()
 {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("adv-direction-v2.sqlite3");
    let storage = Storage::open(&path).await.unwrap();
    let scene = SceneFile::new(
        2,
        "la-soleil-friday".into(),
        "测试场景".into(),
        "2026-10-01T08:00:00Z".into(),
        "开场前情".into(),
    )
    .check()
    .unwrap();
    let session = create_session_from_scene(&storage, &scene, "嘉祥")
        .await
        .unwrap();

    let background = unchanged_background(1);

    let legacy_reaction_payload = json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": [{
            "camera": "normal",
            "cue": "cut",
            "actors": [{
                "id": "chocola",
                "x": 50,
                "focus": true,
                "expression": {
                    "initial": "neutral",
                    "after": {"phrase": "早安", "target": "smile"}
                }
            }]
        }]
    });
    let legacy_reaction_doc =
        Document::encode("nekos.adv.direction", 2, &legacy_reaction_payload).unwrap();
    storage
        .commit_batch(CommitBatch {
            expected: storage.boundary(&session.id).await.unwrap(),
            turn_id: "t-1".into(),
            request_id: "req-1".into(),
            attempt_id: "att-1".into(),
            turn_sequence: 1,
            user_input: String::new(),
            end_time: "2026-10-01T08:01:00Z".into(),
            usage: vec![],
            documents: vec![
                Document::encode(
                    "nekos.narrative",
                    2,
                    &json!({"elapsed_minutes": 1, "narrative": "巧克力：*笑*早安，嘉祥！"}),
                )
                .unwrap(),
                background.clone(),
                legacy_reaction_doc.clone(),
            ],
        })
        .await
        .unwrap();

    let legacy_null_after_payload = json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": [{
            "camera": "normal",
            "cue": "enter",
            "actors": [
                {
                    "id": "chocola",
                    "x": 31,
                    "focus": true,
                    "expression": {"initial": "smile", "after": null}
                },
                {
                    "id": "vanilla",
                    "x": 69,
                    "focus": true,
                    "expression": {"initial": "neutral", "after": null}
                }
            ]
        }]
    });
    let legacy_null_after_doc =
        Document::encode("nekos.adv.direction", 2, &legacy_null_after_payload).unwrap();
    storage
        .commit_batch(CommitBatch {
            expected: storage.boundary(&session.id).await.unwrap(),
            turn_id: "t-2".into(),
            request_id: "req-2".into(),
            attempt_id: "att-2".into(),
            turn_sequence: 2,
            user_input: String::new(),
            end_time: "2026-10-01T08:02:00Z".into(),
            usage: vec![],
            documents: vec![
                Document::encode(
                    "nekos.narrative",
                    2,
                    &json!({"elapsed_minutes": 1, "narrative": "香草：*点头*今天天气真好。"}),
                )
                .unwrap(),
                background,
                legacy_null_after_doc.clone(),
            ],
        })
        .await
        .unwrap();

    let runtime = offline_runtime(storage.clone());
    let Err(error) = runtime.session_snapshot(&session.id).await else {
        panic!("runtime accepted legacy v2 nekos.adv.direction without explicit migration");
    };
    assert!(
        error
            .to_string()
            .contains("nekos.adv.direction: unsupported version 2 (expected 6)"),
        "{error}"
    );

    let turn_ids = vec!["t-1".to_owned(), "t-2".to_owned()];
    let stored_before = storage
        .documents_at_turns(&turn_ids, "nekos.adv.direction")
        .await
        .unwrap();
    assert_eq!(stored_before["t-1"], legacy_reaction_doc);
    assert_eq!(stored_before["t-2"], legacy_null_after_doc);

    drop(runtime);
    drop(storage);

    let before_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(before_audit.issues.is_empty(), "{before_audit:?}");
    assert_eq!(before_audit.legacy_records, 2);

    nekos_storage_migrate::apply(&path).unwrap();

    let after_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(after_audit.issues.is_empty(), "{after_audit:?}");
    assert_eq!(after_audit.legacy_records, 0);

    let storage = Storage::open(&path).await.unwrap();
    let runtime = offline_runtime(storage.clone());
    let snapshot = runtime.session_snapshot(&session.id).await.unwrap();

    let mut expected_v6_t1 = legacy_reaction_payload.clone();
    expected_v6_t1["frames"][0]["staging"] = serde_json::Value::Null;
    expected_v6_t1["frames"][0]["action"] = serde_json::Value::Null;
    expected_v6_t1["frames"][0]["actors"][0]["expression"]["initial_eye"] = serde_json::Value::Null;
    expected_v6_t1["frames"][0]["actors"][0]["expression"]["after"] =
        json!([{"phrase": "早安", "target": "smile", "eye": null}]);
    let mut expected_v6_t2 = legacy_null_after_payload.clone();
    expected_v6_t2["frames"][0]["staging"] = serde_json::Value::Null;
    expected_v6_t2["frames"][0]["action"] = serde_json::Value::Null;
    expected_v6_t2["frames"][0]["actors"][0]["expression"]["initial_eye"] = serde_json::Value::Null;
    expected_v6_t2["frames"][0]["actors"][0]["expression"]["after"] = json!([]);
    expected_v6_t2["frames"][0]["actors"][1]["expression"]["initial_eye"] = serde_json::Value::Null;
    expected_v6_t2["frames"][0]["actors"][1]["expression"]["after"] = json!([]);

    assert_eq!(
        json!(snapshot.adv.get("t-1").unwrap().frames()),
        expected_v6_t1["frames"]
    );
    assert_eq!(
        json!(snapshot.adv.get("t-2").unwrap().frames()),
        expected_v6_t2["frames"]
    );

    let stored_after = storage
        .documents_at_turns(&turn_ids, "nekos.adv.direction")
        .await
        .unwrap();
    assert_eq!(
        stored_after["t-1"],
        Document::encode("nekos.adv.direction", 6, &expected_v6_t1).unwrap()
    );
    assert_eq!(
        stored_after["t-2"],
        Document::encode("nekos.adv.direction", 6, &expected_v6_t2).unwrap()
    );

    let mut legacy_reaction_payload = legacy_reaction_payload;
    let mut legacy_null_after_payload = legacy_null_after_payload;
    legacy_reaction_payload["frames"][0]["action"] = serde_json::Value::Null;
    legacy_null_after_payload["frames"][0]["action"] = serde_json::Value::Null;
    // Even when labeled version 6, legacy v2 `after` object/null shapes must be rejected.
    let db = Connection::open(&path).unwrap();
    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-1' AND kind = 'nekos.adv.direction'",
        params![legacy_reaction_payload.to_string()],
    )
    .unwrap();
    assert!(runtime.session_snapshot(&session.id).await.is_err());

    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-1' AND kind = 'nekos.adv.direction'",
        params![expected_v6_t1.to_string()],
    )
    .unwrap();
    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-2' AND kind = 'nekos.adv.direction'",
        params![legacy_null_after_payload.to_string()],
    )
    .unwrap();
    assert!(runtime.session_snapshot(&session.id).await.is_err());
}

#[tokio::test]
async fn runtime_rejects_legacy_v3_adv_direction_and_upgrades_actions_to_v6() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("adv-direction-v3.sqlite3");
    let storage = Storage::open(&path).await.unwrap();
    let scene = SceneFile::new(
        2,
        "la-soleil-friday".into(),
        "测试场景".into(),
        "2026-10-01T08:00:00Z".into(),
        "开场前情".into(),
    )
    .check()
    .unwrap();
    let session = create_session_from_scene(&storage, &scene, "嘉祥")
        .await
        .unwrap();

    let background = unchanged_background(1);

    let v3_cut = json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": [{
            "camera": "normal",
            "cue": "cut",
            "actors": [{
                "id": "chocola",
                "x": 50,
                "focus": true,
                "expression": {"initial": "neutral", "after": []}
            }]
        }]
    });
    let v3_lift = json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": [{
            "camera": "normal",
            "cue": "lift",
            "actors": [
                {
                    "id": "chocola",
                    "x": 31,
                    "focus": true,
                    "expression": {
                        "initial": "neutral",
                        "after": [{"phrase": "早安", "target": "smile"}]
                    }
                },
                {
                    "id": "vanilla",
                    "x": 69,
                    "focus": false,
                    "expression": {"initial": "neutral", "after": []}
                }
            ]
        }]
    });
    let v3_look = json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": [{
            "camera": "normal",
            "cue": "look",
            "actors": [
                {
                    "id": "chocola",
                    "x": 31,
                    "focus": false,
                    "expression": {"initial": "smile", "after": []}
                },
                {
                    "id": "vanilla",
                    "x": 69,
                    "focus": true,
                    "expression": {"initial": "surprise", "after": []}
                }
            ]
        }]
    });

    for (turn_seq, turn_id, narrative, payload) in [
        (1u64, "t-1", "[巧克力走到柜台前。]", &v3_cut),
        (2u64, "t-2", "巧克力：*笑*早安，嘉祥！", &v3_lift),
        (3u64, "t-3", "[门外传来脚步声。]", &v3_look),
    ] {
        storage
            .commit_batch(CommitBatch {
                expected: storage.boundary(&session.id).await.unwrap(),
                turn_id: turn_id.into(),
                request_id: format!("req-{turn_seq}"),
                attempt_id: format!("att-{turn_seq}"),
                turn_sequence: turn_seq,
                user_input: String::new(),
                end_time: format!("2026-10-01T08:0{turn_seq}:00Z"),
                usage: vec![],
                documents: vec![
                    Document::encode(
                        "nekos.narrative",
                        2,
                        &json!({"elapsed_minutes": 1, "narrative": narrative}),
                    )
                    .unwrap(),
                    background.clone(),
                    Document::encode("nekos.adv.direction", 3, payload).unwrap(),
                ],
            })
            .await
            .unwrap();
    }

    let runtime = offline_runtime(storage.clone());
    let Err(error) = runtime.session_snapshot(&session.id).await else {
        panic!("runtime accepted legacy v3 nekos.adv.direction without explicit migration");
    };
    assert!(
        error
            .to_string()
            .contains("nekos.adv.direction: unsupported version 3 (expected 6)"),
        "{error}"
    );
    drop(runtime);
    drop(storage);

    let before_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(before_audit.issues.is_empty(), "{before_audit:?}");
    assert_eq!(before_audit.legacy_records, 3);

    nekos_storage_migrate::apply(&path).unwrap();

    let after_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(after_audit.issues.is_empty(), "{after_audit:?}");
    assert_eq!(after_audit.legacy_records, 0);

    let storage = Storage::open(&path).await.unwrap();
    let runtime = offline_runtime(storage.clone());
    let snapshot = runtime.session_snapshot(&session.id).await.unwrap();

    let mut expected_cut = v3_cut.clone();
    expected_cut["frames"][0]["staging"] = serde_json::Value::Null;
    expected_cut["frames"][0]["action"] = Value::Null;
    expected_cut["frames"][0]["actors"][0]["expression"]["initial_eye"] = Value::Null;
    let mut expected_lift = v3_lift.clone();
    expected_lift["frames"][0]["cue"] = json!("hold");
    expected_lift["frames"][0]["staging"] = serde_json::Value::Null;
    expected_lift["frames"][0]["action"] = json!("lift");
    expected_lift["frames"][0]["actors"][0]["expression"]["initial_eye"] = Value::Null;
    expected_lift["frames"][0]["actors"][0]["expression"]["after"][0]["eye"] = Value::Null;
    expected_lift["frames"][0]["actors"][1]["expression"]["initial_eye"] = Value::Null;
    let mut expected_look = v3_look.clone();
    expected_look["frames"][0]["cue"] = json!("hold");
    expected_look["frames"][0]["staging"] = serde_json::Value::Null;
    expected_look["frames"][0]["action"] = json!("look");
    expected_look["frames"][0]["actors"][0]["expression"]["initial_eye"] = Value::Null;
    expected_look["frames"][0]["actors"][1]["expression"]["initial_eye"] = Value::Null;

    assert_eq!(
        json!(snapshot.adv.get("t-1").unwrap().frames()),
        expected_cut["frames"]
    );
    assert_eq!(
        json!(snapshot.adv.get("t-2").unwrap().frames()),
        expected_lift["frames"]
    );
    assert_eq!(
        json!(snapshot.adv.get("t-3").unwrap().frames()),
        expected_look["frames"]
    );

    // Even when labeled version 6, missing `action`, missing `initial_eye` or legacy `cue: "lift"` must be rejected.
    let db = Connection::open(&path).unwrap();
    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-1' AND kind = 'nekos.adv.direction'",
        params![v3_cut.to_string()],
    )
    .unwrap();
    assert!(runtime.session_snapshot(&session.id).await.is_err());

    let mut v4_cut = v3_cut.clone();
    v4_cut["frames"][0]["action"] = Value::Null;
    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-1' AND kind = 'nekos.adv.direction'",
        params![v4_cut.to_string()],
    )
    .unwrap();
    assert!(runtime.session_snapshot(&session.id).await.is_err());

    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-1' AND kind = 'nekos.adv.direction'",
        params![expected_cut.to_string()],
    )
    .unwrap();
    let mut bad_cue = expected_lift.clone();
    bad_cue["frames"][0]["cue"] = json!("lift");
    bad_cue["frames"][0]["action"] = Value::Null;
    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-2' AND kind = 'nekos.adv.direction'",
        params![bad_cue.to_string()],
    )
    .unwrap();
    assert!(runtime.session_snapshot(&session.id).await.is_err());
}

#[tokio::test]
async fn runtime_rejects_legacy_v4_adv_direction_and_upgrades_eyes_to_v6() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("adv-direction-v4.sqlite3");
    let storage = Storage::open(&path).await.unwrap();
    let scene = SceneFile::new(
        2,
        "la-soleil-friday".into(),
        "测试场景".into(),
        "2026-10-01T08:00:00Z".into(),
        "开场前情".into(),
    )
    .check()
    .unwrap();
    let session = create_session_from_scene(&storage, &scene, "嘉祥")
        .await
        .unwrap();

    let background = unchanged_background(1);

    let v4_payload = json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": [{
            "camera": "normal",
            "cue": "cut",
            "action": null,
            "actors": [{
                "id": "chocola",
                "x": 50,
                "focus": true,
                "expression": {
                    "initial": "neutral",
                    "after": [{"phrase": "早安", "target": "smile"}]
                }
            }]
        }]
    });
    storage
        .commit_batch(CommitBatch {
            expected: storage.boundary(&session.id).await.unwrap(),
            turn_id: "t-1".into(),
            request_id: "req-1".into(),
            attempt_id: "att-1".into(),
            turn_sequence: 1,
            user_input: String::new(),
            end_time: "2026-10-01T08:01:00Z".into(),
            usage: vec![],
            documents: vec![
                Document::encode(
                    "nekos.narrative",
                    2,
                    &json!({"elapsed_minutes": 1, "narrative": "巧克力：*笑*早安，嘉祥！"}),
                )
                .unwrap(),
                background,
                Document::encode("nekos.adv.direction", 4, &v4_payload).unwrap(),
            ],
        })
        .await
        .unwrap();

    let runtime = offline_runtime(storage.clone());
    let Err(error) = runtime.session_snapshot(&session.id).await else {
        panic!("runtime accepted legacy v4 nekos.adv.direction without explicit migration");
    };
    assert!(
        error
            .to_string()
            .contains("nekos.adv.direction: unsupported version 4 (expected 6)"),
        "{error}"
    );
    drop(runtime);
    drop(storage);

    let before_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(before_audit.issues.is_empty(), "{before_audit:?}");
    assert_eq!(before_audit.legacy_records, 1);

    nekos_storage_migrate::apply(&path).unwrap();

    let after_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(after_audit.issues.is_empty(), "{after_audit:?}");
    assert_eq!(after_audit.legacy_records, 0);

    let storage = Storage::open(&path).await.unwrap();
    let runtime = offline_runtime(storage.clone());
    let snapshot = runtime.session_snapshot(&session.id).await.unwrap();
    assert_eq!(
        json!(snapshot.adv.get("t-1").unwrap().frames()),
        json!([{
            "staging":null,
            "camera": "normal",
            "cue": "cut",
            "action": null,
            "actors": [{
                "id": "chocola",
                "x": 50,
                "focus": true,
                "expression": {
                    "initial": "neutral",
                    "initial_eye": null,
                    "after": [{"phrase": "早安", "target": "smile", "eye": null}]
                }
            }]
        }])
    );
}

#[tokio::test]
async fn runtime_rejects_legacy_v5_adv_direction_and_upgrades_staging_to_v6() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("adv-direction-v5.sqlite3");
    let storage = Storage::open(&path).await.unwrap();
    let scene = SceneFile::new(
        2,
        "la-soleil-friday".into(),
        "测试场景".into(),
        "2026-10-01T08:00:00Z".into(),
        "开场前情".into(),
    )
    .check()
    .unwrap();
    let session = create_session_from_scene(&storage, &scene, "嘉祥")
        .await
        .unwrap();

    let bg_two_pages = unchanged_background(2);
    let bg_one_page = unchanged_background(1);

    let v5_root_payload = json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": [
            {
                "camera": "near",
                "cue": "cut",
                "action": "lift",
                "actors": [{
                    "id": "chocola",
                    "x": 50,
                    "focus": true,
                    "expression": {
                        "initial": "neutral",
                        "initial_eye": "circle_eyes",
                        "after": [{"phrase": "早安", "target": "smile", "eye": "star_eyes"}]
                    }
                }]
            },
            {
                "camera": "normal",
                "cue": "enter",
                "action": "look",
                "actors": [
                    {
                        "id": "chocola",
                        "x": 31,
                        "focus": true,
                        "expression": {
                            "initial": "smile",
                            "initial_eye": null,
                            "after": []
                        }
                    },
                    {
                        "id": "vanilla",
                        "x": 69,
                        "focus": false,
                        "expression": {
                            "initial": "neutral",
                            "initial_eye": "circle_eyes",
                            "after": []
                        }
                    }
                ]
            }
        ]
    });
    let v5_root_doc = Document::encode("nekos.adv.direction", 5, &v5_root_payload).unwrap();
    storage
        .commit_batch(CommitBatch {
            expected: storage.boundary(&session.id).await.unwrap(),
            turn_id: "t-1".into(),
            request_id: "req-1".into(),
            attempt_id: "att-1".into(),
            turn_sequence: 1,
            user_input: String::new(),
            end_time: "2026-10-01T08:01:00Z".into(),
            usage: vec![],
            documents: vec![
                Document::encode(
                    "nekos.narrative",
                    2,
                    &json!({"elapsed_minutes": 1, "narrative": "巧克力：*笑*早安，嘉祥！\n香草：*点头*今天天气真好。"}),
                )
                .unwrap(),
                bg_two_pages,
                v5_root_doc.clone(),
            ],
        })
        .await
        .unwrap();

    // Main branch continues with an unavailable v5 direction record.
    let v5_unavailable_doc =
        Document::encode("nekos.adv.direction", 5, &json!({"status": "unavailable"})).unwrap();
    storage
        .commit_batch(CommitBatch {
            expected: storage.boundary(&session.id).await.unwrap(),
            turn_id: "t-2".into(),
            request_id: "req-2".into(),
            attempt_id: "att-2".into(),
            turn_sequence: 2,
            user_input: String::new(),
            end_time: "2026-10-01T08:02:00Z".into(),
            usage: vec![],
            documents: vec![
                Document::encode(
                    "nekos.narrative",
                    2,
                    &json!({"elapsed_minutes": 1, "narrative": "[厨房里飘来阵阵香气。]"}),
                )
                .unwrap(),
                bg_one_page.clone(),
                v5_unavailable_doc.clone(),
            ],
        })
        .await
        .unwrap();

    // Forked branch at t-1 carries a v5 tombstone turn followed by a directed v5 turn.
    let fork = storage.fork_at(&session.id, Some("t-1")).await.unwrap();
    let v5_tombstone_doc = Document::new("nekos.adv.direction".into(), 5, None)
        .check()
        .unwrap();
    storage
        .commit_batch(CommitBatch {
            expected: storage.boundary(&fork.id).await.unwrap(),
            turn_id: "t-2-fork".into(),
            request_id: "req-2-fork".into(),
            attempt_id: "att-2-fork".into(),
            turn_sequence: 2,
            user_input: String::new(),
            end_time: "2026-10-01T08:02:00Z".into(),
            usage: vec![],
            documents: vec![
                Document::encode(
                    "nekos.narrative",
                    2,
                    &json!({"elapsed_minutes": 1, "narrative": "[门外传来轻快的脚步声。]"}),
                )
                .unwrap(),
                bg_one_page.clone(),
                v5_tombstone_doc,
            ],
        })
        .await
        .unwrap();

    let v5_fork_payload = json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": [{
            "camera": "normal",
            "cue": "hold",
            "action": null,
            "actors": [{
                "id": "vanilla",
                "x": 50,
                "focus": true,
                "expression": {
                    "initial": "neutral",
                    "initial_eye": "circle_eyes",
                    "after": []
                }
            }]
        }]
    });
    let v5_fork_doc = Document::encode("nekos.adv.direction", 5, &v5_fork_payload).unwrap();
    storage
        .commit_batch(CommitBatch {
            expected: storage.boundary(&fork.id).await.unwrap(),
            turn_id: "t-3-fork".into(),
            request_id: "req-3-fork".into(),
            attempt_id: "att-3-fork".into(),
            turn_sequence: 3,
            user_input: String::new(),
            end_time: "2026-10-01T08:03:00Z".into(),
            usage: vec![],
            documents: vec![
                Document::encode(
                    "nekos.narrative",
                    2,
                    &json!({"elapsed_minutes": 1, "narrative": "香草：咖啡已经泡好了。"}),
                )
                .unwrap(),
                bg_one_page,
                v5_fork_doc.clone(),
            ],
        })
        .await
        .unwrap();

    // Runtime rejects v5 records on both branches without rewriting the DB.
    let runtime = offline_runtime(storage.clone());
    for target in [&session.id, &fork.id] {
        let Err(error) = runtime.session_snapshot(target).await else {
            panic!("runtime accepted legacy v5 nekos.adv.direction without explicit migration");
        };
        assert!(
            error
                .to_string()
                .contains("nekos.adv.direction: unsupported version 5 (expected 6)"),
            "{error}"
        );
    }

    let all_turns = vec![
        "t-1".to_owned(),
        "t-2".to_owned(),
        "t-2-fork".to_owned(),
        "t-3-fork".to_owned(),
    ];
    let stored_before = storage
        .documents_at_turns(&all_turns, "nekos.adv.direction")
        .await
        .unwrap();
    assert_eq!(stored_before["t-1"], v5_root_doc);
    assert_eq!(stored_before["t-2"], v5_unavailable_doc);
    assert!(!stored_before.contains_key("t-2-fork"));
    assert_eq!(stored_before["t-3-fork"], v5_fork_doc);

    drop(runtime);
    drop(storage);

    let tombstone_before: (u32, Option<String>) = Connection::open(&path)
        .unwrap()
        .query_row(
            "SELECT version, payload_json FROM commit_documents WHERE turn_id = 't-2-fork' AND kind = 'nekos.adv.direction'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(tombstone_before, (5, None));

    let before_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(before_audit.issues.is_empty(), "{before_audit:?}");
    assert_eq!(before_audit.legacy_records, 4);

    nekos_storage_migrate::apply(&path).unwrap();

    let after_audit = nekos_storage_migrate::audit(&path).unwrap();
    assert!(after_audit.issues.is_empty(), "{after_audit:?}");
    assert_eq!(after_audit.legacy_records, 0);

    let storage = Storage::open(&path).await.unwrap();
    let runtime = offline_runtime(storage.clone());

    let mut expected_v6_root = v5_root_payload.clone();
    expected_v6_root["frames"][0]["staging"] = Value::Null;
    expected_v6_root["frames"][1]["staging"] = Value::Null;
    let mut expected_v6_fork = v5_fork_payload.clone();
    expected_v6_fork["frames"][0]["staging"] = Value::Null;

    // Main branch loads cleanly with preserved camera ("near"), cue, action, and eyes.
    let main_snapshot = runtime.session_snapshot(&session.id).await.unwrap();
    assert_eq!(
        json!(main_snapshot.adv.get("t-1").unwrap().frames()),
        expected_v6_root["frames"]
    );
    assert!(main_snapshot.adv.get("t-2").unwrap().frames().is_none());
    assert!(main_snapshot.adv.get("t-2-fork").is_none());
    assert!(main_snapshot.adv.get("t-3-fork").is_none());

    // Forked branch loads cleanly with isolated tombstone and upgraded v6 child turn.
    let fork_snapshot = runtime.session_snapshot(&fork.id).await.unwrap();
    assert_eq!(
        json!(fork_snapshot.adv.get("t-1").unwrap().frames()),
        expected_v6_root["frames"]
    );
    assert!(
        fork_snapshot
            .adv
            .get("t-2-fork")
            .unwrap()
            .frames()
            .is_none()
    );
    assert_eq!(
        json!(fork_snapshot.adv.get("t-3-fork").unwrap().frames()),
        expected_v6_fork["frames"]
    );
    assert!(fork_snapshot.adv.get("t-2").is_none());

    // Persisted documents reflect v6 upgrades and preserve tombstones as NULL payload.
    let stored_after = storage
        .documents_at_turns(&all_turns, "nekos.adv.direction")
        .await
        .unwrap();
    assert_eq!(
        stored_after["t-1"],
        Document::encode("nekos.adv.direction", 6, &expected_v6_root).unwrap()
    );
    assert_eq!(
        stored_after["t-2"],
        Document::encode("nekos.adv.direction", 6, &json!({"status": "unavailable"})).unwrap()
    );
    assert!(!stored_after.contains_key("t-2-fork"));
    assert_eq!(
        stored_after["t-3-fork"],
        Document::encode("nekos.adv.direction", 6, &expected_v6_fork).unwrap()
    );

    // Corrupt v6 payloads (missing staging, mixed null/non-null staging, malformed staging) are rejected.
    let db = Connection::open(&path).unwrap();
    let tombstone_after: (u32, Option<String>) = db
        .query_row(
            "SELECT version, payload_json FROM commit_documents WHERE turn_id = 't-2-fork' AND kind = 'nekos.adv.direction'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(tombstone_after, (6, None));
    let empty_state = json!({
        "playerNear": null,
        "nearPlayer": [],
        "facing": null,
        "pan": 0,
        "leaning": []
    });
    let mut mixed_staging = expected_v6_root.clone();
    mixed_staging["frames"][0]["staging"] = json!({
        "before": [],
        "start": empty_state,
        "state": empty_state,
        "moves": [],
        "lens": 1
    });
    let mut malformed_pan = expected_v6_root.clone();
    let bad_state = json!({
        "playerNear": null,
        "nearPlayer": [],
        "facing": null,
        "pan": 8,
        "leaning": []
    });
    malformed_pan["frames"][0]["staging"] = json!({
        "before": [],
        "start": bad_state,
        "state": bad_state,
        "moves": [],
        "lens": 1
    });
    malformed_pan["frames"][1]["staging"] = json!({
        "before": ["chocola"],
        "start": bad_state,
        "state": bad_state,
        "moves": [],
        "lens": 2
    });
    let mut malformed_lens = expected_v6_root.clone();
    malformed_lens["frames"][0]["staging"] = json!({
        "before": [],
        "start": empty_state,
        "state": empty_state,
        "moves": [],
        "lens": 0
    });
    malformed_lens["frames"][1]["staging"] = json!({
        "before": ["chocola"],
        "start": empty_state,
        "state": empty_state,
        "moves": [],
        "lens": 2
    });

    let mut malformed_leaning = expected_v6_root.clone();
    let legacy_lean_state = json!({
        "playerNear": null,
        "nearPlayer": [],
        "facing": null,
        "pan": 0,
        "leaning": ["chocola"]
    });
    malformed_leaning["frames"][0]["staging"] = json!({
        "before": [],
        "start": legacy_lean_state,
        "state": legacy_lean_state,
        "moves": [],
        "lens": 1
    });
    malformed_leaning["frames"][1]["staging"] = json!({
        "before": ["chocola"],
        "start": legacy_lean_state,
        "state": legacy_lean_state,
        "moves": [],
        "lens": 2
    });

    for (label, corrupt) in [
        ("missing staging", &v5_root_payload),
        ("mixed null/non-null staging", &mixed_staging),
        ("malformed staging pan/facing", &malformed_pan),
        ("malformed staging lens", &malformed_lens),
        ("malformed staging leaning", &malformed_leaning),
    ] {
        db.execute(
            "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-1' AND kind = 'nekos.adv.direction'",
            params![corrupt.to_string()],
        )
        .unwrap();
        assert!(
            runtime.session_snapshot(&session.id).await.is_err(),
            "runtime accepted corrupt v6 payload: {label}"
        );
    }
}
