use nekos::components::context::persistence::load_context;
use nekos::components::planning::persistence::planning_state;
use nekos::components::planning::state::PlanningState;
use nekos::components::sessions::fork_before_validating_planning;
use nekos::components::writing::persistence::writer_response;
use nekos::contracts::persistence::Document;
use nekos::storage::Storage;
use serde_json::json;
use tokio_rusqlite::rusqlite::{Connection, params};

#[tokio::test]
async fn v16_load_migrates_at_the_visible_commit_boundary_without_rewriting_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("planning-v16.db");
    let db = legacy_database(&path);
    let mut old = serde_json::to_value(PlanningState::default()).unwrap();
    old["version"] = json!(16);
    let drama = old["drama"].as_object_mut().unwrap();
    for field in [
        "activities",
        "persona_evidence_floor",
        "persona_evidence_watermarks",
    ] {
        drama.remove(field);
    }
    drama.insert(
        "topology".into(),
        json!({"turns":[],"through":0,"adjustments":[]}),
    );
    drama.insert("history".into(), json!([["a"]]));
    drama.insert("facet_history".into(), json!({"a":["f"]}));
    drama.insert("missed_facets".into(), json!({}));
    drama.insert("pressure".into(), json!(3.5));
    let source = old.to_string();
    let native = json!({"role":"model","parts":[{"text":"native"}]}).to_string();
    seed_legacy(&db, "session", &source, &source, &native);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let session = storage.get_session("session").await.unwrap();
    let migrated = planning_state(&storage, &session.boundary()).await.unwrap();
    assert_eq!(migrated.version, PlanningState::VERSION);
    assert_eq!(json!(migrated.drama.as_ref().unwrap().pressure), json!(0.0));
    let stored = storage
        .document_at(&session.boundary(), "nekos.planning")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        stored,
        Document::encode("nekos.planning", 16, &old).unwrap()
    );
    let fork = fork_before_validating_planning(&storage, "session", "old")
        .await
        .unwrap();
    let initial = planning_state(&storage, &fork.boundary()).await.unwrap();
    assert_eq!(json!(initial.drama.as_ref().unwrap().pressure), json!(0.0));
    assert_eq!(
        planning_state(&storage, &session.boundary()).await.unwrap(),
        migrated
    );
}

#[tokio::test]
async fn business_rows_are_imported_once_without_changing_payloads_or_fork_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.db");
    let db = legacy_database(&path);
    let session_id = "session";
    let initial = serde_json::to_string(&PlanningState::default()).unwrap();
    let later = PlanningState {
        through_time: Some("2026-10-01T12:01:00Z".into()),
        ..PlanningState::default()
    };
    let snapshot = serde_json::to_string(&later).unwrap();
    let native = json!({"role":"model","parts":[{"text":"native","thoughtSignature":"preserved"}]})
        .to_string();
    seed_legacy(&db, session_id, &initial, &snapshot, &native);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let current = storage.get_session(session_id).await.unwrap();
    assert_eq!(
        planning_state(&storage, &current.boundary()).await.unwrap(),
        later
    );
    assert_eq!(
        load_context(&storage, session_id).await.unwrap().transcript[0].narrative,
        "正文"
    );
    assert_eq!(
        writer_response(&storage, "old", "model")
            .await
            .unwrap()
            .unwrap()
            .parts[0]["thoughtSignature"],
        "preserved"
    );
    assert_eq!(
        storage
            .cached_documents("nekos.balance/definitions", &["old".into()])
            .await
            .unwrap()
            .len(),
        1
    );
    let document = storage
        .document_at(&current.boundary(), "nekos.planning")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        document,
        Document::encode("nekos.planning", later.version, &later).unwrap()
    );
    let fork = fork_before_validating_planning(&storage, session_id, "old")
        .await
        .unwrap();
    assert_eq!(
        planning_state(&storage, &fork.boundary()).await.unwrap(),
        PlanningState::default()
    );
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let reopened = Storage::open(&path).await.unwrap();
    assert_eq!(
        planning_state(&reopened, &current.boundary())
            .await
            .unwrap(),
        later
    );
    assert_eq!(
        db.query_row::<String, _, _>("SELECT state_json FROM world_snapshots", [], |r| r.get(0))
            .unwrap(),
        snapshot
    );
    assert_eq!(
        db.query_row::<String, _, _>("SELECT content_json FROM writer_responses", [], |r| r
            .get(0))
            .unwrap(),
        native
    );
    assert_eq!(
        db.query_row::<i64, _, _>(
            "SELECT count(*) FROM schema_migrations WHERE name='component-documents-v1'",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        1
    );
}

fn seed_legacy(db: &Connection, session: &str, initial: &str, snapshot: &str, native: &str) {
    db.execute(
        "INSERT INTO activity_initial_states VALUES (?1,?2)",
        params![session, initial],
    )
    .unwrap();
    db.execute("INSERT INTO turns(id,session_id,request_id,turn_sequence,user_input,end_time,usage_json) VALUES ('old',?1,'request',1,'input','2026-10-01T12:01:00Z','[]')",[&session]).unwrap();
    db.execute(
        "UPDATE session_last_turns SET last_turn_id='old' WHERE session_id=?1",
        [&session],
    )
    .unwrap();
    db.execute(
        "INSERT INTO narrative_outputs VALUES ('old','正文','[]')",
        [],
    )
    .unwrap();
    db.execute("INSERT INTO world_snapshots VALUES ('old',?1)", [&snapshot])
        .unwrap();
    db.execute(
        "INSERT INTO writer_responses VALUES ('old','model',?1)",
        [&native],
    )
    .unwrap();
    db.execute(
        "INSERT INTO balance_labels VALUES ('old','definitions','[]')",
        [],
    )
    .unwrap();
}

#[tokio::test]
async fn failed_document_import_rolls_back_payloads_and_marker_then_can_be_retried() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("failed-import.db");
    let db = legacy_database(&path);
    let session_id = "session";
    let world = serde_json::to_string(&PlanningState::default()).unwrap();
    let receipt = json!({"role":"model","parts":[{"text":"native"}]}).to_string();
    seed_legacy(&db, session_id, &world, &world, &receipt);
    db.execute_batch("CREATE TRIGGER reject_world_import BEFORE INSERT ON commit_documents WHEN NEW.kind='nekos.world' BEGIN SELECT RAISE(ABORT,'injected import failure'); END;").unwrap();
    assert!(nekos_storage_migrate::apply(&path).is_err());
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM commit_documents", [], |r| r.get(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row::<i64, _, _>(
            "SELECT count(*) FROM schema_migrations WHERE name='component-documents-v1'",
            [],
            |r| r.get(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        db.query_row::<String, _, _>("SELECT state_json FROM world_snapshots", [], |r| r.get(0))
            .unwrap(),
        world
    );
    db.execute_batch("DROP TRIGGER reject_world_import")
        .unwrap();
    nekos_storage_migrate::apply(&path).unwrap();
    let recovered = Storage::open(&path).await.unwrap();
    assert_eq!(
        load_context(&recovered, session_id)
            .await
            .unwrap()
            .transcript[0]
            .narrative,
        "正文"
    );
    assert_eq!(
        db.query_row::<i64, _, _>("SELECT count(*) FROM commit_documents", [], |r| r.get(0))
            .unwrap(),
        3
    );
}

fn legacy_database(path: &std::path::Path) -> Connection {
    let db = Connection::open(path).unwrap();
    db.execute_batch(include_str!("fixtures/storage_legacy.sql"))
        .unwrap();
    db.execute_batch("INSERT INTO schema_migrations(name) VALUES ('narrative-newlines-and-history-v1'), ('inference-separation-v1'), ('canonical-scene-layout-v1');
        INSERT INTO sessions(id, player_character, initial_time) VALUES ('session', 'player', '2026-10-01T12:00:00Z');
        INSERT INTO session_last_turns(session_id) VALUES ('session');
        INSERT INTO character_canon(session_id, natural_language_text) VALUES ('session', 'canon');").unwrap();
    db
}

#[test]
fn v19_metrics_removal_preserves_gameplay_and_resets_only_legacy_pressure() {
    let mut expected = PlanningState::default();
    let drama = expected.drama.as_mut().unwrap();
    drama.cooldown_remaining = 2;
    drama.appearances_through_turn = 42;
    drama
        .appearances
        .push(nekos::components::planning::drama::AppearanceBatch {
            turn: 42,
            facets: vec![nekos::components::planning::drama::Appearance {
                actor: "巧克力".into(),
                facet_id: "shared_food".into(),
            }],
        });
    expected.relationships.through = 42;
    let mut old = serde_json::to_value(&expected).unwrap();
    old["version"] = json!(19);
    old["drama"]["pressure"] = json!(7.8);
    old["drama"]["metrics"] = json!({"actors":[]});
    old["drama"]["window_turns"] = json!([41, 42]);
    old["drama"]["persona_evidence_floor"] = json!(30);
    old["drama"]["persona_evidence_watermarks"] = json!({"巧克力":42});
    old["drama"]["last_trace"] = json!({"repetition_pressure_increment":2});
    let migrated = PlanningState::decode(&old.to_string()).unwrap();
    assert_eq!(migrated, expected);
    let mut current = migrated;
    current.drama.as_mut().unwrap().pressure = 3.4;
    assert_eq!(
        PlanningState::decode(&serde_json::to_string(&current).unwrap()).unwrap(),
        current
    );
    let mut corrupt = old;
    corrupt["drama"]["unknown_gameplay_field"] = json!(true);
    assert!(PlanningState::decode(&corrupt.to_string()).is_err());
}

#[tokio::test]
async fn narrative_v1_with_options_migrates_on_load_while_v2_rejects_unknown_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("narrative-v1.db");
    let db = legacy_database(&path);
    let world = serde_json::to_string(&PlanningState::default()).unwrap();
    let native = json!({"role":"model","parts":[{"text":"native"}]}).to_string();
    seed_legacy(&db, "session", &world, &world, &native);
    db.execute(
        "UPDATE narrative_outputs SET options_json = ?1 WHERE turn_id = 'old'",
        [json!([{"label":"回应","input":"嘉祥：早安。"}]).to_string()],
    )
    .unwrap();
    drop(db);

    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let context = load_context(&storage, "session").await.unwrap();
    assert_eq!(context.transcript.len(), 1);
    assert_eq!(context.transcript[0].narrative, "正文");
    drop(storage);

    let db = Connection::open(&path).unwrap();
    let (version, payload): (u32, String) = db
        .query_row(
            "SELECT version, payload_json FROM commit_documents WHERE turn_id='old' AND kind='nekos.narrative'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(version, 1);
    assert!(serde_json::from_str::<serde_json::Value>(&payload).unwrap().get("options").is_some());

    db.execute(
        "INSERT OR REPLACE INTO commit_documents(turn_id, kind, version, payload_json) VALUES ('old', 'nekos.narrative', 2, ?1)",
        [json!({"narrative":"正文","options":[{"label":"回应","input":"嘉祥：早安。"}]}).to_string()],
    )
    .unwrap();
    drop(db);

    let storage = Storage::open(&path).await.unwrap();
    assert!(load_context(&storage, "session").await.is_err());
}

#[tokio::test]
async fn v24_to_v25_migration_initializes_environment_fields_and_rejects_malformed_v25() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("planning-v24.db");
    let db = legacy_database(&path);
    let mut v24 = serde_json::to_value(PlanningState::default()).unwrap();
    v24["version"] = json!(24);
    let creative = v24["drama"]["creative"].as_object_mut().unwrap();
    for field in [
        "environment_pressure",
        "environment_cooldown_remaining",
        "selected_environment",
        "pending_environment_review",
        "recent_realized_environments",
    ] {
        creative.remove(field);
    }
    let source = v24.to_string();
    let native = json!({"role":"model","parts":[{"text":"native"}]}).to_string();
    seed_legacy(&db, "session", &source, &source, &native);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let session = storage.get_session("session").await.unwrap();
    let migrated = planning_state(&storage, &session.boundary()).await.unwrap();
    assert_eq!(migrated.version, PlanningState::VERSION);
    let migrated_creative = &migrated.drama.as_ref().unwrap().creative;
    assert!(migrated_creative.environment_pressure.abs() < f64::EPSILON);
    assert_eq!(migrated_creative.environment_cooldown_remaining, 0);
    assert!(migrated_creative.selected_environment.is_none());
    assert!(migrated_creative.pending_environment_review.is_none());
    assert!(migrated_creative.recent_realized_environments.is_empty());

    // Malformed v25 snapshots (negative pressure, blank condition, 0 or 3 sensory_details) are rejected.
    let mut bad_pressure = serde_json::to_value(&migrated).unwrap();
    bad_pressure["drama"]["creative"]["environment_pressure"] = json!(-1.0);
    assert!(serde_json::from_value::<PlanningState>(bad_pressure).is_err());

    let mut bad_sensory_empty = serde_json::to_value(&migrated).unwrap();
    bad_sensory_empty["drama"]["creative"]["selected_environment"] = json!({
        "id": "env-1",
        "trigger_kind": "entry",
        "departure_tier": "everyday",
        "condition": "清晨海风略凉。",
        "sensory_details": [],
        "source_turn": 1
    });
    assert!(serde_json::from_value::<PlanningState>(bad_sensory_empty).is_err());

    let mut bad_sensory_three = serde_json::to_value(&migrated).unwrap();
    bad_sensory_three["drama"]["creative"]["selected_environment"] = json!({
        "id": "env-1",
        "trigger_kind": "entry",
        "departure_tier": "everyday",
        "condition": "清晨海风略凉。",
        "sensory_details": ["一", "二", "三"],
        "source_turn": 1
    });
    assert!(serde_json::from_value::<PlanningState>(bad_sensory_three).is_err());
}
