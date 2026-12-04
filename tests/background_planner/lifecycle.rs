use super::support::planner_with_history;
use nekos::components::planning::PlanningTask;
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::output::WorldPlanningUpdate;

#[test]
fn committed_interruption_retires_direction_and_unplanted_proposed_hooks_expire() {
    let runtime_fixture = crate::common::RuntimeFixture::new();
    use nekos::components::context::TranscriptTurn;
    use nekos::components::planning::drama::Direction;
    use nekos::components::planning::drama::DirectionCore;
    use nekos::components::planning::drama::Eligibility;
    use nekos::components::planning::drama::ExitKind;
    use nekos::components::planning::drama::InterventionAssessment;
    use nekos::components::planning::drama::Review;
    use nekos::components::planning::drama::ReviewStatus;
    use nekos::components::planning::drama::Selection;
    use nekos::components::planning::drama::Status;
    use nekos::components::planning::drama::events::Citation;
    use nekos::components::planning::drama::events::FactReview;
    use nekos::components::planning::drama::events::Hook;
    use nekos::components::planning::drama::events::HookCandidate;
    use nekos::components::planning::drama::events::HookStatus;
    use nekos::components::planning::drama::realization::Realization;
    use nekos::components::planning::drama::realization::Relation;
    use nekos::components::planning::drama::realization::Scale;
    use nekos_contracts::persistence::ArchivedTurn;
    let transcript = vec![
        "巧克力请香草拿流苏逗自己。",
        "香草交回流苏，离开沙发去吃葡萄。",
    ]
    .into_iter()
    .enumerate()
    .map(|(n, narrative)| TranscriptTurn {
        turn: ArchivedTurn {
            id: format!("t{}", n + 1),
            session_id: "session".into(),
            parent_turn_id: None,
            request_id: format!("r{n}"),
            turn_sequence: (n + 1) as u64,
            user_input: String::new(),
            end_time: "2026-01-01T00:00:00Z".into(),
        },
        narrative: narrative.into(),
    })
    .collect();
    let mut planner = planner_with_history(true, transcript);
    let config =
        crate::common::load_config(std::path::Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let actors = config.planner.as_ref().unwrap().characters.clone();
    let facet = config
        .drama_designer
        .as_ref()
        .unwrap()
        .facets()
        .iter()
        .find(|f| f.id == "shared_play")
        .unwrap()
        .clone();
    super::support::edit_initial_state(&mut planner, |initial| {
        let state = initial.drama.as_mut().unwrap();
        state.directions.push(Direction {
            core: DirectionCore {
                id: "game-direction".into(),
                created_turn: 1,
                created_at: "2026-01-01T00:00:00Z".into(),
                status: Status::Active,
                selections: vec![Selection {
                    characterization: None,
                    stays_in: None,
                    actor: "巧克力".into(),
                    facet: facet.into(),
                    realization: Realization {
                        scale: Scale::MultiBeat,
                        relationship: nekos::components::planning::drama::realization::Relationship::Required {
                            relation: Relation::Participation,
                            counterpart: nekos::components::planning::drama::realization::Counterpart::Npc(
                                "香草".into(),
                            ),
                        },
                    },
                }],
                evidence: vec![],
                reason: String::new(),
            },
            opening: None,
        });
        state.creative.hooks.push(Hook {
            id: "hook-unplanted".into(),
            proposal: HookCandidate {
                detail: "落在地毯边的小铃铛".into(),
                existing_evidence: None,
                trigger_window: "稍后弯腰收拾地毯时".into(),
                earliest_time: None,
            },
            status: HookStatus::Proposed,
            evidence: vec![],
            ready_since: None,
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
        });
        state.creative.hooks.push(Hook {
            id: "hook-kept".into(),
            proposal: HookCandidate {
                detail: "沙发扶手上的流苏".into(),
                existing_evidence: Some(Citation { turn: 1 }),
                trigger_window: "香草吃完葡萄回到沙发边时".into(),
                earliest_time: None,
            },
            status: HookStatus::Established,
            evidence: vec![Citation { turn: 1 }],
            ready_since: None,
            payoff_backoff_until_turn: None,
            created_turn: 1,
            created_at: "2026-01-01T00:00:00Z".into(),
        });
    });
    let output = WorldPlanningUpdate {
        background: BackgroundUpdate {
            target_time: "2026-01-01T00:00:00Z".into(),
            foreground: actors.clone(),
            updates: vec![],
            visible: vec![],
            offscreen_exits: vec![],
        },
        appearances: vec![
            nekos::components::planning::drama::AppearanceBatch {
                turn: 1,
                facets: vec![],
            },
            nekos::components::planning::drama::AppearanceBatch {
                turn: 2,
                facets: vec![],
            },
        ],
        drama: Some(InterventionAssessment {
            reviews: vec![Review {
                direction_id: "game-direction".into(),
                status: ReviewStatus::Interrupted,
                evidence: vec![],
            }],
            eligibility: actors
                .into_iter()
                .map(|actor| Eligibility {
                    actor,
                    available: true,
                    exclusions: vec![],
                    active_facets: vec![],
                    present: false,
                })
                .collect(),
            block_new_reason: Some("本轮不新增活动".into()),
            pending_requests: vec![],
            activity_turns: vec![
                nekos::components::planning::drama::activity::Turn {
                    turn: 1,
                    scenes: vec![],
                    activities: vec![],
                },
                nekos::components::planning::drama::activity::Turn {
                    turn: 2,
                    scenes: vec![],
                    activities: vec![],
                },
            ],
            required_actors: vec![],
            facts: FactReview::default(),
        }),
    };
    let mut inconsistent = output.clone();
    inconsistent.drama.as_mut().unwrap().reviews[0].status = ReviewStatus::Completed;
    let before = planner.state().clone();
    assert!(crate::typestate::accept_world(&mut planner, inconsistent.clone()).is_err());
    assert_eq!(*planner.state(), before);
    crate::typestate::accept_world(&mut planner, output.clone()).unwrap();
    let state = planner.state().drama.as_ref().unwrap();
    assert!(state.directions.is_empty());
    assert_eq!(state.ended[0].exit, ExitKind::Interrupted);
    assert_eq!(state.creative.hooks[0].status, HookStatus::Invalidated);
    assert_eq!(state.creative.hooks[1].status, HookStatus::Established);
    let drama_contracts: nekos::components::planning::drama::brief::DramaWriterContracts =
        serde_json::from_str(include_str!("../../prompts/planning/drama-writer-contracts.json"))
            .unwrap();
    let brief = serde_json::to_value(
        state.writer_projection(planner.context().next_turn_number(), &drama_contracts),
    )
    .unwrap();
    assert!(brief.get("paused_events").is_none());
    assert!(brief.get("actual_events").is_none());

    let requests = planner.recognition_tasks().unwrap();
    let events_request = requests
        .iter()
        .find(|r| r.task == PlanningTask::Events)
        .unwrap();
    let events_input: serde_json::Value =
        serde_json::from_str(&events_request.request.input.text()).unwrap();
    let hooks = events_input["drama"]["state"]["creative"]["hooks"]
        .as_array()
        .unwrap();
    assert_eq!(hooks.len(), 1);
    assert_eq!(hooks[0]["id"], "hook-kept");
    assert_eq!(hooks[0]["created_at"], "2026-01-01T00:00:00Z");
}
