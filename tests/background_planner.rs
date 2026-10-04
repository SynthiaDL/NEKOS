use nekos::{
    background::{BackgroundOutput, BackgroundUpdate},
    background_planner::BackgroundPlanner,
    prompt_config::PromptConfig,
    runtime_types::{ContextDraft, Session},
    world::WorldState,
};
fn planner() -> BackgroundPlanner {
    planner_with_drama(false)
}
fn planner_with_drama(enabled: bool) -> BackgroundPlanner {
    let mut p = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    p.drama_designer.as_mut().unwrap().enabled = enabled;
    let context = ContextDraft {
        session: Session {
            id: "session".into(),
            player_character: "嘉祥".into(),
            last_turn_id: None,
            context_revision: 0,
            scene_id: None,
            parent_session_id: None,
            parent_session_last_turn_id: None,
        },
        current_time: "2026-01-01T00:00:00Z".into(),
        scene_context: String::new(),
        character_canon: String::new(),
        transcript: vec![],
    };
    BackgroundPlanner::new(
        WorldState::default(),
        p.planner.unwrap().characters,
        p.drama_designer.unwrap(),
        context,
        String::new(),
        "seed".into(),
    )
    .unwrap()
}
#[test]
fn assessment_input_keeps_catalog_semantics_without_sampling_configuration() {
    let p = planner_with_drama(true);
    let request = p.request("instructions").unwrap();
    let input: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
    let config = PromptConfig::load(std::path::Path::new("prompts.toml"))
        .unwrap()
        .drama_designer
        .unwrap();
    let catalog = input["drama"]["catalog"].as_array().unwrap();
    assert_eq!(catalog.len(), config.facets.len());
    for (entry, facet) in catalog.iter().zip(&config.facets) {
        assert_eq!(entry["id"], facet.id);
        assert_eq!(entry["description"], facet.description);
        assert_eq!(entry["characters"], serde_json::json!(facet.characters));
        assert_eq!(entry["boundary"], serde_json::json!(facet.boundary));
        assert!(entry.get("profiles").is_none());
    }
    assert!(input["drama"].get("config").is_none());
    let state = input["drama"]["state"].as_object().unwrap();
    assert_eq!(state.len(), 3);
    assert!(state.contains_key("main"));
    assert!(state.contains_key("parallel"));
    assert!(state.contains_key("creative"));
    for field in [
        "pressure",
        "last_trace",
        "history",
        "facet_history",
        "missed_facets",
        "appearances",
    ] {
        assert!(!state.contains_key(field));
    }
    assert_eq!(input["drama"]["metrics_ready"].as_bool(), Some(false));
    let disabled = planner().request("instructions").unwrap();
    let disabled: serde_json::Value = serde_json::from_str(&disabled.input.text()).unwrap();
    assert_eq!(disabled["drama"]["catalog"], serde_json::json!([]));
    assert!(disabled["drama"]["state"].is_null());
}
#[test]
fn disabled_drama_keeps_endpoint_authorship_and_exact_wire_contract() {
    let mut p = planner();
    let request = p.request("instructions").unwrap();
    assert_eq!(request.schema["properties"].as_object().unwrap().len(), 3);
    assert_eq!(request.schema["properties"]["drama"]["type"], "null");
    let input: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
    let chars = serde_json::from_value(input["characters"].clone()).unwrap();
    let result = BackgroundOutput {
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
    let before = p.state.clone();
    assert!(p.accept(&invalid).is_err());
    assert_eq!(p.state, before);
    p.accept(&result).unwrap();
    assert!(p.state.drama.is_none());
    assert!(p.accept(&result).is_err());
    assert!(!p.writer_input().unwrap().contains("background_pipeline"));
}
#[test]
fn obsolete_configuration_versions_and_fields_are_rejected() {
    let source = std::fs::read_to_string("prompts.toml").unwrap();
    let dir = tempfile::tempdir().unwrap();
    for version in 5..11 {
        let path = dir.path().join("prompts.toml");
        std::fs::write(
            &path,
            source.replacen("version = 11", &format!("version = {version}"), 1),
        )
        .unwrap();
        assert!(matches!(
            PromptConfig::load(&path),
            Err(nekos::Error::InvalidPromptConfig(_))
        ));
    }
    let path = dir.path().join("prompts.toml");
    std::fs::write(
        &path,
        source.replace(
            "probability_divisor = 12.0",
            "probability_divisor = 12.0\nmax_probability = 0.1",
        ),
    )
    .unwrap();
    assert!(PromptConfig::load(&path).is_err());
}
