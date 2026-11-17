use super::support::{planner, planner_with_drama};
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::output::WorldPlanningUpdate;
use nekos::config::Error as ConfigError;

#[test]
fn assessment_input_keeps_catalog_semantics_without_sampling_configuration() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    let p = planner_with_drama(true);
    let config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let tasks = p.recognition_tasks().unwrap();
    let persona = tasks
        .iter()
        .find(|t| t.task == nekos::components::planning::PlanningTask::Persona)
        .unwrap();
    let input: serde_json::Value = serde_json::from_str(&persona.request.input.text()).unwrap();
    let catalog = input["drama"]["catalog"].as_array().unwrap();
    let facets = config.drama_designer.as_ref().unwrap().facets();
    assert_eq!(catalog.len(), facets.len());
    for (entry, facet) in catalog.iter().zip(facets) {
        assert_eq!(entry["id"], facet.id);
        assert_eq!(entry["description"], facet.description);
        assert_eq!(entry["characters"], serde_json::json!(facet.characters));
        assert_eq!(entry["boundary"], serde_json::json!(facet.boundary));
        assert_eq!(entry["impact"], serde_json::json!(facet.impact));
        assert!(entry.get("profiles").is_none());
        assert!(entry.get("planner_interruptible").is_none());
    }
    for task in &tasks {
        let input = task.request.input.text();
        for field in [
            "last_trace",
            "opening_trace",
            "facet_history",
            "missed_facets",
        ] {
            assert!(!input.contains(field));
        }
    }
    assert!(planner().recognition_tasks().unwrap().is_empty());
}

#[test]
fn disabled_drama_keeps_endpoint_authorship_and_exact_wire_contract() {
    let mut p = planner();
    let request = p.background_task().unwrap().request;
    assert_eq!(request.schema["properties"].as_object().unwrap().len(), 4);
    assert!(request.schema["properties"].get("drama").is_none());
    let input: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
    let chars = serde_json::from_value(input["characters"].clone()).unwrap();
    let result = WorldPlanningUpdate {
        background: BackgroundUpdate {
            target_time: "2026-01-01T00:00:00Z".into(),
            foreground: chars,
            updates: vec![],
            visible: vec![],
        },
        drama: None,
        appearances: vec![],
    };
    let mut invalid = result.clone();
    invalid.background.foreground.clear();
    let before = p.state().clone();
    assert!(crate::typestate::accept_world(&mut p, invalid.clone()).is_err());
    assert_eq!(*p.state(), before);
    crate::typestate::accept_world(&mut p, result.clone()).unwrap();
    assert!(p.state().drama.is_none());
    assert!(crate::typestate::accept_world(&mut p, result.clone()).is_err());
    assert_eq!(p.world_inputs().unwrap().background(), &result.background);
}

#[test]
fn obsolete_configuration_versions_and_fields_are_rejected() {
    let source = std::fs::read_to_string("planning.toml").unwrap();
    let dir = tempfile::tempdir().unwrap();
    for version in [0, 1, 2, 3, 4, 5, 6, 7, 17] {
        let path = dir.path().join("planning.toml");
        std::fs::write(
            &path,
            source.replacen("version = 8", &format!("version = {version}"), 1),
        )
        .unwrap();
        let error = anyhow::Error::new(
            nekos::components::planning::config::file::load_planning_config(&path).unwrap_err(),
        );
        assert!(matches!(
            error.root_cause().downcast_ref::<ConfigError>(),
            Some(ConfigError::InvalidConfiguration(_))
        ));
    }
    let path = dir.path().join("planning.toml");
    std::fs::write(
        &path,
        source.replace(
            "probability_divisor = 12.0",
            "probability_divisor = 12.0\nmax_probability = 0.1",
        ),
    )
    .unwrap();
    assert!(nekos::components::planning::config::file::PlanningConfigFile::load(&path).is_err());
}

#[test]
fn parallel_schemas_omit_redundant_evidence_text() {
    let planner = planner_with_drama(true);
    let background = planner.background_task().unwrap().request;
    assert!(background.schema["properties"].get("drama").is_none());
    for task in planner.recognition_tasks().unwrap() {
        if task.task == nekos::components::planning::PlanningTask::Events {
            let mut output = serde_json::json!({"reviews":[],"facts":{"events":[],"event_updates":[],"hooks":[],"running_gag":null,"reactive_performed":null,"environment_performed":null},"block_new_reason":null});
            jsonschema::validate(&task.request.schema, &output).unwrap();
            output.as_object_mut().unwrap().remove("block_new_reason");
            assert!(jsonschema::validate(&task.request.schema, &output).is_err());
        }
        let properties = task.request.schema["properties"].as_object().unwrap();
        let required = task.request.schema["required"].as_array().unwrap();
        assert_eq!(required.len(), properties.len());
        assert!(
            properties
                .keys()
                .all(|key| required.contains(&serde_json::json!(key)))
        );
        assert!(
            task.request.schema["properties"]
                .get("background")
                .is_none()
        );
        for (ty, fields) in [
            ("Citation", vec!["quote"]),
            ("Appearance", vec!["quote"]),
            ("Evidence", vec!["observation"]),
            ("Review", vec!["reason", "established_interaction"]),
        ] {
            for field in fields {
                assert!(
                    task.request.schema["$defs"][ty]["properties"]
                        .get(field)
                        .is_none(),
                    "{ty}.{field}"
                );
            }
        }
        if task.task == nekos::components::planning::PlanningTask::Interaction {
            let valid = serde_json::json!({"activity_recheck":null,"activity_turns":[],"required_actors":[],"pending_requests":[]});
            jsonschema::validate(&task.request.schema, &valid).unwrap();
            let mut missing = valid;
            missing.as_object_mut().unwrap().remove("activity_recheck");
            assert!(jsonschema::validate(&task.request.schema, &missing).is_err());
            assert!(
                nekos::components::planning::RecognitionResult::decode(task.task, missing).is_err()
            );
            assert!(
                task.request.schema["$defs"]["Activity"]["properties"]
                    .get("matter")
                    .is_some()
            );
        }
    }
    let input: serde_json::Value = serde_json::from_str(&background.input.text()).unwrap();
    assert!(input["drama"].get("catalog").is_none());
}

#[test]
fn background_only_configuration_never_loads_drama_resources() {
    use nekos::components::planning::{WorldPlanningSession, config::file::PlanningConfigFile};
    use std::path::Path;
    let mut source: toml::Value =
        toml::from_str(&std::fs::read_to_string("planning.toml").unwrap()).unwrap();
    source["drama_designer"]["enabled"] = false.into();
    source["relationship_characterizations"]["enabled"] = false.into();
    source["planner"]["instructions_files"]["persona"] =
        toml::Value::Array(vec!["missing-persona.md".into()]);
    source["drama_designer"]["facet_catalog_file"] = "missing-drama-catalog.json".into();
    source["drama_designer"]["characterization_catalog_file"] =
        "missing-characterization-catalog.json".into();
    source["drama_designer"]["event_designer"]["comedy"]["instructions_files"] =
        toml::Value::Array(vec!["missing-opening.md".into()]);
    let file = PlanningConfigFile::parse(&toml::to_string(&source).unwrap()).unwrap();
    let (planning, drama) = file.resolve(Path::new(".")).unwrap();
    let planning = planning.unwrap();
    assert!(drama.is_none());
    let fixture = planner();
    let checked_planning =
        nekos::components::planning::config::CheckedPlanningConfig::new(planning.clone(), drama)
            .unwrap();
    let session = WorldPlanningSession::new(
        fixture.state().clone(),
        &checked_planning,
        fixture.context().clone(),
        "continue".into(),
        "root".into(),
    )
    .unwrap();
    assert!(session.background_task().is_ok());
    assert!(session.recognition_tasks().unwrap().is_empty());
    assert!(session.coupling_task().unwrap().is_none());
}

#[test]
fn enabled_drama_requires_planner_before_reading_its_resources() {
    use nekos::components::planning::config::file::PlanningConfigFile;
    let source = std::fs::read_to_string("planning.toml")
        .unwrap()
        .replace("prompts/drama-facets.json", "missing-drama-catalog.json");
    let file = PlanningConfigFile::parse(&source).unwrap();
    let error = file.drama(std::path::Path::new("."), None).unwrap_err();
    assert!(matches!(error, ConfigError::InvalidConfiguration(_)));
    assert!(error.to_string().contains("enabled drama requires planner"));
}

#[test]
fn checked_planning_prompts_render_the_session_player_character() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::config::CheckedPlanningConfig;
    use nekos::components::planning::{PlanningTask, WorldPlanningSession};

    let mut config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let mut planning = config.planner.take().unwrap();
    planning.instructions.insert(
        PlanningTask::Background,
        "Independent background instructions for {{PLAYER_CHARACTER}}".into(),
    );
    let settings = CheckedPlanningConfig::new(planning, None).unwrap();
    let fixture = planner();
    let session = WorldPlanningSession::new(
        fixture.state().clone(),
        &settings,
        fixture.context().clone(),
        "continue".into(),
        "root".into(),
    )
    .unwrap();
    assert_eq!(
        session.background_task().unwrap().request.instructions,
        format!(
            "Independent background instructions for {}",
            fixture.context().session.player_character
        )
    );
}
