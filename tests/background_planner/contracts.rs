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
    assert!(input["drama"].get("catalog").is_none());
    assert!(input.get("characters").is_none());
    assert!(input.get("player_character").is_none());
    let catalog_line = persona
        .request
        .instructions
        .split_once("## 侧面目录（catalog）\n")
        .expect("persona instructions embed static facet catalog")
        .1
        .lines()
        .next()
        .unwrap();
    let catalog: Vec<serde_json::Value> = serde_json::from_str(catalog_line).unwrap();
    let facets = config.drama_designer.as_ref().unwrap().facets();
    assert_eq!(catalog.len(), facets.len());
    for (entry, facet) in catalog.iter().zip(facets) {
        assert_eq!(entry["id"], facet.id);
        assert_eq!(entry["description"], facet.description);
        assert_eq!(entry["characters"], serde_json::json!(facet.characters));
        assert_eq!(entry["boundary"], serde_json::json!(facet.boundary));
        assert!(entry.get("impact").is_none());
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
    assert_eq!(request.schema["properties"].as_object().unwrap().len(), 5);
    assert!(request.schema["properties"].get("offscreen_exits").is_some());
    assert!(request.schema["properties"].get("drama").is_none());
    let input: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
    assert!(input.get("characters").is_none());
    assert!(input.get("contract").is_some());
    let chars_line = request
        .instructions
        .split_once("## 固定 NPC 名单（characters）\n")
        .expect("background instructions embed static characters")
        .1
        .lines()
        .next()
        .unwrap();
    let chars: Vec<String> = serde_json::from_str(chars_line).unwrap();
    let result = WorldPlanningUpdate {
        background: BackgroundUpdate {
            target_time: "2026-01-01T00:00:00Z".into(),
            foreground: chars,
            updates: vec![],
            visible: vec![],
            offscreen_exits: vec![],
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
fn public_background_boundary_rejects_silent_exit_and_accepts_split_exits() {
    use nekos::components::planning::Background;
    use nekos::components::planning::background::{
        BackgroundAction, OffscreenExit, OffscreenExitReason, Perceptible,
    };
    let mut p = planner();
    let chars = p.state().background.foreground.clone();
    assert!(chars.is_empty());
    let all: Vec<String> = {
        let req = p.background_task().unwrap().request;
        let line = req
            .instructions
            .split_once("## 固定 NPC 名单（characters）\n")
            .unwrap()
            .1
            .lines()
            .next()
            .unwrap();
        serde_json::from_str(line).unwrap()
    };
    let exiting = all[0].clone();
    let remaining: Vec<String> = all[1..].to_vec();
    super::support::edit_initial_state(&mut p, |s| {
        s.background.foreground = all.clone();
    });

    let base_exit = || BackgroundUpdate {
        target_time: "2026-01-01T00:00:00Z".into(),
        foreground: remaining.clone(),
        updates: vec![BackgroundAction {
            actor: exiting.clone(),
            location: "后场走道".into(),
            action: "打电话订披萨".into(),
        }],
        visible: vec![],
        offscreen_exits: vec![],
    };

    let err = p
        .check_background(Background::new(base_exit()))
        .err()
        .expect("silent foreground -> background exit must fail")
        .to_string();
    assert!(err.contains("without an exit record"));
    assert!(err.contains(&exiting));

    let mut via_visible = base_exit();
    via_visible.visible.push(Perceptible {
        actor: exiting.clone(),
        observation: "起身走向后场走道打电话".into(),
        perception_basis: "前厅柜台旁可直接看见她转身离开".into(),
    });
    p.check_background(Background::new(via_visible)).unwrap();

    let mut via_offscreen = base_exit();
    via_offscreen.offscreen_exits.push(OffscreenExit {
        actor: exiting.clone(),
        reason: OffscreenExitReason::LeftInPriorTurn,
        basis: "上一轮已提交正文写明她推门离开".into(),
    });
    p.check_background(Background::new(via_offscreen)).unwrap();
}

#[test]
fn background_task_projects_offscreen_timing_and_stint_trajectory() {
    use nekos::components::planning::background::{BackgroundUpdateRecord, OffscreenActorState};
    let mut p = planner();
    super::support::edit_initial_state(&mut p, |s| {
        s.background.actors.insert(
            "巧克力".into(),
            OffscreenActorState::new("一楼厨房", "准备茶点", "2026-01-01T00:00:00Z"),
        );
        s.background.actors.insert(
            "香草".into(),
            OffscreenActorState {
                location: "二楼走廊".into(),
                action: "抱着毛毯走向客厅".into(),
                offscreen_since: "2025-12-31T23:40:00Z".into(),
                updated_at: "2025-12-31T23:55:00Z".into(),
                prior_updates: vec![BackgroundUpdateRecord {
                    at: "2025-12-31T23:40:00Z".into(),
                    location: "二楼卧室".into(),
                    action: "叠好换洗衣物".into(),
                }],
            },
        );
    });
    let req = p.background_task().unwrap().request;
    let input: serde_json::Value = serde_json::from_str(&req.input.text()).unwrap();
    let ch = &input["background"]["actors"]["巧克力"];
    assert_eq!(ch["offscreen_since"], "2026-01-01T00:00:00Z");
    assert_eq!(ch["updated_at"], "2026-01-01T00:00:00Z");
    assert!(ch.get("prior_updates").is_none());

    let va = &input["background"]["actors"]["香草"];
    assert_eq!(va["offscreen_since"], "2025-12-31T23:40:00Z");
    assert_eq!(va["updated_at"], "2025-12-31T23:55:00Z");
    assert_eq!(
        va["prior_updates"],
        serde_json::json!([{
            "at": "2025-12-31T23:40:00Z",
            "location": "二楼卧室",
            "action": "叠好换洗衣物"
        }])
    );
    // Wire output schema stays invariant (`updates` items still only carry actor/location/action).
    let props = req.schema["$defs"]["BackgroundAction"]["properties"]
        .as_object()
        .unwrap();
    let keys: std::collections::BTreeSet<&str> = props.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        std::collections::BTreeSet::from(["actor", "location", "action"])
    );
}

#[test]
fn obsolete_configuration_versions_and_fields_are_rejected() {
    let source = std::fs::read_to_string("planning.toml").unwrap();
    let dir = tempfile::tempdir().unwrap();
    for version in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18] {
        let path = dir.path().join("planning.toml");
        std::fs::write(
            &path,
            source.replacen("version = 17", &format!("version = {version}"), 1),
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
            let output = serde_json::json!({"reviews":[],"facts":{"hooks":[],"running_gag":null,"reactive_performed":null,"environment_performed":null,"wish_performed":null}});
            jsonschema::validate(&task.request.schema, &output).unwrap();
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
            let valid = serde_json::json!({"activity_turns":[],"pending_requests":[]});
            jsonschema::validate(&task.request.schema, &valid).unwrap();
            let mut missing = valid;
            missing.as_object_mut().unwrap().remove("activity_turns");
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
    assert!(input.get("protocol").is_none());
    assert!(input.get("phase").is_none());
    assert!(input.get("characters").is_none());
    assert!(input.get("player_character").is_none());
    assert!(input.get("scene").is_none());
    assert!(input.get("committed_turns").is_none());
    assert!(input["background"].get("actual_events").is_none());
    assert!(input["background"].get("paused_events").is_none());
    assert!(input.get("drama").is_none());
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
    let checked_planning = file.resolve(Path::new(".")).unwrap().unwrap();
    assert!(checked_planning.drama().is_none());
    let fixture = planner();
    let session = WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(fixture.state().clone())
            .check()
            .unwrap(),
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
    use nekos::components::planning::config::CheckedPlanningConfig;
    use nekos::components::planning::{PlanningTask, WorldPlanningSession};
    let runtime_fixture = crate::common::RuntimeFixture::new();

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
        nekos::components::planning::state::StoredPlanningState::new(fixture.state().clone())
            .check()
            .unwrap(),
        &settings,
        fixture.context().clone(),
        "continue".into(),
        "root".into(),
    )
    .unwrap();
    let expected_characters = serde_json::to_string(&settings.planner().characters).unwrap();
    assert_eq!(
        session.background_task().unwrap().request.instructions,
        format!(
            "Independent background instructions for {}\n\n## 固定 NPC 名单（characters）\n{expected_characters}",
            fixture.context().session.player_character
        )
    );
}

#[test]
fn background_task_binds_configured_history_policy_and_prefix_scope() {
    use nekos::components::context::{HistoryPolicy, PrefixScope, SnapshotIsolation, TranscriptTurn};
    use nekos::components::planning::WorldPlanningSession;
    use nekos::components::planning::config::{BackgroundContextConfig, CheckedPlanningConfig};
    use nekos_contracts::persistence::ArchivedTurn;
    use nekos_inference::{CompactionPolicy, ContextKind};

    let runtime_fixture = crate::common::RuntimeFixture::new();
    let config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let transcript: Vec<_> = (1..=3)
        .map(|turn| TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("t-{turn}"),
                session_id: "session".into(),
                parent_turn_id: (turn > 1).then(|| format!("t-{}", turn - 1)),
                request_id: format!("r-{turn}"),
                turn_sequence: turn,
                user_input: format!("u{turn}"),
                end_time: format!("2026-01-01T00:0{turn}:00Z"),
            },
            narrative: format!("turn-{turn} narrative"),
        })
        .collect();

    // 1. Default full history + shared prefix_scope ("background_full")
    let planner = super::support::planner_with_history(true, transcript.clone());
    let mut task = planner.background_task().unwrap();
    assert!(task.committed_turns.is_empty());
    task.bind(planner.context(), "att", "req").unwrap();
    let logical = task.request.logical_context.as_ref().unwrap();
    assert_eq!(
        logical.kind,
        ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );
    assert_eq!(
        logical.prefix_scope,
        PrefixScope::Shared("background_full".into())
    );
    assert_eq!(logical.compaction, CompactionPolicy::full());
    assert_eq!(logical.history.len(), 3);

    // 2. Compact policy + prefix_scope = Private
    let mut planning = config.planner.clone().unwrap();
    planning.background = BackgroundContextConfig {
        history: HistoryPolicy::compact(20_000, 1).unwrap(),
        prefix_scope: PrefixScope::Private,
        contract: planning.background.contract.clone(),
    };
    let checked = CheckedPlanningConfig::new(planning, config.drama_designer.clone()).unwrap();
    let session = WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(planner.state().clone())
            .check()
            .unwrap(),
        &checked,
        planner.context().clone(),
        "continue".into(),
        "root".into(),
    )
    .unwrap();
    let mut recent = session.background_task().unwrap();
    assert!(recent.committed_turns.is_empty());
    recent.bind(session.context(), "att2", "req2").unwrap();
    let recent_logical = recent.request.logical_context.as_ref().unwrap();
    assert_eq!(
        recent_logical.kind,
        ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );
    assert_eq!(recent_logical.prefix_scope, PrefixScope::Private);
    assert_eq!(
        recent_logical.compaction,
        CompactionPolicy::compact(20_000, 1).unwrap()
    );
    assert_eq!(recent_logical.history.len(), 3);
    recent.committed_turns = vec![99];
    assert!(recent.bind(session.context(), "att2", "req2").is_err());
}

#[test]
fn static_catalogs_and_constants_live_in_instructions_and_only_scene_is_fixed() {
    use nekos::components::planning::WorldPlanningSession;
    use nekos::components::planning::config::CheckedPlanningConfig;
    use nekos::components::planning::drama::events::{CharacterWish, WishStatus};
    use nekos::components::planning::state::PlanningState;

    let runtime_fixture = crate::common::RuntimeFixture::new();
    let config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let planner = config.planner.unwrap();
    let mut drama = config.drama_designer.unwrap().into_unchecked();
    drama.intervention_mut().activity_coupling.enabled = true;
    drama.intervention_mut().activity_coupling.instructions =
        std::fs::read_to_string("prompts/planning/activity-coupling.md").unwrap();
    let drama = drama.check(&planner.characters).unwrap();
    let checked = CheckedPlanningConfig::new(planner, Some(drama)).unwrap();
    let mut state = PlanningState::default();
    state.background.foreground = vec!["红豆".into(), "椰子".into()];
    state.drama.as_mut().unwrap().creative.wishes.push(CharacterWish {
        id: "wish-1".into(),
        owner: "红豆".into(),
        facet_id: "azuki_1".into(),
        preferred_partner: Some("椰子".into()),
        wish: "一起试喝新茶".into(),
        origin_turn: 1,
        status: WishStatus::Dormant,
        surfaced_turn: None,
        unperformed_attempts: 0,
        closed_reason: None,
    });
    let mut context = super::support::context_with_turns(1);
    context.scene_context = "La Soleil 客厅午后".into();
    let session = WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(state)
            .check()
            .unwrap(),
        &checked,
        context,
        "继续聊天".into(),
        "seed".into(),
    )
    .unwrap();

    let mut requests = session.recognition_tasks().unwrap();
    requests.push(session.input_constraints_task().unwrap().unwrap());
    requests.push(session.coupling_task().unwrap().unwrap());
    requests.push(session.turn_tone_task().unwrap().unwrap());
    requests.push(session.environment_gate_task().unwrap().unwrap());
    requests.push(session.wish_gate_task().unwrap().unwrap());
    requests.push(session.wish_generation_plan().unwrap().unwrap().request);
    let setups = session.setup_generation_plan().unwrap().unwrap();
    assert!(
        setups.request.request.instructions.contains(&format!(
            "## 候选数量上限（candidate_count）\n{}",
            checked.drama().unwrap().event_designer().setups.candidate_count
        ))
    );
    requests.push(setups.request);
    let mut char_req = session.characterization_task().unwrap().unwrap();
    char_req.bind(session.context(), "att", "req").unwrap();
    let char_logical = char_req.request.logical_context.as_ref().unwrap();
    assert_eq!(char_logical.fixed.len(), 1);
    let fixed_text = char_logical.fixed[0].parts[0]["text"].as_str().unwrap();
    assert!(fixed_text.contains("## 场景前情\n\nLa Soleil 客厅午后"));
    assert!(fixed_text.contains("## 已提交对话记录"));
    assert!(!fixed_text.contains("\"scene\""));
    assert!(!fixed_text.contains("characterization_candidates"));
    assert!(
        char_logical
            .input
            .text()
            .contains("characterization_candidates")
    );
    requests.push(char_req);

    for mut task in requests {
        let label = task.task.label();
        assert!(
            !task.request.instructions.contains("{{PLAYER_CHARACTER}}"),
            "{label} left unrendered {{{{PLAYER_CHARACTER}}}} placeholder"
        );
        let input: serde_json::Value = serde_json::from_str(&task.request.input.text()).unwrap();
        assert!(input.get("player_character").is_none(), "{label}");
        assert!(input.get("characters").is_none(), "{label}");
        assert!(input.get("candidate_count").is_none(), "{label}");
        assert!(input.get("scene").is_none(), "{label}");
        assert!(input.get("committed_turns").is_none(), "{label}");
        if let Some(drama) = input.get("drama") {
            assert!(drama.get("catalog").is_none(), "{label}");
            assert!(drama.get("relationship_groups").is_none(), "{label}");
        }
        if task.task == nekos::components::planning::PlanningTask::Coupling
            || task.task == nekos::components::planning::PlanningTask::InputConstraints
        {
            assert!(
                task.request
                    .instructions
                    .contains(&session.context().session.player_character),
                "{label} must render session player_character into instructions"
            );
        }
        if task.task == nekos::components::planning::PlanningTask::Relationships {
            assert!(
                task.request
                    .instructions
                    .contains("## 有向关系动机组（relationship_groups）\n")
            );
        }
        if task.request.logical_context.is_none() {
            task.bind(session.context(), "att", "req").unwrap();
        }
        let logical = task.request.logical_context.as_ref().unwrap();
        assert_eq!(
            logical.fixed.len(),
            1,
            "{label} should fix player + scene + history header"
        );
        let fixed_text = logical.fixed[0].parts[0]["text"].as_str().unwrap();
        assert!(fixed_text.contains("## 场景前情\n\nLa Soleil 客厅午后"), "{label}");
        assert_eq!(logical.history.len(), 1, "{label}");
        assert_eq!(logical.history[0].id, "t1", "{label}");
        assert!(
            logical.history[0].messages[0].parts[0]["text"]
                .as_str()
                .unwrap()
                .contains("### Turn 1 | 时间："),
            "{label}"
        );
    }
}
