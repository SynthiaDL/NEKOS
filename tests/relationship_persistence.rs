use nekos::components::planning::config::file::PlanningConfigFile;
use nekos::components::planning::persistence::planning_state;
use nekos::components::planning::state::PlanningState;
use nekos::components::sessions::fork_before_validating_planning;
use nekos::contracts::persistence::{Boundary, CommitBatch, Document, Session};
use nekos::storage::Storage;
use serde_json::{Value, json};
use std::path::Path;

fn legacy_state(version: u32) -> Value {
    let mut state = serde_json::to_value(PlanningState::default()).unwrap();
    state["version"] = json!(version);
    state.as_object_mut().unwrap().remove("relationships");
    if version == 16 {
        let drama = state["drama"].as_object_mut().unwrap();
        drama.remove("activities");
        drama.remove("persona_evidence_floor");
        drama.remove("persona_evidence_watermarks");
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
            expected: Boundary::from(session),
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
async fn v17_migrates_at_visible_head_including_inherited_documents_and_forks() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("planning.db")).await.unwrap();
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
    let migrated = planning_state(&storage, &two).await.unwrap();
    assert_eq!(migrated.version, 19);
    assert_eq!(migrated.relationships.through, 2);
    assert_eq!(migrated.relationships.last_advanced_turn, 2);
    assert!(migrated.relationships.groups.is_empty());
    assert!(migrated.relationships.choice.is_none());
    assert!(migrated.relationships.trace.is_none());
    assert_eq!(json!(migrated.drama.as_ref().unwrap().pressure), json!(8.5));
    let fork = fork_before_validating_planning(&storage, &two.id, "turn-2")
        .await
        .unwrap();
    let forked = planning_state(&storage, &fork).await.unwrap();
    assert_eq!(forked.relationships.through, 1);
    assert_eq!(forked.relationships.last_advanced_turn, 1);
    let initial_fork = fork_before_validating_planning(&storage, &two.id, "turn-1")
        .await
        .unwrap();
    assert_eq!(
        planning_state(&storage, &initial_fork)
            .await
            .unwrap()
            .relationships
            .through,
        0
    );
    assert_eq!(
        storage
            .document_at(&Boundary::from(&two), "nekos.planning")
            .await
            .unwrap()
            .unwrap(),
        document
    );
    assert_eq!(planning_state(&storage, &two).await.unwrap(), migrated);
}

#[tokio::test]
async fn v16_chain_migration_preserves_prior_pressure_and_evidence_consumption_fix() {
    let dir = tempfile::tempdir().unwrap();
    let storage = Storage::open(dir.path().join("planning.db")).await.unwrap();
    let mut source = legacy_state(16);
    source["drama"]["pressure"] = json!(6.25);
    source["drama"]["last_trace"] = json!({"turn": 10000});
    let document = Document::encode("nekos.planning", 16, &source).unwrap();
    let session = storage
        .create_session_with_documents("2026-10-01T12:00:00Z", "嘉祥", vec![document.clone()])
        .await
        .unwrap();
    let current = commit(&storage, &session, 1, vec![document.clone()]).await;
    let migrated = planning_state(&storage, &current).await.unwrap();
    assert_eq!(migrated.version, 19);
    assert_eq!(migrated.relationships.through, 1);
    assert_eq!(migrated.relationships.last_advanced_turn, 1);
    assert!(migrated.relationships.groups.is_empty());
    let drama = migrated.drama.as_ref().unwrap();
    assert_eq!(json!(drama.pressure), json!(6.25));
    assert_eq!(drama.persona_evidence_floor, 1);
    assert!(drama.persona_evidence_watermarks.is_empty());
    let migrated_json = serde_json::to_value(migrated).unwrap();
    for removed in ["topology", "history", "facet_history", "missed_facets"] {
        assert!(migrated_json["drama"].get(removed).is_none());
    }
    assert_eq!(
        storage
            .document_at(&Boundary::from(&current), "nekos.planning")
            .await
            .unwrap()
            .unwrap(),
        document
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
    let original: toml::Value = toml::from_str(include_str!("../planning.toml")).unwrap();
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
                .remove(field);
            assert!(PlanningConfigFile::parse(&toml::to_string(&edited).unwrap()).is_err());
        }
    }
    let mut independent = original;
    independent["drama_designer"]["enabled"] = false.into();
    independent["drama_designer"]["characterization_catalog_file"] =
        "does-not-exist-ordinary-catalog.json".into();
    let planning = PlanningConfigFile::parse(&toml::to_string(&independent).unwrap())
        .unwrap()
        .planner(Path::new("."))
        .unwrap()
        .unwrap();
    assert!(planning.relationships.enabled);
    assert!(!planning.relationships.candidates.is_empty());
}

#[test]
fn group_catalog_rejects_unknown_mismatched_duplicate_members_and_duplicate_groups() {
    let original: toml::Value = toml::from_str(include_str!("../planning.toml")).unwrap();
    let configured: Vec<nekos::components::planning::relationship::Group> =
        serde_json::from_str(include_str!("../prompts/relationship-groups.json")).unwrap();
    let mut variants = Vec::new();
    let mut unknown = configured.clone();
    unknown[0].candidate_ids[0] = "not-configured".into();
    variants.push(unknown);
    let mut wrong_actor = configured.clone();
    wrong_actor[0].actor = "红豆".into();
    variants.push(wrong_actor);
    let mut duplicate_member = configured.clone();
    let repeated = duplicate_member[0].candidate_ids[0].clone();
    duplicate_member[0].candidate_ids.push(repeated);
    variants.push(duplicate_member);
    let mut duplicate_group = configured;
    duplicate_group.push(duplicate_group[0].clone());
    variants.push(duplicate_group);
    for variant in variants {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("groups.json");
        std::fs::write(&path, serde_json::to_string(&variant).unwrap()).unwrap();
        let mut edited = original.clone();
        edited["relationship_characterizations"]["group_catalog_file"] =
            path.to_str().unwrap().into();
        let file = PlanningConfigFile::parse(&toml::to_string(&edited).unwrap()).unwrap();
        assert!(file.planner(Path::new(".")).is_err());
    }
}
