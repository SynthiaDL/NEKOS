use super::*;
use crate::components::context::{StoryContext, TranscriptTurn};
use crate::components::planning::state::PlanningState;
use nekos_contracts::persistence::{ArchivedTurn, Session};

#[test]
fn characterization_snapshot_renders_the_original_committed_inputs() {
    let config = crate::planning_test_support::fixture::checked();
    let context = StoryContext {
        session: Session {
            id: "snapshot-session".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("turn-1".into()),
            context_revision: 0,
        },
        current_time: "2026-10-20T12:00:00Z".into(),
        scene_context: "committed scene".into(),
        transcript: vec![TranscriptTurn {
            turn: ArchivedTurn {
                id: "turn-1".into(),
                session_id: "snapshot-session".into(),
                parent_turn_id: None,
                request_id: "request-1".into(),
                turn_sequence: 1,
                user_input: "committed user input".into(),
                end_time: "2026-10-20T12:00:00Z".into(),
            },
            narrative: "committed narrative".into(),
        }],
    };
    let mut world = PlanningState::default();
    world.background.foreground = vec!["巧克力".into(), "香草".into()];
    let planner = WorldPlanningSession::new(
        crate::components::planning::state::StoredPlanningState::new(world)
            .check()
            .unwrap(),
        &config,
        context.clone(),
        "uncommitted input".into(),
        "seed".into(),
        "fixture-writer",
    )
    .unwrap();
    let candidates = planner
        .characterization_candidates()
        .into_iter()
        .take(1)
        .cloned()
        .collect::<Vec<_>>();
    let selected = candidates.iter().collect::<Vec<_>>();
    let snapshot = planner.characterization_snapshot().unwrap();
    drop(planner);
    let mut request = snapshot.request(&selected).unwrap();
    let after: serde_json::Value = serde_json::from_str(&request.request.input.text()).unwrap();
    assert_eq!(request.committed_turns, [1]);
    assert_eq!(after["committed_time"], "2026-10-20T12:00:00Z");
    assert_eq!(after["foreground"], serde_json::json!(["巧克力", "香草"]));
    assert_eq!(after["drama"]["metric_window"], serde_json::json!([1]));
    assert_eq!(
        after["drama"]["characterization_candidates"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(after.get("scene").is_none());
    assert!(after.get("committed_turns").is_none());
    assert!(after.get("current_input").is_none());
    assert!(after.get("player_character").is_none());
    assert!(after.get("characters").is_none());
    assert!(
        request
            .request
            .instructions
            .contains("固定 NPC 名单（characters）")
    );
    request.bind(&context, "att-1", "req-1").unwrap();
    let logical = request.request.logical_context.as_ref().unwrap();
    assert_eq!(logical.required_from_entry_id.as_deref(), Some("turn-1"));
    assert_eq!(logical.history.len(), 1);
    assert_eq!(logical.history[0].id, "turn-1");
    assert!(
        logical.fixed[0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("committed scene")
    );
}

#[test]
fn recognition_requests_flatten_turn_windows_and_hook_evidence() {
    use crate::components::planning::drama::events::{Citation, Hook, HookStatus};
    let config = crate::planning_test_support::fixture::checked();
    let context = StoryContext {
        session: Session {
            id: "flatten-session".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            fork_origin: None,
            last_turn_id: Some("turn-2".into()),
            context_revision: 0,
        },
        current_time: "2026-10-20T12:10:00Z".into(),
        scene_context: "committed scene".into(),
        transcript: (1..=2)
            .map(|turn| TranscriptTurn {
                turn: ArchivedTurn {
                    id: format!("turn-{turn}"),
                    session_id: "flatten-session".into(),
                    parent_turn_id: None,
                    request_id: format!("request-{turn}"),
                    turn_sequence: turn,
                    user_input: format!("input-{turn}"),
                    end_time: "2026-10-20T12:00:00Z".into(),
                },
                narrative: format!("narrative-{turn}"),
            })
            .collect(),
    };
    let mut world = PlanningState::default();
    world.background.foreground = vec!["巧克力".into()];
    let drama = world.drama.get_or_insert_with(Default::default);
    drama.creative.hooks.push(Hook {
        id: "hook-with-evidence".into(),
        detail: "有证据伏笔".into(),
        earliest_time: None,
        status: HookStatus::Established,
        evidence: vec![Citation { turn: 1 }, Citation { turn: 2 }],
        ready_since: None,
        payoff_backoff_until_turn: None,
        payoff_miss_count: 0,
        created_turn: 1,
        created_at: "2026-10-20T12:00:00Z".into(),
    });
    drama.creative.hooks.push(Hook {
        id: "hook-without-evidence".into(),
        detail: "无证据伏笔".into(),
        earliest_time: None,
        status: HookStatus::Established,
        evidence: vec![],
        ready_since: None,
        payoff_backoff_until_turn: None,
        payoff_miss_count: 0,
        created_turn: 2,
        created_at: "2026-10-20T12:05:00Z".into(),
    });
    let planner = WorldPlanningSession::new(
        crate::components::planning::state::StoredPlanningState::new(world)
            .check()
            .unwrap(),
        &config,
        context.clone(),
        "uncommitted input".into(),
        "seed".into(),
        "fixture-writer",
    )
    .unwrap();
    let persisted = serde_json::to_value(planner.state()).unwrap();
    assert_eq!(
        persisted["drama"]["creative"]["hooks"][0]["evidence"],
        serde_json::json!([{"turn": 1}, {"turn": 2}])
    );
    for mut task in planner.recognition_tasks().unwrap() {
        let input: serde_json::Value =
            serde_json::from_str(&task.request.input.text()).unwrap();
        assert!(input.get("scene").is_none());
        assert!(input.get("committed_turns").is_none());
        task.bind(&context, "att-1", "req-1").unwrap();
        let logical = task.request.logical_context.as_ref().unwrap();
        assert_eq!(logical.history.len(), 2);
        assert_eq!(logical.required_from_entry_id.as_deref(), Some("turn-1"));
        match task.task {
            PlanningTask::Persona => {
                assert_eq!(input["drama"]["metric_window"], serde_json::json!([1, 2]));
                assert_eq!(
                    input["drama"]["appearance_turns"],
                    serde_json::json!([1, 2])
                );
            }
            PlanningTask::Interaction => {
                assert_eq!(input["drama"]["activity_turns"], serde_json::json!([1, 2]));
            }
            PlanningTask::Events => {
                assert_eq!(input["drama"]["event_turns"], serde_json::json!([1, 2]));
                let hooks = input["drama"]["state"]["creative"]["hooks"]
                    .as_array()
                    .unwrap();
                assert_eq!(hooks[0]["evidence"], serde_json::json!([1, 2]));
                assert!(hooks[1].get("evidence").is_none());
            }
            PlanningTask::Relationships => {
                assert_eq!(
                    input["drama"]["opportunity_turns"],
                    serde_json::json!([1, 2])
                );
                assert_eq!(
                    input["drama"]["realization_turns"],
                    serde_json::json!([1, 2])
                );
            }
            _ => unreachable!(),
        }
    }
}
