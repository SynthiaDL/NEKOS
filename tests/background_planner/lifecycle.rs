use super::support::planner_with_history;
use nekos::components::planning::PlanningTask;
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::output::WorldPlanningUpdate;

#[test]
#[allow(clippy::too_many_lines)]
fn committed_pause_retires_direction_and_resumed_event_needs_no_new_facet() {
    use nekos::components::context::TranscriptTurn;
    use nekos::components::planning::drama::Direction;
    use nekos::components::planning::drama::DirectionCore;
    use nekos::components::planning::drama::Eligibility;
    use nekos::components::planning::drama::ExitKind;
    use nekos::components::planning::drama::InterventionAssessment;
    use nekos::components::planning::drama::Review;
    use nekos::components::planning::drama::Selection;
    use nekos::components::planning::drama::Status;
    use nekos::components::planning::drama::events::ActualEvent;
    use nekos::components::planning::drama::events::Citation;
    use nekos::components::planning::drama::events::EventStatus;
    use nekos::components::planning::drama::events::EventUpdate;
    use nekos::components::planning::drama::events::FactReview;
    use nekos::components::planning::drama::realization::Realization;
    use nekos::components::planning::drama::realization::Relation;
    use nekos::components::planning::drama::realization::Scale;
    use nekos::contracts::persistence::ArchivedTurn;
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
    let config = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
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
                    facet,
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
            topology_allocation: false,
            opening: None,
        });
        state.creative.events.push(ActualEvent {
            id: "game".into(),
            source_direction: Some("game-direction".into()),
            actors: vec!["巧克力".into(), "香草".into()],
            cause: "晃动流苏".into(),
            matter: "玩流苏".into(),
            changes: vec![],
            unresolved: vec!["巧克力请求交换持绳角色，香草尚未回应。".into()],
            player_dependency: None,
            status: EventStatus::Active,
            evidence: vec![Citation { turn: 1 }],
        });
    });
    let update = EventUpdate {
        id: "game".into(),
        status: EventStatus::Paused,
        changes: vec!["香草交回流苏并暂离吃葡萄。".into()],
        unresolved: vec!["巧克力请求交换持绳角色，香草尚未回应。".into()],
        player_dependency: None,
        evidence: vec![Citation { turn: 2 }],
    };
    let output = WorldPlanningUpdate {
        background: BackgroundUpdate {
            target_time: "2026-01-01T00:00:00Z".into(),
            foreground: actors.clone(),
            updates: vec![],
            visible: vec![],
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
            characterizations: vec![],
            metrics: None,
            reviews: vec![Review {
                episode_id: "game-direction".into(),
                status: Status::Paused,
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
            topology_turns: vec![
                nekos::components::planning::drama::topology::Turn {
                    turn: 1,
                    scenes: vec![],
                    structures: vec![],
                },
                nekos::components::planning::drama::topology::Turn {
                    turn: 2,
                    scenes: vec![],
                    structures: vec![],
                },
            ],
            required_actors: vec![],
            facts: FactReview {
                event_updates: vec![update],
                ..Default::default()
            },
        }),
    };
    let mut inconsistent = output.clone();
    inconsistent.drama.as_mut().unwrap().reviews[0].status = Status::Active;
    let before = planner.state().clone();
    assert!(crate::typestate::accept_world(&mut planner, inconsistent.clone()).is_err());
    assert_eq!(*planner.state(), before);
    crate::typestate::accept_world(&mut planner, output.clone()).unwrap();
    let state = planner.state().drama.as_ref().unwrap();
    assert!(state.directions.is_empty());
    assert_eq!(state.ended[0].exit, ExitKind::Paused);
    let brief =
        serde_json::to_value(state.writer_projection(planner.context().transcript.len() + 1))
            .unwrap();
    assert_eq!(
        brief["paused_events"][0]["unresolved"][0],
        "巧克力请求交换持绳角色，香草尚未回应。"
    );
    assert_eq!(brief["actual_events"], serde_json::json!([]));

    // A later actual role swap resumes the same event, even though its creative
    // direction is archived; no allocation or new event is needed.
    let mut resumed_state = planner.state().clone();
    resumed_state.observed_through_turn_id = Some("t2".into());
    let mut transcript = vec![];
    for (n, narrative) in ["玩流苏。", "交回绳子吃葡萄。", "香草拿起流苏，巧克力扑抓。"]
        .into_iter()
        .enumerate()
    {
        transcript.push(TranscriptTurn {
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
        });
    }
    let mut next = planner_with_history(true, transcript);
    super::support::edit_initial_state(&mut next, |initial| *initial = resumed_state);
    let mut resume = output;
    resume.appearances = vec![nekos::components::planning::drama::AppearanceBatch {
        turn: 3,
        facets: vec![],
    }];
    let assessment = resume.drama.as_mut().unwrap();
    assessment.reviews.clear();
    assessment.topology_turns = vec![nekos::components::planning::drama::topology::Turn {
        turn: 3,
        scenes: vec![],
        structures: vec![],
    }];
    assessment.metrics = Some(nekos::components::planning::drama::Metrics {
        actors: assessment
            .eligibility
            .iter()
            .map(|e| nekos::components::planning::drama::ActorMetrics {
                actor: e.actor.clone(),
                persona_facets: nekos::components::planning::drama::Repetition::MostlyChanging,
                evidence: vec![],
            })
            .collect(),
    });
    let update = &mut assessment.facts.event_updates[0];
    update.status = EventStatus::Active;
    update.unresolved.clear();
    update.changes = vec!["香草持绳，巧克力扑抓，角色交换已落实。".into()];
    update.evidence = vec![Citation { turn: 3 }];
    crate::typestate::accept_world(&mut next, resume.clone()).unwrap();
    let state = next.state().drama.as_ref().unwrap();
    assert!(state.directions.is_empty());
    assert_eq!(state.creative.events.len(), 1);
    assert_eq!(state.creative.events[0].status, EventStatus::Active);
    assert!(state.creative.events[0].unresolved.is_empty());
    let instructions = config.planner.unwrap().instructions;
    let requests = next.recognition_tasks(&instructions).unwrap();
    let events_request = requests
        .iter()
        .find(|r| r.task == PlanningTask::Events)
        .unwrap();
    assert!(events_request.request.schema.to_string().contains("paused"));
}
