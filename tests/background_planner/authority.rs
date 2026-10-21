use super::support::planner_with_history;
use nekos::components::context::CommittedContext;
use nekos::components::planning::output::WorldPlanningUpdate;
use nekos::contracts::persistence::Session;

#[test]
fn repeated_and_active_facet_citations_must_belong_to_the_committed_branch() {
    use nekos::components::context::TranscriptTurn;
    use nekos::contracts::persistence::ArchivedTurn;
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
    let config = crate::common::load_config(std::path::Path::new("runtime.toml")).unwrap();
    let request = planner
        .background_task(&config.planner.unwrap().instructions)
        .unwrap()
        .request;
    let input: serde_json::Value = serde_json::from_str(&request.input.text()).unwrap();
    let characters = input["characters"].as_array().unwrap();
    let mut result:WorldPlanningUpdate=serde_json::from_value(serde_json::json!({
        "background":{"target_time":"2026-01-01T00:00:00Z","foreground":characters,"updates":[],"visible":[]},
        "drama":{"metrics":{"actors":characters.iter().map(|a|serde_json::json!({"actor":a,
            "persona_facets":if a=="巧克力" {"mostly_repeating"} else {"mostly_changing"},

            "evidence":if a=="巧克力" {serde_json::json!([{"turn":1},{"turn":2}])} else {serde_json::json!([])}})).collect::<Vec<_>>()},
            "reviews":[],"eligibility":characters.iter().map(|a|serde_json::json!({"actor":a,"available":true,
                "exclusions":[],"active_facets":[]})).collect::<Vec<_>>(),
            "block_new_reason":null,"facts":{"events":[],"event_updates":[],"hooks":[]},"required_actors":[],"topology_turns":(1..=3).map(|turn|serde_json::json!({"turn":turn,"structures":[],"scenes":[]})).collect::<Vec<_>>()},
        "appearances":(1..=3).map(|turn|serde_json::json!({"turn":turn,"facets":[]})).collect::<Vec<_>>()
    })).unwrap();
    let original = planner.state().clone();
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
    assert!(crate::typestate::accept_world(&mut planner, result.clone()).is_err());
    assert_eq!(*planner.state(), original);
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
        .push(nekos::components::planning::drama::ActiveFacet {
            facet_id: "shared_play".into(),
            evidence: vec![nekos::components::planning::drama::events::Citation { turn: 4 }],
        });
    assert!(crate::typestate::accept_world(&mut planner, result.clone()).is_err());
    assert_eq!(*planner.state(), original);
    result.drama.as_mut().unwrap().eligibility[0].active_facets[0].evidence[0].turn = 3;
    crate::typestate::accept_world(&mut planner, result.clone()).unwrap();
}

#[test]
fn planning_history_authority_uses_explicit_selection_and_rejects_other_boundaries() {
    use nekos::components::context::TranscriptTurn;
    use nekos::components::planning::PlanningRequest;
    use nekos::components::planning::PlanningTask;
    use nekos::contracts::persistence::ArchivedTurn;
    use nekos::inference::types::CallOptions;
    use nekos::inference::types::StructuredRequest;
    let context = CommittedContext {
        session: Session {
            id: "session".into(),
            player_character: "player".into(),
            last_turn_id: Some("turn-3".into()),
            context_revision: 7,
            scene_id: None,
            fork_origin: None,
        },
        current_time: "2026-01-01T00:00:00Z".into(),
        scene_context: String::new(),
        character_canon: String::new(),
        transcript: (1..=3)
            .map(|turn| TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("turn-{turn}"),
                    session_id: "session".into(),
                    parent_turn_id: None,
                    request_id: format!("request-{turn}"),
                    turn_sequence: turn,
                    user_input: String::new(),
                    end_time: "2026-01-01T00:00:00Z".into(),
                },
                narrative: "committed".into(),
            })
            .collect(),
    };
    let mut task = PlanningRequest {
        task: PlanningTask::Events,
        committed_turns: vec![2],
        request: StructuredRequest {
            logical_context: None,
            name: "renamed_persona_replay".into(),
            instructions: "instructions".into(),
            developer_instructions: String::new(),
            input: "{}".into(),
            schema: serde_json::json!({}),
            options: CallOptions::default(),
        },
    };
    task.bind(&context, "attempt", "request").unwrap();
    let authority = task
        .request
        .logical_context
        .as_ref()
        .unwrap()
        .authority
        .as_ref()
        .unwrap();
    assert_eq!(authority.committed_turn_ids, vec!["turn-2"]);
    assert_eq!(authority.parent_turn_id.as_deref(), Some("turn-3"));
    assert_eq!(authority.context_revision, 7);
    assert_eq!(authority.lane, "renamed_persona_replay");
    task.committed_turns = vec![99];
    assert!(task.bind(&context, "attempt", "request").is_err());
    task.committed_turns = vec![2, 2];
    assert!(task.bind(&context, "attempt", "request").is_err());
}
