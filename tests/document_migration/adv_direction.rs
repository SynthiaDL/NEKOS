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

#[tokio::test]
async fn runtime_rejects_legacy_v2_adv_direction_without_rewriting_then_explicit_apply_upgrades_to_v3()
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

    let background = Document::encode(
        "nekos.adv.backgrounds",
        1,
        &json!({
            "status": "selected",
            "start": "living-morning",
            "input_pages": 0,
            "pages": 1,
            "changes": []
        }),
    )
    .unwrap();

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
            .contains("nekos.adv.direction: unsupported version 2 (expected 3)"),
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

    let mut expected_v3_t1 = legacy_reaction_payload.clone();
    expected_v3_t1["frames"][0]["actors"][0]["expression"]["after"] =
        json!([{"phrase": "早安", "target": "smile"}]);
    let mut expected_v3_t2 = legacy_null_after_payload.clone();
    expected_v3_t2["frames"][0]["actors"][0]["expression"]["after"] = json!([]);
    expected_v3_t2["frames"][0]["actors"][1]["expression"]["after"] = json!([]);

    assert_eq!(
        json!(snapshot.adv.get("t-1").unwrap().frames()),
        expected_v3_t1["frames"]
    );
    assert_eq!(
        json!(snapshot.adv.get("t-2").unwrap().frames()),
        expected_v3_t2["frames"]
    );

    let stored_after = storage
        .documents_at_turns(&turn_ids, "nekos.adv.direction")
        .await
        .unwrap();
    assert_eq!(
        stored_after["t-1"],
        Document::encode("nekos.adv.direction", 3, &expected_v3_t1).unwrap()
    );
    assert_eq!(
        stored_after["t-2"],
        Document::encode("nekos.adv.direction", 3, &expected_v3_t2).unwrap()
    );

    // Even when labeled version 3, legacy v2 `after` object/null shapes must be rejected.
    let db = Connection::open(&path).unwrap();
    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-1' AND kind = 'nekos.adv.direction'",
        params![legacy_reaction_payload.to_string()],
    )
    .unwrap();
    assert!(runtime.session_snapshot(&session.id).await.is_err());

    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-1' AND kind = 'nekos.adv.direction'",
        params![expected_v3_t1.to_string()],
    )
    .unwrap();
    db.execute(
        "UPDATE commit_documents SET payload_json = ?1 WHERE turn_id = 't-2' AND kind = 'nekos.adv.direction'",
        params![legacy_null_after_payload.to_string()],
    )
    .unwrap();
    assert!(runtime.session_snapshot(&session.id).await.is_err());
}
