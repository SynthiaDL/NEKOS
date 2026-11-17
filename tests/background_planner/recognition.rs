use super::support::{planner_with_drama, planner_with_history};
use nekos::components::planning::PlanningTask;
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::{Background, Recognition};
use strum::VariantArray;

#[test]
// Shared fixture verifies each task scope and observation boundary.
fn recognition_shares_prose_without_losing_task_scopes_or_old_unprocessed_turns() {
    use nekos::components::context::TranscriptTurn;
    use nekos::contracts::persistence::ArchivedTurn;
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
    super::support::edit_initial_state(&mut planner, |initial| {
        initial.drama.as_mut().unwrap().appearances_through_turn = 11;
        initial.observed_through_turn_id = Some("turn-9".into());
        initial.background.foreground = vec!["巧克力".into()];
        initial.background.actors.insert(
            "枫".into(),
            nekos::components::planning::background::BackgroundAction {
                actor: "枫".into(),
                location: "后台地点标记".into(),
                action: "后台动作标记".into(),
            },
        );
    });
    let tasks = planner.recognition_tasks().unwrap();
    for task in tasks {
        let text = task.request.input.text();
        let input: serde_json::Value = serde_json::from_str(&text).unwrap();
        let turns: Vec<_> = input["committed_turns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["turn"].as_u64().unwrap())
            .collect();
        for turn in &turns {
            assert_eq!(text.matches(&format!("正文标记-{turn:02}。")).count(), 1);
        }
        match task.task {
            PlanningTask::Persona => {
                assert_eq!(turns, (5..=12).collect::<Vec<_>>());
                assert!(input.get("current_input").is_none());
            }
            PlanningTask::Interaction => assert_eq!(turns, (1..=12).collect::<Vec<_>>()),
            PlanningTask::Events => {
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
    super::support::edit_initial_state(&mut planner, |initial| {
        initial.observed_through_turn_id = Some("turn-1".into());
        initial
            .drama
            .as_mut()
            .unwrap()
            .activities
            .recognized_through_turn = 12;
    });
    let tasks = planner.recognition_tasks().unwrap();
    let events: serde_json::Value = serde_json::from_str(
        &tasks
            .iter()
            .find(|task| task.task == PlanningTask::Events)
            .unwrap()
            .request
            .input
            .text(),
    )
    .unwrap();
    assert_eq!(events["committed_turns"][0]["turn"], 2);
    assert_eq!(events["committed_turns"].as_array().unwrap().len(), 11);
    super::support::edit_initial_state(&mut planner, |initial| {
        initial.observed_through_turn_id = Some("other-branch-turn".into());
    });
    assert!(planner.recognition_tasks().is_err());
}

#[test]
fn recognition_tasks_have_disjoint_contracts_and_scoped_context() {
    let planner = planner_with_drama(true);
    let tasks = planner.recognition_tasks().unwrap();
    assert_eq!(tasks.len(), 3);
    let expected = [
        (PlanningTask::Persona, vec!["appearances", "eligibility"]),
        (
            PlanningTask::Interaction,
            vec![
                "activity_recheck",
                "activity_turns",
                "pending_requests",
                "required_actors",
            ],
        ),
        (
            PlanningTask::Events,
            vec!["block_new_reason", "facts", "reviews"],
        ),
    ];
    for (request, (kind, fields)) in tasks.iter().zip(expected) {
        assert_eq!(request.task, kind);
        assert_eq!(request.request.name, kind.label());
        assert_eq!(
            request.request.schema["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            fields
        );
        let input: serde_json::Value = serde_json::from_str(&request.request.input.text()).unwrap();
        assert_eq!(input["phase"], kind.label());
        assert_eq!(
            input["drama"].get("catalog").is_some(),
            kind == PlanningTask::Persona
        );
        assert_eq!(
            input["drama"].get("state").is_some(),
            kind != PlanningTask::Persona
        );
        assert_eq!(
            request.request.instructions.contains("### 方向反馈"),
            kind == PlanningTask::Events
        );
        assert_eq!(
            request.request.instructions.contains("### 逐轮活动"),
            kind == PlanningTask::Interaction
        );
        assert!(!request.request.instructions.contains("### 逐人物侧面重复"));
        assert!(
            request.request.schema["$defs"]
                .get("InterventionAssessment")
                .is_none()
        );
    }
}

#[test]
fn recognition_filters_archives_without_deleting_history_or_designer_context() {
    use nekos::components::planning::drama::events::ActualEvent;
    use nekos::components::planning::drama::events::EventStatus;
    use nekos::components::planning::drama::events::Hook;
    use nekos::components::planning::drama::events::HookCandidate;
    use nekos::components::planning::drama::events::HookStatus;
    let mut planner = planner_with_drama(true);
    super::support::edit_initial_state(&mut planner, |initial| {
        let creative = &mut initial.drama.as_mut().unwrap().creative;
        for &status in EventStatus::VARIANTS {
            let id = serde_json::to_value(status)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned();
            creative.events.push(ActualEvent {
                id,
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
        for &status in HookStatus::VARIANTS {
            let id = serde_json::to_value(status)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned();
            creative.hooks.push(Hook {
                id,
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
    });
    let before = planner.state().clone();
    let tasks = planner.recognition_tasks().unwrap();
    let recognition = tasks
        .iter()
        .find(|t| t.task == PlanningTask::Events)
        .unwrap();
    let input: serde_json::Value = serde_json::from_str(&recognition.request.input.text()).unwrap();
    let creative = &input["drama"]["state"]["creative"];
    let ids = |field: &str| {
        creative[field]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("events"), vec!["active", "paused", "waiting"]);
    assert_eq!(ids("hooks"), vec!["proposed", "established", "ready"]);
    assert_eq!(*planner.state(), before);
    assert_eq!(
        planner
            .state()
            .drama
            .as_ref()
            .unwrap()
            .creative
            .recent(8)
            .len(),
        6
    );
}

#[test]
fn typed_recognition_assembly_is_order_independent_and_rejects_partial_or_duplicate_batches() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::{PlanningTask, RecognitionResult};
    use serde_json::json;
    let config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let characters = config.planner.unwrap().characters;
    let background = BackgroundUpdate {
        target_time: "2026-01-01T00:00:00Z".into(),
        foreground: characters.clone(),
        updates: vec![],
        visible: vec![],
    };
    let persona = json!({"appearances":[],"eligibility":characters.iter().map(|actor| json!({"actor":actor,"available":false,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>()});
    let interaction = json!({"activity_recheck":null,"activity_turns":[],"required_actors":[],"pending_requests":[]});
    let events = json!({"reviews":[],"facts":{"events":[],"event_updates":[],"hooks":[]},"block_new_reason":"no new direction"});
    let parts = vec![
        RecognitionResult::decode(PlanningTask::Persona, persona.clone()).unwrap(),
        RecognitionResult::decode(PlanningTask::Interaction, interaction).unwrap(),
        RecognitionResult::decode(PlanningTask::Events, events.clone()).unwrap(),
    ];
    let mut expected = planner_with_drama(true);
    crate::typestate::accept_world(
        &mut expected,
        serde_json::from_value(json!({"background":background,"appearances":[],"drama":{
            "eligibility":persona["eligibility"],
            "activity_turns":[],"required_actors":[],"pending_requests":[],
            "reviews":[],"facts":events["facts"],"block_new_reason":events["block_new_reason"]
        }}))
        .unwrap(),
    )
    .unwrap();
    let mut actual = planner_with_drama(true);
    let mut reversed = parts.clone();
    reversed.reverse();
    let checked_background = actual
        .check_background(Background::new(background.clone()))
        .unwrap();
    let checked = reversed
        .into_iter()
        .map(|r| {
            actual
                .check_recognition(Recognition::new(r), &checked_background)
                .unwrap()
        })
        .collect();
    actual
        .prepare_recognitions(checked_background, checked)
        .unwrap()
        .apply(&mut actual)
        .unwrap();
    assert_eq!(
        serde_json::to_value(actual.state()).unwrap(),
        serde_json::to_value(expected.state()).unwrap()
    );
    for invalid in [
        vec![parts[0].clone(), parts[1].clone()],
        vec![
            parts[0].clone(),
            parts[0].clone(),
            parts[1].clone(),
            parts[2].clone(),
        ],
    ] {
        let rejected = planner_with_drama(true);
        let before = serde_json::to_value(rejected.state()).unwrap();
        let checked_background = rejected
            .check_background(Background::new(background.clone()))
            .unwrap();
        let checked = invalid
            .into_iter()
            .map(|r| {
                rejected
                    .check_recognition(Recognition::new(r), &checked_background)
                    .unwrap()
            })
            .collect();
        assert!(
            rejected
                .prepare_recognitions(checked_background, checked)
                .is_err()
        );
        assert_eq!(serde_json::to_value(rejected.state()).unwrap(), before);
    }
    assert!(RecognitionResult::decode(PlanningTask::Events, persona).is_err());
}

#[test]
fn individual_recognition_checks_contracts_without_drawing_or_advancing_state() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::RecognitionResult;
    let fixture = planner_with_drama(true);
    let mut config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    // This test isolates ordinary recognition and its pressure failure path.
    config.planner.as_mut().unwrap().relationships.enabled = false;
    let characters = config.planner.as_ref().unwrap().characters.clone();
    crate::typestate::edit_drama(&mut config, |drama| {
        drama.characterizations_mut().enabled = false;
        *drama.enabled_mut() = true;
        *drama.turn_pressure_mut() = f64::MAX;
    });
    let mut world = fixture.state().clone();
    world.drama.as_mut().unwrap().pressure = f64::MAX;
    // Advancing this boundary would overflow casting pressure. Single-result validation
    // must still succeed, so cloning and running the complete transition cannot pass.
    let checked_planning = nekos::components::planning::config::CheckedPlanningConfig::new(
        config.planner.as_ref().unwrap().clone(),
        config.drama_designer,
    )
    .unwrap();
    let planner = nekos::components::planning::WorldPlanningSession::new(
        world,
        &checked_planning,
        fixture.context().clone(),
        String::new(),
        "seed".into(),
    )
    .unwrap();
    let background = BackgroundUpdate {
        target_time: "2026-01-01T00:00:00Z".into(),
        foreground: characters.clone(),
        updates: vec![],
        visible: vec![],
    };
    let background = planner
        .check_background(Background::new(background))
        .unwrap();
    let before = planner.state().clone();
    let persona = RecognitionResult::decode(PlanningTask::Persona, serde_json::json!({
        "appearances": [], "eligibility": characters.iter().map(|actor| serde_json::json!({"actor":actor,"available":true,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>()
    })).unwrap();
    planner
        .check_recognition(Recognition::new(persona.clone()), &background)
        .unwrap();
    assert_eq!(planner.state(), &before);
    assert!(planner.state().drama.as_ref().unwrap().last_trace.is_none());
    let invalid = RecognitionResult::decode(PlanningTask::Interaction, serde_json::json!({
        "activity_recheck":null,"activity_turns":[],"required_actors":[{"actor":"嘉祥","reason":"player must not be allocated"}],"pending_requests":[]
    })).unwrap();
    assert!(
        planner
            .check_recognition(Recognition::new(invalid), &background)
            .is_err()
    );
    assert_eq!(planner.state(), &before);
    let interaction = RecognitionResult::decode(
        PlanningTask::Interaction,
        serde_json::json!({"activity_recheck":null,"activity_turns":[],"required_actors":[],"pending_requests":[]}),
    )
    .unwrap();
    let events = RecognitionResult::decode(PlanningTask::Events, serde_json::json!({"reviews":[],"facts":{"events":[],"event_updates":[],"hooks":[],"running_gag":null,"reactive_performed":null,"environment_performed":null},"block_new_reason":null})).unwrap();
    let validated = [&persona, &interaction, &events]
        .into_iter()
        .map(|result| {
            planner
                .check_recognition(Recognition::new(result.clone()), &background)
                .unwrap()
        })
        .collect();
    let error = planner
        .prepare_recognitions(background, validated)
        .err()
        .unwrap();
    assert!(error.to_string().contains("pressure overflow"));
    assert_eq!(planner.state(), &before);
}

#[test]
fn checked_results_are_bound_to_the_planner_snapshot_and_background() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::RecognitionResult;
    let planner = planner_with_drama(true);
    let other = planner_with_drama(true);
    let background = BackgroundUpdate {
        target_time: "2026-01-01T00:00:00Z".into(),
        foreground: crate::common::load_config(
            std::path::Path::new("runtime.toml"),
            &runtime_fixture,
        )
        .unwrap()
        .planner
        .unwrap()
        .characters,
        updates: vec![],
        visible: vec![],
    };
    let first = planner
        .check_background(Background::new(background.clone()))
        .unwrap();
    let second = planner
        .check_background(Background::new(background))
        .unwrap();
    let interaction = || {
        Recognition::new(
            RecognitionResult::decode(
                PlanningTask::Interaction,
                serde_json::json!({"activity_recheck":null,"activity_turns":[],"required_actors":[],"pending_requests":[]}),
            )
            .unwrap(),
        )
    };
    let before = planner.state().clone();
    assert!(other.check_recognition(interaction(), &first).is_err());
    let checked = planner.check_recognition(interaction(), &first).unwrap();
    let error = planner
        .prepare_recognitions(second, vec![checked])
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains("different planning boundary or background")
    );
    assert_eq!(planner.state(), &before);
}

#[test]
fn prepared_world_cannot_be_applied_to_another_or_advanced_boundary() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::{WorldUpdate, output::WorldPlanningUpdate};
    let mut planner = planner_with_drama(false);
    let mut other = planner_with_drama(false);
    let update = || {
        WorldUpdate::new(WorldPlanningUpdate {
            background: BackgroundUpdate {
                target_time: "2026-01-01T00:00:00Z".into(),
                foreground: crate::common::load_config(
                    std::path::Path::new("runtime.toml"),
                    &runtime_fixture,
                )
                .unwrap()
                .planner
                .unwrap()
                .characters,
                updates: vec![],
                visible: vec![],
            },
            drama: None,
            appearances: vec![],
        })
    };
    let foreign = update().prepare(&planner).unwrap();
    let other_before = other.state().clone();
    assert!(foreign.apply(&mut other).is_err());
    assert_eq!(other.state(), &other_before);
    let accepted = update().prepare(&planner).unwrap();
    let stale = update().prepare(&planner).unwrap();
    accepted.apply(&mut planner).unwrap();
    let after = planner.state().clone();
    assert!(stale.apply(&mut planner).is_err());
    assert_eq!(planner.state(), &after);
}

#[test]
// One split-path fixture checks migration input, rejection and atomic application.
fn migration_recheck_is_explicit_atomic_and_feeds_new_activity_continuations() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::context::TranscriptTurn;
    use nekos::components::planning::RecognitionResult;
    use nekos::contracts::persistence::ArchivedTurn;
    use serde_json::json;
    let history = (1..=12)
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
            narrative: format!("已提交证据-{turn}"),
        })
        .collect();
    let mut planner = planner_with_history(true, history);
    let config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let cast = config.planner.unwrap().characters;
    let activity = json!({"matter":"实际牵手","participants":["巧克力","嘉祥"],"shortest":"few_minutes","longest":"quarter_hour","duration_basis":"common_sense","continues":null});
    super::support::edit_initial_state(&mut planner, |state| {
        let drama = state.drama.as_mut().unwrap();
        drama.activities.recognized_through_turn = 11;
        drama.activities.recheck_required = true;
        drama.activities.turns = vec![
            serde_json::from_value(json!({"turn":11,"activities":[activity.clone()],"scenes":[]}))
                .unwrap(),
        ];
        drama.appearances_through_turn = 12;
        state.observed_through_turn_id = Some("turn-12".into());
    });
    let task = planner
        .recognition_tasks()
        .unwrap()
        .into_iter()
        .find(|t| t.task == PlanningTask::Interaction)
        .unwrap();
    let input: serde_json::Value = serde_json::from_str(&task.request.input.text()).unwrap();
    assert_eq!(input["drama"]["activity_recheck"]["turn"], 11);
    assert_eq!(input["committed_turns"].as_array().unwrap().len(), 12);
    let before = planner.state().clone();
    let background = planner
        .check_background(Background::new(BackgroundUpdate {
            target_time: "2026-01-01T00:00:00Z".into(),
            foreground: cast.clone(),
            updates: vec![],
            visible: vec![],
        }))
        .unwrap();
    let mut continued = activity.clone();
    continued["continues"] = json!(0);
    let mut wire = json!({"activity_recheck":null,"activity_turns":[{"turn":12,"activities":[continued],"scenes":[]}],"required_actors":[],"pending_requests":[]});
    let decode = |wire| {
        Recognition::new(RecognitionResult::decode(PlanningTask::Interaction, wire).unwrap())
    };
    assert!(
        planner
            .check_recognition(decode(wire.clone()), &background)
            .is_err()
    );
    assert_eq!(planner.state(), &before);
    wire["activity_recheck"] = json!({"turn":11,"activities":[{"activity":activity,"previous":0,"start_confirmed":false}],"scenes":[]});
    let interaction = planner
        .check_recognition(decode(wire.clone()), &background)
        .unwrap();
    assert_eq!(planner.state(), &before);

    let persona = RecognitionResult::decode(PlanningTask::Persona,json!({"appearances":[],"eligibility":cast.iter().map(|a|json!({"actor":a,"available":true,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>()})).unwrap();
    let events = RecognitionResult::decode(PlanningTask::Events,json!({"reviews":[],"facts":{"events":[],"event_updates":[],"hooks":[],"running_gag":null,"reactive_performed":null,"environment_performed":null},"block_new_reason":null})).unwrap();
    let persona = planner
        .check_recognition(Recognition::new(persona), &background)
        .unwrap();
    let events = planner
        .check_recognition(Recognition::new(events), &background)
        .unwrap();
    planner
        .prepare_recognitions(background, vec![persona, interaction, events])
        .unwrap()
        .apply(&mut planner)
        .unwrap();
    let activities = &planner.state().drama.as_ref().unwrap().activities;
    assert!(!activities.recheck_required);
    assert_eq!(activities.recognized_through_turn, 12);
    assert_eq!(
        activities.turns.last().unwrap().activities[0]
            .since
            .as_ref()
            .unwrap()
            .turn,
        None
    );
    super::support::edit_initial_state(&mut planner, |_| {});
    let background = planner
        .check_background(Background::new(BackgroundUpdate {
            target_time: "2026-01-01T00:00:00Z".into(),
            foreground: cast.clone(),
            updates: vec![],
            visible: vec![],
        }))
        .unwrap();
    assert!(
        planner
            .check_recognition(decode(wire), &background)
            .is_err()
    );
}
