#[path = "../storage-migrate/tests/fixtures/planning/mod.rs"]
mod historical_planning;
use nekos::components::planning::config::file::PlanningConfigFile;
use nekos::components::planning::persistence::planning_state;
use nekos::components::planning::state::PlanningState;
use nekos::components::sessions::fork_before_validating_planning;
use nekos_contracts::persistence::{CommitBatch, Document, Session};
use nekos_storage::Storage;
use serde_json::{Value, json};
use std::path::Path;

fn legacy_state(version: u32) -> Value {
    let mut state = historical_planning::state(version);
    if version == 16 {
        let drama = state["drama"].as_object_mut().unwrap();
        drama.insert("topology".into(), json!({"turns":[],"through":0}));
        drama.insert("history".into(), json!([["香草"]]));
        drama.insert("facet_history".into(), json!({"香草":["vanilla_3"]}));
        drama.insert("missed_facets".into(), json!({"香草":{"vanilla_3":5}}));
    }
    state
}

async fn commit(
    storage: &Storage,
    session: &Session,
    sequence: u64,
    documents: Vec<Document>,
) -> Session {
    storage
        .commit_batch(CommitBatch {
            expected: session.boundary(),
            turn_id: format!("turn-{sequence}"),
            request_id: format!("request-{sequence}"),
            turn_sequence: sequence,
            user_input: "旁观".into(),
            end_time: "2026-10-01T12:01:00Z".into(),
            usage: vec![],
            attempt_id: "unused-test-attempt".into(),
            documents,
        })
        .await
        .unwrap();
    storage.get_session(&session.id).await.unwrap()
}

#[tokio::test]
async fn explicit_v17_migration_preserves_visible_heads_and_existing_forks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("planning.db");
    let storage = Storage::open(&path).await.unwrap();
    let initial = legacy_state(17);
    let session = storage
        .create_session_with_documents(
            "2026-10-01T12:00:00Z",
            "嘉祥",
            vec![Document::encode("nekos.planning", 17, &initial).unwrap()],
        )
        .await
        .unwrap();
    let mut source = initial;
    source["drama"]["window_turns"] = json!([900]);
    source["drama"]["appearances_through"] = json!(999);
    source["drama"]["pressure"] = json!(8.5);
    let document = Document::encode("nekos.planning", 17, &source).unwrap();
    let one = commit(&storage, &session, 1, vec![document.clone()]).await;
    let two = commit(&storage, &one, 2, vec![]).await;
    // Existing forks are migrated too, including an uncommitted empty multi-level fork.
    let existing_fork = storage.fork_at(&two.id, Some("turn-2")).await.unwrap();
    let empty_fork = storage.fork_at(&two.id, None).await.unwrap();
    let nested_empty_fork = storage.fork_at(&empty_fork.id, None).await.unwrap();
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let migrated = planning_state(&storage, &two.boundary()).await.unwrap();
    assert_eq!(migrated.version, PlanningState::VERSION);
    assert_eq!(migrated.relationships.through, 2);
    assert_eq!(migrated.relationships.last_advanced_turn, 2);
    assert_eq!(
        planning_state(&storage, &existing_fork.boundary())
            .await
            .unwrap()
            .relationships
            .through,
        2
    );
    for fork in [&empty_fork, &nested_empty_fork] {
        assert_eq!(
            planning_state(&storage, &fork.boundary())
                .await
                .unwrap()
                .relationships
                .through,
            0
        );
    }
    assert!(migrated.relationships.groups.is_empty());
    assert!(migrated.relationships.choice.is_none());
    assert!(migrated.relationships.trace.is_none());
    assert_eq!(json!(migrated.drama.as_ref().unwrap().pressure), json!(0.0));
    let fork = fork_before_validating_planning(&storage, &two.id, "turn-2")
        .await
        .unwrap();
    let forked = planning_state(&storage, &fork.boundary()).await.unwrap();
    assert_eq!(forked.relationships.through, 1);
    assert_eq!(forked.relationships.last_advanced_turn, 1);
    let initial_fork = fork_before_validating_planning(&storage, &two.id, "turn-1")
        .await
        .unwrap();
    assert_eq!(
        planning_state(&storage, &initial_fork.boundary())
            .await
            .unwrap()
            .relationships
            .through,
        0
    );
    assert_eq!(
        storage
            .document_at(&two.boundary(), "nekos.planning")
            .await
            .unwrap()
            .unwrap(),
        Document::encode("nekos.planning", migrated.version, &migrated).unwrap()
    );
    assert_eq!(
        planning_state(&storage, &two.boundary()).await.unwrap(),
        migrated
    );
}

#[tokio::test]
async fn explicit_v16_chain_migration_removes_legacy_repetition_pressure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("planning.db");
    let storage = Storage::open(&path).await.unwrap();
    let mut source = legacy_state(16);
    source["drama"]["pressure"] = json!(6.25);
    source["drama"]["last_trace"] = json!({"turn": 10000});
    let document = Document::encode("nekos.planning", 16, &source).unwrap();
    let session = storage
        .create_session_with_documents("2026-10-01T12:00:00Z", "嘉祥", vec![document.clone()])
        .await
        .unwrap();
    let current = commit(&storage, &session, 1, vec![document.clone()]).await;
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    let migrated = planning_state(&storage, &current.boundary()).await.unwrap();
    assert_eq!(migrated.version, PlanningState::VERSION);
    assert_eq!(migrated.relationships.through, 1);
    assert_eq!(migrated.relationships.last_advanced_turn, 1);
    assert!(migrated.relationships.groups.is_empty());
    let drama = migrated.drama.as_ref().unwrap();
    assert_eq!(json!(drama.pressure), json!(0.0));
    let migrated_json = serde_json::to_value(&migrated).unwrap();
    for removed in ["topology", "history", "facet_history", "missed_facets"] {
        assert!(migrated_json["drama"].get(removed).is_none());
    }
    assert_eq!(
        storage
            .document_at(&current.boundary(), "nekos.planning")
            .await
            .unwrap()
            .unwrap(),
        Document::encode("nekos.planning", migrated.version, &migrated).unwrap()
    );
}

#[test]
fn current_state_requires_explicit_relationship_fields_instead_of_legacy_defaults() {
    let current = serde_json::to_value(PlanningState::default()).unwrap();
    assert!(PlanningState::decode(&current.to_string()).is_ok());
    for field in ["through", "last_advanced_turn", "groups"] {
        let mut malformed = current.clone();
        malformed["relationships"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        assert!(PlanningState::decode(&malformed.to_string()).is_err());
    }
    let mut missing = current;
    missing.as_object_mut().unwrap().remove("relationships");
    assert!(PlanningState::decode(&missing.to_string()).is_err());
}

#[test]
fn relationship_configuration_has_explicit_independent_fields_even_when_disabled() {
    let original: toml::Value =
        toml::from_str(include_str!("fixtures/config/planning.toml")).unwrap();
    for field in [
        "enabled",
        "base_probability",
        "missed_probability_step",
        "candidate_catalog_file",
        "group_catalog_file",
    ] {
        for enabled in [true, false] {
            let mut edited = original.clone();
            edited["relationship_characterizations"]["enabled"] = enabled.into();
            edited["relationship_characterizations"]
                .as_table_mut()
                .unwrap()
                .remove(field)
                .unwrap();
            let error = PlanningConfigFile::parse(&toml::to_string(&edited).unwrap())
                .err()
                .unwrap();
            assert!(error.to_string().contains(field), "{error}");
        }
    }
    let mut independent = original;
    independent["drama_designer"]["enabled"] = false.into();
    independent["drama_designer"]["characterization_catalog_file"] =
        "does-not-exist-ordinary-catalog.json".into();
    let planning = PlanningConfigFile::parse(&toml::to_string(&independent).unwrap())
        .unwrap()
        .planner(Path::new("tests/fixtures/config"))
        .unwrap()
        .unwrap();
    assert!(planning.relationships.enabled);
    assert!(!planning.relationships.candidates.is_empty());
}

#[test]
fn group_catalog_rejects_unknown_mismatched_duplicate_members_and_duplicate_groups() {
    let original: toml::Value =
        toml::from_str(include_str!("fixtures/config/planning.toml")).unwrap();
    let configured: Vec<nekos::components::planning::relationship::Group> = serde_json::from_str(
        include_str!("fixtures/config/prompts/relationship-groups.json"),
    )
    .unwrap();
    PlanningConfigFile::parse(&toml::to_string(&original).unwrap())
        .unwrap()
        .planner(Path::new("tests/fixtures/config"))
        .unwrap()
        .unwrap();
    let mut unknown = configured.clone();
    unknown[0].candidate_ids[0] = "not-configured".into();
    let mut wrong_actor = configured.clone();
    wrong_actor[0].actor = "红豆".into();
    let mut duplicate_member = configured.clone();
    let repeated = duplicate_member[0].candidate_ids[0].clone();
    duplicate_member[0].candidate_ids.push(repeated);
    let mut duplicate_group = configured;
    duplicate_group.push(duplicate_group[0].clone());
    for (variant, reason) in [
        (unknown, "unknown candidate"),
        (wrong_actor, "must match"),
        (duplicate_member, "appears more than once"),
        (duplicate_group, "duplicate group.id"),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("groups.json");
        std::fs::write(&path, serde_json::to_string(&variant).unwrap()).unwrap();
        let mut edited = original.clone();
        edited["relationship_characterizations"]["group_catalog_file"] =
            path.to_str().unwrap().into();
        let file = PlanningConfigFile::parse(&toml::to_string(&edited).unwrap()).unwrap();
        let error = file
            .planner(Path::new("tests/fixtures/config"))
            .unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
    }
}

#[tokio::test]
async fn explicit_migration_keeps_planning_tombstones_in_history_and_forks() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("tombstone.db");
    let storage = Storage::open(&path).await.unwrap();
    let initial = legacy_state(17);
    let session = storage
        .create_session_with_documents(
            "2026-10-01T12:00:00Z",
            "嘉祥",
            vec![Document::encode("nekos.planning", 17, &initial).unwrap()],
        )
        .await
        .unwrap();
    let tombstone = Document::new("nekos.planning".into(), 17, None)
        .check()
        .unwrap();
    let one = commit(&storage, &session, 1, vec![tombstone]).await;
    let two = commit(&storage, &one, 2, vec![]).await;
    let fork = storage.fork_at(&two.id, Some("turn-2")).await.unwrap();
    drop(storage);
    nekos_storage_migrate::apply(&path).unwrap();
    let storage = Storage::open(&path).await.unwrap();
    for session in [&one, &two, &fork] {
        assert!(
            storage
                .document_at(&session.boundary(), "nekos.planning")
                .await
                .unwrap()
                .is_none()
        );
        assert!(planning_state(&storage, &session.boundary()).await.is_err());
    }
    let db = nekos_storage_schema::rusqlite::Connection::open(&path).unwrap();
    let (version, payload): (u32, Option<String>) = db.query_row("SELECT version,payload_json FROM commit_documents WHERE turn_id='turn-1' AND kind='nekos.planning'", [], |row| Ok((row.get(0)?,row.get(1)?))).unwrap();
    assert_eq!(version, PlanningState::VERSION);
    assert!(payload.is_none());
    assert_eq!(db.query_row::<i64,_,_>("SELECT count(*) FROM commit_documents WHERE turn_id='turn-2' AND kind='nekos.planning'", [], |row| row.get(0)).unwrap(), 0);
}
