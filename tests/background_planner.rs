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
    planner_with_history(enabled, vec![])
}
fn planner_with_history(
    enabled: bool,
    transcript: Vec<nekos::runtime_types::TranscriptTurn>,
) -> BackgroundPlanner {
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
        transcript,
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
        assert_eq!(entry["impact"], serde_json::json!(facet.impact));
        assert_eq!(entry["planner_interruptible"], facet.planner_interruptible);
        assert!(entry.get("profiles").is_none());
    }
    assert!(input["drama"].get("config").is_none());
    let state = input["drama"]["state"].as_object().unwrap();
    assert_eq!(state.len(), 5);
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
    for version in 5..16 {
        let path = dir.path().join("prompts.toml");
        std::fs::write(
            &path,
            source.replacen("version = 16", &format!("version = {version}"), 1),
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

#[test]
fn repeated_and_active_facet_citations_must_belong_to_the_committed_branch() {
    use nekos::runtime_types::{ArchivedTurn, TranscriptTurn};
    let transcript = (1..=3)
        .map(|turn| TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("turn-{turn}"),
                session_id: "session".into(),
                parent_turn_id: None,
                request_id: format!("r-{turn}"),
                turn_sequence: turn,
                user_input: String::new(),
                end_time: "2026-01-01T00:00:00Z".into(),
            },
            narrative: format!("巧克力：第{turn}次玩弄线球。"),
        })
        .collect();
    let mut planner = planner_with_history(true, transcript);
    let request = planner.request("instructions").unwrap();
    let input: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
    let characters = input["characters"].as_array().unwrap();
    let mut result:BackgroundOutput=serde_json::from_value(serde_json::json!({
        "background":{"target_time":"2026-01-01T00:00:00Z","foreground":characters,"updates":[],"visible":[]},
        "drama":{"metrics":{"actors":characters.iter().map(|a|serde_json::json!({"actor":a,
            "persona_facets":if a=="巧克力" {"mostly_repeating"} else {"mostly_changing"},

            "evidence":if a=="巧克力" {serde_json::json!([{"turn":1},{"turn":2}])} else {serde_json::json!([])}})).collect::<Vec<_>>()},
            "reviews":[],"eligibility":characters.iter().map(|a|serde_json::json!({"actor":a,"available":true,
                "exclusions":[],"active_facets":[]})).collect::<Vec<_>>(),
            "block_new_reason":null,"facts":{"events":[],"event_updates":[],"hooks":[]},"required_actors":[],"topology_turns":(1..=3).map(|turn|serde_json::json!({"turn":turn,"structures":[]})).collect::<Vec<_>>()},
        "appearances":(1..=3).map(|turn|serde_json::json!({"turn":turn,"facets":[]})).collect::<Vec<_>>()
    })).unwrap();
    let original = planner.state.clone();
    result
        .drama
        .as_mut()
        .unwrap()
        .metrics
        .as_mut()
        .unwrap()
        .actors[0]
        .evidence[0]
        .turn = 4;
    assert!(planner.accept(&result).is_err());
    assert_eq!(planner.state, original);
    result
        .drama
        .as_mut()
        .unwrap()
        .metrics
        .as_mut()
        .unwrap()
        .actors[0]
        .evidence[0]
        .turn = 1;
    result.drama.as_mut().unwrap().eligibility[0]
        .active_facets
        .push(nekos::drama::ActiveFacet {
            facet_id: "shared_play".into(),
            evidence: vec![nekos::drama_events::Citation {
                turn: 4,
                quote: "第2次玩弄线球".into(),
            }],
        });
    assert!(planner.accept(&result).is_err());
    assert_eq!(planner.state, original);
    result.drama.as_mut().unwrap().eligibility[0].active_facets[0].evidence[0].turn = 3;
    result.drama.as_mut().unwrap().eligibility[0].active_facets[0].evidence[0].quote =
        "第3次玩弄线球".into();
    planner.accept(&result).unwrap();
}

#[test]
fn v16_parallel_schemas_omit_redundant_evidence_text() {
    let planner = planner_with_drama(true);
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let (background, recognition) = planner
        .parallel_requests(&config.planner.unwrap().instructions)
        .unwrap();
    assert!(background.schema["properties"].get("drama").is_none());
    assert!(recognition.schema["properties"].get("background").is_none());
    for (ty, fields) in [
        ("Citation", vec!["quote"]),
        ("Appearance", vec!["quote"]),
        ("Evidence", vec!["observation"]),
        ("Review", vec!["reason", "established_interaction"]),
    ] {
        for field in fields {
            assert!(
                recognition.schema["$defs"][ty]["properties"]
                    .get(field)
                    .is_none(),
                "{ty}.{field}"
            );
        }
    }
    assert!(
        recognition.schema["$defs"]["Structure"]["properties"]
            .get("matter")
            .is_some()
    );
    let input: serde_json::Value = serde_json::from_str(&background.input.text()).unwrap();
    assert!(input["drama"].get("catalog").is_none());
}

#[test]
fn recognition_shares_prose_without_losing_task_scopes_or_old_unprocessed_turns() {
    use nekos::runtime_types::{ArchivedTurn, TranscriptTurn};
    let transcript = (1..=12)
        .map(|turn| TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("turn-{turn}"),
                session_id: "session".into(),
                parent_turn_id: None,
                request_id: format!("r-{turn}"),
                turn_sequence: turn,
                user_input: format!("用户输入-{turn}"),
                end_time: "2026-01-01T00:00:00Z".into(),
            },
            narrative: format!(
                "正文标记-{turn:02}。{}",
                "这是需要保持完整的已提交互动。".repeat(20)
            ),
        })
        .collect();
    let mut planner = planner_with_history(true, transcript);
    planner.state.drama.as_mut().unwrap().appearances_through = 11;
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let (_, recognition) = planner
        .parallel_requests(&config.planner.unwrap().instructions)
        .unwrap();
    let text = recognition.input.text();
    let input: serde_json::Value = serde_json::from_str(&text).unwrap();
    let prose = input["committed_turns"].as_array().unwrap();
    assert_eq!(prose.len(), 12); // topology backlog includes turns older than the 8-turn metric window
    for turn in 1..=12 {
        assert_eq!(text.matches(&format!("正文标记-{turn:02}。")).count(), 1);
        assert_eq!(
            prose[(turn - 1) as usize]["user_input"],
            format!("用户输入-{turn}")
        );
    }
    let scope = |field: &str| {
        input["drama"][field]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                assert_eq!(entry.as_object().unwrap().len(), 1);
                entry["turn"].as_u64().unwrap()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(scope("metric_window"), (5..=12).collect::<Vec<_>>());
    assert_eq!(scope("topology_turns"), (1..=12).collect::<Vec<_>>());
    assert_eq!(scope("appearance_turns"), vec![12]);

    planner.state.observed_through_turn_id = Some("turn-9".into());
    planner.state.background.foreground = vec!["巧克力".into()];
    planner.state.background.actors.insert(
        "枫".into(),
        nekos::background::BackgroundAction {
            actor: "枫".into(),
            location: "后台地点标记".into(),
            action: "后台动作标记".into(),
        },
    );
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let tasks = planner
        .recognition_requests(&config.planner.unwrap().instructions)
        .unwrap();
    for task in tasks {
        let text = task.input.text();
        let input: serde_json::Value = serde_json::from_str(&text).unwrap();
        let turns: Vec<_> = input["committed_turns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["turn"].as_u64().unwrap())
            .collect();
        match task.name.as_str() {
            "drama_persona" => {
                assert_eq!(turns, (5..=12).collect::<Vec<_>>());
                assert!(input.get("current_input").is_none());
            }
            "drama_interaction" => assert_eq!(turns, (1..=12).collect::<Vec<_>>()),
            "drama_events" => {
                assert_eq!(turns, vec![10, 11, 12]);
                assert_eq!(
                    input["drama"]["event_turns"],
                    serde_json::json!([{"turn":10},{"turn":11},{"turn":12}])
                );
                assert!(input["drama"].get("metric_window").is_none());
            }
            _ => unreachable!(),
        }
        assert_eq!(input["foreground"], serde_json::json!(["巧克力"]));
        assert!(!text.contains("后台动作标记"));
        assert!(!text.contains("后台地点标记"));
        assert!(input.get("scene").is_some()); // User-established scene facts remain constraints.
        assert!(input.get("contract").is_none());
    }
    // Events must not lose an old backlog merely because the metric window or
    // the other recognition boundaries have advanced further.
    planner.state.observed_through_turn_id = Some("turn-1".into());
    planner.state.drama.as_mut().unwrap().topology.through = 12;
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let tasks = planner
        .recognition_requests(&config.planner.unwrap().instructions)
        .unwrap();
    let events: serde_json::Value = serde_json::from_str(&tasks[2].input.text()).unwrap();
    assert_eq!(events["committed_turns"][0]["turn"], 2);
    assert_eq!(events["committed_turns"].as_array().unwrap().len(), 11);
    planner.state.observed_through_turn_id = Some("other-branch-turn".into());
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    assert!(
        planner
            .recognition_requests(&config.planner.unwrap().instructions)
            .is_err()
    );
}

#[test]
fn recognition_tasks_have_disjoint_contracts_and_scoped_context() {
    let planner = planner_with_drama(true);
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let tasks = planner
        .recognition_requests(&config.planner.unwrap().instructions)
        .unwrap();
    assert_eq!(tasks.len(), 3);
    let expected = [
        (
            "drama_persona",
            vec!["appearances", "eligibility", "metrics"],
        ),
        (
            "drama_interaction",
            vec!["required_actors", "topology_turns"],
        ),
        ("drama_events", vec!["block_new_reason", "facts", "reviews"]),
    ];
    for (request, (name, fields)) in tasks.iter().zip(expected) {
        assert_eq!(request.name, name);
        assert_eq!(
            request.schema["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            fields
        );
        let input: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
        assert_eq!(input["phase"], name);
        assert_eq!(
            input["drama"].get("catalog").is_some(),
            name == "drama_persona"
        );
        assert_eq!(
            input["drama"].get("state").is_some(),
            name != "drama_persona"
        );
        assert_eq!(
            request.instructions.contains("### 方向反馈"),
            name == "drama_events"
        );
        assert_eq!(
            request.instructions.contains("### 逐轮互动结构"),
            name == "drama_interaction"
        );
        assert_eq!(
            request.instructions.contains("### 逐人物侧面重复"),
            name == "drama_persona"
        );
        assert!(
            request.schema["$defs"]
                .get("InterventionAssessment")
                .is_none()
        );
    }
}

#[test]
fn recognition_filters_archives_without_deleting_history_or_designer_context() {
    use nekos::drama_events::{ActualEvent, EventStatus, Hook, HookCandidate, HookStatus};
    let mut planner = planner_with_drama(true);
    let creative = &mut planner.state.drama.as_mut().unwrap().creative;
    for (id, status) in [
        ("active", EventStatus::Active),
        ("waiting", EventStatus::Waiting),
        ("completed", EventStatus::Completed),
        ("interrupted", EventStatus::Interrupted),
    ] {
        creative.events.push(ActualEvent {
            id: id.into(),
            source_direction: None,
            actors: vec!["巧克力".into()],
            cause: "起因".into(),
            matter: "事项".into(),
            changes: vec![],
            unresolved: vec![],
            player_dependency: None,
            status,
            evidence: vec![],
        });
    }
    for (id, status) in [
        ("proposed", HookStatus::Proposed),
        ("established", HookStatus::Established),
        ("ready", HookStatus::Ready),
        ("recovered", HookStatus::Recovered),
        ("invalidated", HookStatus::Invalidated),
    ] {
        creative.hooks.push(Hook {
            id: id.into(),
            event_id: "completed".into(),
            proposal: HookCandidate {
                detail: "细节".into(),
                existing_evidence: None,
                future_direction: "方向".into(),
                earliest_time: None,
                required_conditions: vec!["条件".into()],
                invalidating_conditions: vec![],
            },
            status,
            evidence: vec![],
            ready_since: None,
            created_turn: 1,
            reason: "状态".into(),
        });
    }
    let before = planner.state.clone();
    let config = PromptConfig::load(std::path::Path::new("prompts.toml")).unwrap();
    let (_, recognition) = planner
        .parallel_requests(&config.planner.unwrap().instructions)
        .unwrap();
    let input: serde_json::Value = serde_json::from_str(&recognition.input.text()).unwrap();
    let creative = &input["drama"]["state"]["creative"];
    let ids = |field: &str| {
        creative[field]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("events"), vec!["active", "waiting"]);
    assert_eq!(ids("hooks"), vec!["proposed", "established", "ready"]);
    assert_eq!(planner.state, before);
    assert_eq!(
        planner
            .state
            .drama
            .as_ref()
            .unwrap()
            .creative
            .recent(8)
            .len(),
        4
    );
}
