use super::support::{planner_with_drama, planner_with_history};
use nekos::components::planning::PlanningTask;
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::{Background, Recognition};
use strum::VariantArray;

#[test]
// Shared fixture verifies each task scope and observation boundary.
fn recognition_shares_prose_without_losing_task_scopes_or_old_unprocessed_turns() {
    use nekos::components::context::TranscriptTurn;
    use nekos_contracts::persistence::ArchivedTurn;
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
    for mut task in tasks {
        let text = task.request.input.text().into_owned();
        let input: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(input.get("committed_turns").is_none());
        assert!(input.get("scene").is_none());
        task.bind(planner.context(), "att", "req").unwrap();
        let logical = task.request.logical_context.as_ref().unwrap();
        assert_eq!(logical.history.len(), 12);
        for turn in 1..=12usize {
            let entry = &logical.history[turn - 1];
            assert_eq!(entry.id, format!("turn-{turn}"));
            let entry_text = entry.messages[0].parts[0]["text"].as_str().unwrap();
            assert!(entry_text.contains(&format!("### Turn {turn} | 时间：")));
            assert_eq!(entry_text.matches(&format!("正文标记-{turn:02}。")).count(), 1);
        }
        match task.task {
            PlanningTask::Persona => {
                assert_eq!(task.committed_turns, (5..=12).collect::<Vec<_>>());
                assert_eq!(logical.required_from_entry_id.as_deref(), Some("turn-5"));
                assert!(input.get("current_input").is_none());
            }
            PlanningTask::Interaction => {
                assert_eq!(task.committed_turns, (1..=12).collect::<Vec<_>>());
                assert_eq!(logical.required_from_entry_id.as_deref(), Some("turn-1"));
            }
            PlanningTask::Events => {
                assert_eq!(task.committed_turns, vec![10, 11, 12]);
                assert_eq!(logical.required_from_entry_id.as_deref(), Some("turn-10"));
                assert_eq!(
                    input["drama"]["event_turns"],
                    serde_json::json!([10, 11, 12])
                );
                assert!(input["drama"].get("metric_window").is_none());
            }
            _ => unreachable!(),
        }
        assert_eq!(input["foreground"], serde_json::json!(["巧克力"]));
        assert!(!text.contains("后台动作标记"));
        assert!(!text.contains("后台地点标记"));
        assert!(
            logical.fixed[0].parts[0]["text"]
                .as_str()
                .unwrap()
                .contains("## 场景前情")
        ); // User-established scene facts remain constraints in LogicalContext.fixed.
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
    let mut events_task = tasks
        .into_iter()
        .find(|task| task.task == PlanningTask::Events)
        .unwrap();
    assert_eq!(events_task.committed_turns, (2..=12).collect::<Vec<_>>());
    events_task.bind(planner.context(), "att2", "req2").unwrap();
    assert_eq!(
        events_task
            .request
            .logical_context
            .as_ref()
            .unwrap()
            .required_from_entry_id
            .as_deref(),
        Some("turn-2")
    );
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
            vec!["activity_turns", "pending_requests"],
        ),
        (PlanningTask::Events, vec!["facts", "reviews"]),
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
        assert!(input.get("phase").is_none());
        assert!(input.get("protocol").is_none());
        assert!(input.get("characters").is_none());
        assert!(input.get("player_character").is_none());
        assert!(input["drama"].get("catalog").is_none());
        assert!(
            request
                .request
                .instructions
                .contains("## 固定 NPC 名单（characters）\n")
        );
        assert_eq!(
            request
                .request
                .instructions
                .contains("## 侧面目录（catalog）\n"),
            kind == PlanningTask::Persona
        );
        assert_eq!(
            input["drama"].get("state").is_some(),
            kind == PlanningTask::Events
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
    use nekos::components::planning::drama::events::Hook;
    use nekos::components::planning::drama::events::HookCandidate;
    use nekos::components::planning::drama::events::HookStatus;
    let mut planner = planner_with_drama(true);
    super::support::edit_initial_state(&mut planner, |initial| {
        let creative = &mut initial.drama.as_mut().unwrap().creative;
        for &status in HookStatus::VARIANTS {
            let id = serde_json::to_value(status)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned();
            creative.hooks.push(Hook {
                id,
                proposal: HookCandidate {
                    detail: "细节".into(),
                    existing_evidence: None,
                    earliest_time: None,
                },
                status,
                evidence: vec![],
                ready_since: None,
                payoff_miss_count: 0,
                payoff_backoff_until_turn: None,
                created_turn: 1,
                created_at: "2026-01-01T00:00:00Z".into(),
            });
        }
        // Add a clock-dormant Established hook (earliest_time > committed_time) and a future Proposed hook.
        creative.hooks.push(Hook {
            id: "dormant-future".into(),
            proposal: HookCandidate {
                detail: "晚饭后一起确认奶油".into(),
                existing_evidence: None,
                earliest_time: Some("2026-01-01T06:00:00Z".into()),
            },
            status: HookStatus::Established,
            evidence: vec![],
            ready_since: None,
            payoff_miss_count: 0,
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
        });
        creative.hooks.push(Hook {
            id: "proposed-future".into(),
            proposal: HookCandidate {
                detail: "稍后要送的围裙".into(),
                existing_evidence: None,
                earliest_time: Some("2026-01-01T06:00:00Z".into()),
            },
            status: HookStatus::Proposed,
            evidence: vec![],
            ready_since: None,
            payoff_miss_count: 0,
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
        });
    });
    let before = planner.state().clone();
    let tasks = planner.recognition_tasks().unwrap();
    let recognition = tasks
        .iter()
        .find(|t| t.task == PlanningTask::Events)
        .unwrap();
    let input: serde_json::Value = serde_json::from_str(&recognition.request.input.text()).unwrap();
    let creative = &input["drama"]["state"]["creative"];
    assert!(creative.get("events").is_none());
    let hooks = creative["hooks"].as_array().unwrap();
    let ids: Vec<_> = hooks
        .iter()
        .map(|entry| entry["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec!["proposed", "established", "ready", "proposed-future"]);
    assert!(hooks.iter().all(|h| h["created_at"] == "2026-01-01T00:00:00Z"));
    assert!(hooks.iter().all(|h| h.get("trigger_window").is_none()));
    assert_eq!(*planner.state(), before);
    assert_eq!(
        planner
            .state()
            .drama
            .as_ref()
            .unwrap()
            .creative
            .hooks
            .len(),
        HookStatus::VARIANTS.len() + 2
    );
}

#[test]
fn setup_input_separates_scheduled_hooks_and_player_rejection_applies_backoff() {
    use nekos::components::planning::drama::events::{Citation, Hook, HookCandidate, HookStatus};
    use nekos::components::planning::{PlanningTask, RecognitionResult};
    use serde_json::json;

    let runtime_fixture = crate::common::RuntimeFixture::new();
    let config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let characters = config.planner.unwrap().characters.clone();

    let mut planner = super::support::planner_with_history(
        true,
        super::support::context_with_turns(1).transcript,
    );
    super::support::edit_initial_state(&mut planner, |initial| {
        let creative = &mut initial.drama.as_mut().unwrap().creative;
        creative.hooks.push(Hook {
            id: "hook-ready".into(),
            proposal: HookCandidate {
                detail: "柜台后的配方纸条".into(),
                existing_evidence: None,
                earliest_time: None,
            },
            status: HookStatus::Ready,
            evidence: vec![Citation { turn: 1 }],
            ready_since: Some(1),
            payoff_miss_count: 0,
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
        });
        creative.hooks.push(Hook {
            id: "hook-scheduled".into(),
            proposal: HookCandidate {
                detail: "晚上打烊后再一起试奶油".into(),
                existing_evidence: None,
                earliest_time: Some("2026-01-01T20:00:00Z".into()),
            },
            status: HookStatus::Established,
            evidence: vec![Citation { turn: 1 }],
            ready_since: None,
            payoff_miss_count: 0,
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
        });
    });

    // 1. Setups request splits active_hooks vs scheduled_hooks without trigger_window.
    let setup_plan = planner.setup_generation_plan().unwrap().unwrap();
    let setup_input: serde_json::Value =
        serde_json::from_str(&setup_plan.request.request.input.text()).unwrap();
    let active_ids: Vec<_> = setup_input["active_hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["detail"].as_str().unwrap())
        .collect();
    let scheduled_ids: Vec<_> = setup_input["scheduled_hooks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["detail"].as_str().unwrap())
        .collect();
    assert_eq!(active_ids, vec!["柜台后的配方纸条"]);
    assert_eq!(scheduled_ids, vec!["晚上打烊后再一起试奶油"]);
    assert!(setup_input["active_hooks"][0].get("trigger_window").is_none());
    assert!(setup_input["scheduled_hooks"][0].get("trigger_window").is_none());

    // 2. Player rejection via InputConstraints downgrades Ready -> Established and steps player backoff.
    let background = BackgroundUpdate {
        target_time: "2026-01-01T00:05:00Z".into(),
        foreground: characters.clone(),
        updates: vec![],
        visible: vec![],
        offscreen_exits: vec![],
    };
    let checked_bg = planner.check_background(Background::new(background)).unwrap();
    let parts = vec![
        RecognitionResult::decode(
            PlanningTask::Persona,
            json!({"appearances":[{"turn":1,"facets":[]}],"eligibility":characters.iter().map(|actor| json!({"actor":actor,"available":false,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>()}),
        )
        .unwrap(),
        RecognitionResult::decode(
            PlanningTask::Interaction,
            json!({"activity_turns":[{"turn":1,"scenes":[],"activities":[]}],"pending_requests":[]}),
        )
        .unwrap(),
        RecognitionResult::decode(PlanningTask::Events, json!({"reviews":[],"facts":{"hooks":[]}}))
            .unwrap(),
        RecognitionResult::decode(
            PlanningTask::InputConstraints,
            json!({"required_actors":[],"events_block_new_reason":"skip","relationships_block_new_reason":null,"rejected_hook_ids":["hook-ready"]}),
        )
        .unwrap(),
    ];
    let checked = parts
        .into_iter()
        .map(|r| planner.check_recognition(Recognition::new(r), &checked_bg).unwrap())
        .collect();
    planner
        .prepare_recognitions(checked_bg, checked)
        .unwrap()
        .apply(&mut planner)
        .unwrap();

    let hook = planner
        .state()
        .drama
        .as_ref()
        .unwrap()
        .creative
        .hooks
        .iter()
        .find(|h| h.id == "hook-ready")
        .unwrap();
    assert_eq!(hook.status, HookStatus::Established);
    assert_eq!(hook.ready_since, None);
    assert_eq!(hook.payoff_miss_count, 1);
    assert_eq!(hook.payoff_backoff_until_turn, Some(8));
}

#[test]
fn typed_recognition_assembly_is_order_independent_and_rejects_partial_or_duplicate_batches() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::planning::{PlanningTask, RecognitionResult};
    use serde_json::json;
    let config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let characters = config.planner.unwrap().characters.clone();
    let background = BackgroundUpdate {
        target_time: "2026-01-01T00:00:00Z".into(),
        foreground: characters.clone(),
        updates: vec![],
        visible: vec![],
        offscreen_exits: vec![],
    };
    let persona = json!({"appearances":[],"eligibility":characters.iter().map(|actor| json!({"actor":actor,"available":false,"exclusions":[],"active_facets":[]})).collect::<Vec<_>>()});
    let interaction = json!({"activity_turns":[],"pending_requests":[]});
    let events = json!({"reviews":[],"facts":{"hooks":[]}});
    let input_constraints = json!({"required_actors":[],"events_block_new_reason":"no new direction","relationships_block_new_reason":null,"rejected_hook_ids":[]});
    let parts = vec![
        RecognitionResult::decode(PlanningTask::Persona, persona.clone()).unwrap(),
        RecognitionResult::decode(PlanningTask::Interaction, interaction).unwrap(),
        RecognitionResult::decode(PlanningTask::Events, events.clone()).unwrap(),
        RecognitionResult::decode(PlanningTask::InputConstraints, input_constraints.clone())
            .unwrap(),
    ];
    let mut expected = planner_with_drama(true);
    crate::typestate::accept_world(
        &mut expected,
        serde_json::from_value(json!({"background":background,"appearances":[],"drama":{
            "eligibility":persona["eligibility"],
            "activity_turns":[],"required_actors":[],"pending_requests":[],
            "reviews":[],"facts":events["facts"],"block_new_reason":input_constraints["events_block_new_reason"]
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
        nekos::components::planning::state::StoredPlanningState::new(world)
            .check()
            .unwrap(),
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
        offscreen_exits: vec![],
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
    let invalid = RecognitionResult::decode(PlanningTask::InputConstraints, serde_json::json!({
        "required_actors":["嘉祥"],"events_block_new_reason":null,"relationships_block_new_reason":null,"rejected_hook_ids":[]
    })).unwrap();
    assert!(
        planner
            .check_recognition(Recognition::new(invalid), &background)
            .is_err()
    );
    assert_eq!(planner.state(), &before);
    let interaction = RecognitionResult::decode(
        PlanningTask::Interaction,
        serde_json::json!({"activity_turns":[],"pending_requests":[]}),
    )
    .unwrap();
    let events = RecognitionResult::decode(PlanningTask::Events, serde_json::json!({"reviews":[],"facts":{"hooks":[],"running_gag":null,"reactive_performed":null,"environment_performed":null,"wish_performed":null}})).unwrap();
    let constraints = RecognitionResult::decode(PlanningTask::InputConstraints, serde_json::json!({"required_actors":[],"events_block_new_reason":null,"relationships_block_new_reason":null,"rejected_hook_ids":[]})).unwrap();
    let validated = [&persona, &interaction, &events, &constraints]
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
        .characters
        .clone(),
        updates: vec![],
        visible: vec![],
        offscreen_exits: vec![],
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
                serde_json::json!({"activity_turns":[],"pending_requests":[]}),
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
                .characters
                .clone(),
                updates: vec![],
                visible: vec![],
                offscreen_exits: vec![],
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
