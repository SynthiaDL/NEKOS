#[path = "../storage-migrate/tests/fixtures/planning/mod.rs"]
mod historical_planning;
use nekos::components::context::persistence::load_context;
use nekos::components::planning::persistence::planning_state;
use nekos::components::planning::state::PlanningState;
use nekos::components::sessions::fork_before_validating_planning;
use nekos::components::writing::persistence::writer_response;
use nekos_contracts::persistence::Document;
use nekos_storage::Storage;
use serde_json::json;
use tokio_rusqlite::rusqlite::{Connection, params};

#[tokio::test]
async fn explicit_migration_rewrites_v16_documents_before_runtime_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("planning-v16.db");
    let db = legacy_database(&path);
    let mut old = historical_planning::state(16);
    let drama = old["drama"].as_object_mut().unwrap();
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
        Document::encode("nekos.planning", migrated.version, &migrated).unwrap()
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
async fn business_rows_are_imported_once_preserving_facts_and_invalidating_old_label_cache() {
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
        planning_state(&storage, &current.boundary())
            .await
            .unwrap()
            .as_state(),
        &later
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
        0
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
        planning_state(&storage, &fork.boundary())
            .await
            .unwrap()
            .as_state(),
        &PlanningState::default()
    );
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let reopened = Storage::open(&path).await.unwrap();
    assert_eq!(
        planning_state(&reopened, &current.boundary())
            .await
            .unwrap()
            .as_state(),
        &later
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

#[tokio::test]
async fn explicit_v19_migration_preserves_gameplay_and_resets_only_legacy_pressure() {
    let mut expected = PlanningState::default();
    let drama = expected.drama.as_mut().unwrap();
    drama.cooldown_remaining = 2;
    drama.creative.last_setup_turn = Some(1);
    // A committed legacy turn cannot seed a newly discovered running gag.
    drama.creative.gag_discovery_blocked = true;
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
    let mut old = historical_planning::state(19);
    old["drama"]["cooldown_remaining"] = json!(2);
    old["drama"]["appearances_through"] = json!(42);
    old["drama"]["appearances"] = json!([{
        "turn": 42, "facets": [{"actor": "巧克力", "facet_id": "shared_food"}]
    }]);
    old["relationships"]["through"] = json!(42);
    old["drama"]["pressure"] = json!(7.8);
    old["drama"]["metrics"] = json!({"actors":[]});
    old["drama"]["window_turns"] = json!([41, 42]);
    old["drama"]["persona_evidence_floor"] = json!(30);
    old["drama"]["persona_evidence_watermarks"] = json!({"巧克力":42});
    old["drama"]["last_trace"] = json!({"repetition_pressure_increment":2});
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("planning-v19.db");
    let db = legacy_database(&path);
    let source = old.to_string();
    let native = json!({"role":"model","parts":[{"text":"native"}]}).to_string();
    seed_legacy(&db, "session", &source, &source, &native);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let session = storage.get_session("session").await.unwrap();
    let migrated = planning_state(&storage, &session.boundary()).await.unwrap();
    assert_eq!(migrated.as_state(), &expected);
    let mut current = migrated.into_state();
    current.drama.as_mut().unwrap().pressure = 3.4;
    assert_eq!(
        PlanningState::decode(&serde_json::to_string(&current).unwrap())
            .unwrap()
            .as_state(),
        &current
    );
    let mut corrupt = old;
    corrupt["drama"]["unknown_gameplay_field"] = json!(true);
    assert!(PlanningState::decode(&corrupt.to_string()).is_err());
}

#[tokio::test]
async fn explicit_migration_rewrites_narrative_v1_while_runtime_rejects_invalid_v2() {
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
    assert_eq!(version, 2);
    assert!(
        serde_json::from_str::<serde_json::Value>(&payload)
            .unwrap()
            .get("options")
            .is_none()
    );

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
async fn explicit_v24_migration_initializes_current_environment_fields() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("planning-v24.db");
    let db = legacy_database(&path);
    let v24 = historical_planning::state(24);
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

    // Malformed current snapshots (negative pressure, blank condition, 0 or 3 sensory_details) are rejected.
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

#[tokio::test]
async fn every_supported_frozen_planning_fixture_migrates_to_runtime_current_format() {
    for version in 16..=PlanningState::VERSION {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(format!("planning-v{version}.db"));
        let db = legacy_database(&path);
        let source = historical_planning::state(version).to_string();
        let native = json!({"role":"model","parts":[{"text":"native"}]}).to_string();
        seed_legacy(&db, "session", &source, &source, &native);
        drop(db);
        nekos_storage_migrate::apply(&path).unwrap();
        let storage = Storage::open(&path).await.unwrap();
        let session = storage.get_session("session").await.unwrap();
        let state = planning_state(&storage, &session.boundary()).await.unwrap();
        assert_eq!(state.version, PlanningState::VERSION, "input v{version}");
        let stored = storage
            .document_at(&session.boundary(), "nekos.planning")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored,
            Document::encode("nekos.planning", state.version, &state).unwrap()
        );
        assert_eq!(
            load_context(&storage, "session").await.unwrap().transcript[0].narrative,
            "正文"
        );
    }
}

#[tokio::test]
async fn current_layout_runtime_rejects_old_planning_without_rewriting_then_explicit_apply_repairs()
{
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("current-layout-old-payload.db");
    let storage = Storage::open(&path).await.unwrap();
    let source = historical_planning::state(25);
    let original = Document::encode("nekos.planning", 25, &source).unwrap();
    let session = storage
        .create_session_with_documents("2026-10-01T12:00:00Z", "嘉祥", vec![original.clone()])
        .await
        .unwrap();
    let error = planning_state(&storage, &session.boundary())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("nekos-storage-migrate"));
    assert_eq!(
        storage
            .document_at(&session.boundary(), "nekos.planning")
            .await
            .unwrap()
            .unwrap(),
        original
    );
    assert!(PlanningState::decode(&source.to_string()).is_err());
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    assert_eq!(
        planning_state(&storage, &session.boundary())
            .await
            .unwrap()
            .version,
        PlanningState::VERSION
    );
}

#[path = "document_migration/history_cases.rs"]
mod history_cases;

#[tokio::test]
async fn business_migration_preserves_real_options_and_their_fork_visibility() {
    use nekos::components::options::persistence::{
        StoredOptions, StoredOptionsData, load_options, save_options,
    };
    use nekos::components::options::types::SuggestedOption;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("options.db");
    let storage = Storage::open(&path).await.unwrap();
    let session =
        nekos::components::sessions::create_session(&storage, "2026-10-01T12:00:00Z", "嘉祥")
            .await
            .unwrap();
    let options = StoredOptions::new(StoredOptionsData {
        player_character: "嘉祥".into(),
        player_hint: Some("厨房".into()),
        attempt_id: "options-attempt".into(),
        options: vec![SuggestedOption {
            input: "嘉祥：早安。".into(),
            note: None,
        }],
    })
    .check()
    .unwrap();
    storage
        .start_attempt(
            nekos_contracts::persistence::CheckedGenerationAttempt::running(
                options.attempt_id.clone(),
                session.id.clone(),
                "req-options".into(),
                None,
                nekos_contracts::persistence::AttemptKind::Options,
            ),
        )
        .await
        .unwrap();
    save_options(&storage, &session.boundary(), &options)
        .await
        .unwrap();
    let db = Connection::open(&path).unwrap();
    let source = historical_planning::state(25);
    db.execute("UPDATE initial_documents SET version=25,payload_json=?1 WHERE session_id=?2 AND kind='nekos.planning'", params![source.to_string(),session.id]).unwrap();
    drop(db);
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    assert_eq!(
        load_options(&storage, &session.boundary(), "嘉祥")
            .await
            .unwrap(),
        Some(options.clone())
    );
    let fork =
        nekos::components::sessions::fork_at_validating_planning(&storage, &session.id, None)
            .await
            .unwrap();
    assert_eq!(
        load_options(&storage, &fork.boundary(), "嘉祥")
            .await
            .unwrap(),
        Some(options.clone())
    );
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    assert_eq!(
        load_options(&storage, &session.boundary(), "嘉祥")
            .await
            .unwrap(),
        Some(options.clone())
    );
    assert_eq!(
        load_options(&storage, &fork.boundary(), "嘉祥")
            .await
            .unwrap(),
        Some(options)
    );
}

#[tokio::test]
async fn v35_to_v36_backfilled_background_actors_decode_cleanly_at_runtime() {
    use nekos::components::planning::background::BackgroundUpdateRecord;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v35-runtime-decode.sqlite3");
    let storage = Storage::open(&path).await.unwrap();
    let session =
        nekos::components::sessions::create_session(&storage, "2026-10-01T08:00:00Z", "嘉祥")
            .await
            .unwrap();
    drop(storage);

    let make_v35 = |through: &str, loc: &str, act: &str| {
        let mut doc = historical_planning::state(35);
        doc["through_time"] = json!(through);
        doc["background"]["actors"] = json!({
            "草莓": {"actor": "草莓", "location": loc, "action": act}
        });
        doc.to_string()
    };

    let db = Connection::open(&path).unwrap();
    db.execute(
        "UPDATE initial_documents SET version=35, payload_json=?1 WHERE session_id=?2 AND kind='nekos.planning'",
        params![historical_planning::state(35).to_string(), session.id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO turns(id,session_id,parent_turn_id,request_id,turn_sequence,user_input,end_time,usage_json)
         VALUES('t1',?1,NULL,'r1',1,'u1','2026-10-01T08:05:00Z','[]'),
               ('t2',?1,'t1','r2',2,'u2','2026-10-01T08:10:00Z','[]')",
        params![session.id],
    )
    .unwrap();
    db.execute(
        "UPDATE session_last_turns SET last_turn_id='t2' WHERE session_id=?1",
        params![session.id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO commit_documents(turn_id,kind,version,payload_json) VALUES
         ('t1','nekos.planning',35,?1),
         ('t2','nekos.planning',35,?2)",
        params![
            make_v35("2026-10-01T08:00:00Z", "投沙包摊", "投出第一枚沙包"),
            make_v35("2026-10-01T08:05:00Z", "投沙包摊", "赢下小灯塔挂件"),
        ],
    )
    .unwrap();
    drop(db);

    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let reloaded = storage.get_session(&session.id).await.unwrap();
    let state = planning_state(&storage, &reloaded.boundary()).await.unwrap();
    assert_eq!(state.version, PlanningState::VERSION);
    let ichigo = &state.background.actors["草莓"];
    assert_eq!(ichigo.location, "投沙包摊");
    assert_eq!(ichigo.action, "赢下小灯塔挂件");
    assert_eq!(ichigo.offscreen_since, "2026-10-01T08:00:00Z");
    assert_eq!(ichigo.updated_at, "2026-10-01T08:05:00Z");
    assert_eq!(
        ichigo.prior_updates,
        vec![BackgroundUpdateRecord {
            at: "2026-10-01T08:00:00Z".into(),
            location: "投沙包摊".into(),
            action: "投出第一枚沙包".into(),
        }]
    );
}

#[tokio::test]
async fn v36_to_v37_strips_payoff_opening_unresolved_and_decodes_cleanly_at_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v36-runtime-decode.sqlite3");
    let storage = Storage::open(&path).await.unwrap();
    let session =
        nekos::components::sessions::create_session(&storage, "2026-10-01T08:00:00Z", "嘉祥")
            .await
            .unwrap();
    drop(storage);

    let mut v36 = historical_planning::state(36);
    v36["drama"]["creative"]["hooks"] = json!([{
        "id": "hook-1",
        "proposal": {
            "detail": "柜台上的旧糖纸",
            "existing_evidence": null,
            "earliest_time": null
        },
        "status": "ready",
        "evidence": [],
        "ready_since": 1,
        "payoff_backoff_until_turn": null,
        "payoff_miss_count": 0,
        "created_turn": 1,
        "created_at": "2026-10-01T08:00:00Z"
    }]);
    v36["drama"]["creative"]["selected_payoff"] = json!("hook-1");
    v36["drama"]["creative"]["payoff_opening"] = json!({
        "beginning": "巧克力顺手捏起糖纸递回糖盒旁",
        "new_details": ["糖纸沾了一点糖霜"],
        "actors": ["巧克力", "香草"],
        "selection_actors": ["巧克力"],
        "unresolved": "巧克力怎么处理糖纸"
    });
    v36["drama"]["creative"]["proposal_rejections"] = json!([{
        "turn": 1,
        "sources": ["continuity_reality"],
        "rejection": {
            "proposal_ref": "payoff:hook-1:turn-1",
            "scope": "current_proposal",
            "faulty_premise": "premise",
            "basis": "basis",
            "future_impact": null
        },
        "original": {
            "reference": "payoff:hook-1:turn-1",
            "kind": "payoff",
            "owner_id": "hook-1",
            "content": {
                "beginning": "被拒开端",
                "new_details": [],
                "actors": ["巧克力"],
                "selection_actors": ["巧克力"],
                "unresolved": "旧未决"
            }
        }
    }]);

    let db = Connection::open(&path).unwrap();
    db.execute(
        "UPDATE initial_documents SET version=36, payload_json=?1 WHERE session_id=?2 AND kind='nekos.planning'",
        params![v36.to_string(), session.id],
    )
    .unwrap();
    drop(db);

    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let reloaded = storage.get_session(&session.id).await.unwrap();
    let state = planning_state(&storage, &reloaded.boundary()).await.unwrap();
    assert_eq!(state.version, PlanningState::VERSION);
    let drama = state.drama.as_ref().unwrap();
    let selected = drama.creative.selected_payoff.as_ref().unwrap();
    assert_eq!(selected.hook_id, "hook-1");
    let migrated = serde_json::to_value(&state).unwrap();
    assert!(
        migrated["drama"]["creative"]
            .get("payoff_opening")
            .is_none()
    );
    let archived = &migrated["drama"]["creative"]["proposal_rejections"][0]["original"]["content"];
    assert_eq!(archived["source"], "archived");
    assert_eq!(archived["cue"], "被拒开端");
    assert_eq!(drama.creative.proposal_rejections.len(), 1);

    let mut invalid = migrated;
    invalid["drama"]["creative"]["payoff_opening"]["unresolved"] = json!("stale");
    assert!(PlanningState::decode(&invalid.to_string()).is_err());
}

#[tokio::test]
async fn v37_to_v38_clears_closing_unresolved_strips_new_details_and_renames_payoff_cue_at_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v37-runtime-decode.sqlite3");
    let storage = Storage::open(&path).await.unwrap();
    let session =
        nekos::components::sessions::create_session(&storage, "2026-10-01T08:00:00Z", "嘉祥")
            .await
            .unwrap();
    drop(storage);

    let mut v37 = historical_planning::state(37);
    v37["drama"]["creative"]["hooks"] = json!([{
        "id": "hook-1",
        "proposal": {
            "detail": "柜台上的旧糖纸",
            "existing_evidence": null,
            "earliest_time": null
        },
        "status": "ready",
        "evidence": [],
        "ready_since": 1,
        "payoff_backoff_until_turn": null,
        "payoff_miss_count": 0,
        "created_turn": 1,
        "created_at": "2026-10-01T08:00:00Z"
    }]);
    v37["drama"]["creative"]["selected_payoff"] = json!("hook-1");
    v37["drama"]["creative"]["payoff_opening"] = json!({
        "beginning": "草莓借茶单话题问闻茶叶",
        "new_details": ["茶罐盖微松"],
        "actors": ["草莓", "枫"],
        "selection_actors": ["草莓"]
    });
    v37["drama"]["creative"]["selected_comedy_beat"] = json!({
        "id": "escalation-turn-3",
        "kind": "escalation",
        "gag_id": "gag-1",
        "opening": {
            "mode": "closing",
            "buildup": "蓄势",
            "punch": "爆点",
            "aftershock": null,
            "new_details": ["多余细节"],
            "actors": ["巧克力"],
            "selection_actors": [],
            "unresolved": "本拍收束",
            "gag_premise": null
        }
    });
    v37["drama"]["directions"] = json!([{
        "direction": {
            "id": "dir-1",
            "selections": [],
            "created_turn": 1,
            "created_at": "2026-10-01T08:00:00Z",
            "status": "pending",
            "evidence": [],
            "reason": ""
        },
        "opening": {
            "mode": "volley",
            "buildup": "蓄势",
            "punch": "爆点",
            "aftershock": "补刀",
            "new_details": ["旧细节"],
            "actors": ["巧克力", "香草"],
            "selection_actors": ["巧克力"],
            "unresolved": "香草怎么接招",
            "gag_premise": "前提"
        }
    }]);

    let db = Connection::open(&path).unwrap();
    db.execute(
        "UPDATE initial_documents SET version=37, payload_json=?1 WHERE session_id=?2 AND kind='nekos.planning'",
        params![v37.to_string(), session.id],
    )
    .unwrap();
    drop(db);

    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let reloaded = storage.get_session(&session.id).await.unwrap();
    let state = planning_state(&storage, &reloaded.boundary()).await.unwrap();
    assert_eq!(state.version, PlanningState::VERSION);
    let drama = state.drama.as_ref().unwrap();
    assert_eq!(
        drama.creative.selected_payoff.as_ref().unwrap().hook_id,
        "hook-1"
    );
    assert_eq!(
        drama
            .creative
            .selected_comedy_beat
            .as_ref()
            .unwrap()
            .opening
            .unresolved,
        None
    );
    assert_eq!(drama.directions[0].core.id, "dir-1");
    assert!(
        serde_json::to_value(&drama.directions[0])
            .unwrap()
            .get("opening")
            .is_none()
    );

    let mut bad_closing = serde_json::to_value(&state).unwrap();
    bad_closing["drama"]["creative"]["selected_comedy_beat"]["opening"]["unresolved"] =
        json!("非法敞口");
    assert!(PlanningState::decode(&bad_closing.to_string()).is_err());

    let mut bad_new_details = serde_json::to_value(&state).unwrap();
    bad_new_details["drama"]["creative"]["payoff_opening"]["new_details"] = json!([]);
    assert!(PlanningState::decode(&bad_new_details.to_string()).is_err());
}

#[tokio::test]
async fn v38_to_v39_drops_proposed_hooks_and_setup_rejections_and_decodes_cleanly_at_runtime() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("v38-runtime-decode.sqlite3");
    let storage = Storage::open(&path).await.unwrap();
    let session =
        nekos::components::sessions::create_session(&storage, "2026-10-01T08:00:00Z", "嘉祥")
            .await
            .unwrap();
    drop(storage);

    let mut v38 = historical_planning::state(38);
    v38["drama"]["creative"]["hooks"] = json!([
        {
            "id": "hook-proposed",
            "proposal": {
                "detail": "巧克力嘴角沾了巧克力酱",
                "existing_evidence": null,
                "earliest_time": null
            },
            "status": "proposed",
            "evidence": [],
            "ready_since": null,
            "payoff_backoff_until_turn": null,
            "payoff_miss_count": 0,
            "created_turn": 2,
            "created_at": "2026-10-01T08:05:00Z"
        },
        {
            "id": "hook-ready",
            "proposal": {
                "detail": "枫约回店后拿茶叶给草莓闻香",
                "existing_evidence": {"turn": 1},
                "earliest_time": null
            },
            "status": "ready",
            "evidence": [{"turn": 1}],
            "ready_since": 2,
            "payoff_backoff_until_turn": null,
            "payoff_miss_count": 0,
            "created_turn": 2,
            "created_at": "2026-10-01T08:05:00Z"
        }
    ]);
    v38["drama"]["creative"]["proposal_rejections"] = json!([
        {
            "turn": 2,
            "sources": ["continuity_reality"],
            "rejection": {
                "proposal_ref": "setup:hook-proposed:turn-2",
                "scope": "current_proposal",
                "faulty_premise": "premise",
                "basis": "basis",
                "future_impact": null
            },
            "original": {
                "reference": "setup:hook-proposed:turn-2",
                "kind": "setup",
                "owner_id": "hook-proposed",
                "content": {
                    "detail": "巧克力嘴角沾了巧克力酱",
                    "existing_evidence": null,
                    "earliest_time": null
                }
            }
        }
    ]);

    let db = Connection::open(&path).unwrap();
    db.execute(
        "UPDATE initial_documents SET version=38, payload_json=?1 WHERE session_id=?2 AND kind='nekos.planning'",
        params![v38.to_string(), session.id],
    )
    .unwrap();
    drop(db);

    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let reloaded = storage.get_session(&session.id).await.unwrap();
    let state = planning_state(&storage, &reloaded.boundary()).await.unwrap();
    assert_eq!(state.version, PlanningState::VERSION);
    let drama = state.drama.as_ref().unwrap();
    assert_eq!(drama.creative.hooks.len(), 1);
    assert_eq!(drama.creative.hooks[0].id, "hook-ready");
    assert_eq!(drama.creative.hooks[0].detail, "枫约回店后拿茶叶给草莓闻香");
    assert!(drama.creative.proposal_rejections.is_empty());

    let mut bad_proposed = serde_json::to_value(&state).unwrap();
    bad_proposed["drama"]["creative"]["hooks"][0]["status"] = json!("proposed");
    assert!(PlanningState::decode(&bad_proposed.to_string()).is_err());

    let mut bad_nested = serde_json::to_value(&state).unwrap();
    bad_nested["drama"]["creative"]["hooks"][0]["proposal"] = json!({"detail": "legacy"});
    assert!(PlanningState::decode(&bad_nested.to_string()).is_err());
}
