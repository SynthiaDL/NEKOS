use super::*;
use crate::components::planning::drama::{
    Direction, DirectionCore, ExitKind, RetiredDirection, Selection, Status, events,
    realization::{Realization, Relationship, Scale},
};

#[test]
fn review_keeps_facts_and_references_without_archival_scheduling_payload() {
    let config = crate::planning_test_support::drama_config();
    let facets = config.facets();
    let direction = Direction {
        core: DirectionCore {
            id: "referenced".into(),
            selections: vec![Selection {
                actor: "巧克力".into(),
                facet: (&facets[0]).into(),
                characterization: None,
                stays_in: None,
                realization: Realization {
                    scale: Scale::SingleBeat,
                    relationship: Relationship::Solo,
                },
            }],
            created_turn: 1,
            created_at: "2026-09-06T08:00:00+09:00".into(),
            status: Status::Completed,
            evidence: vec![],
            reason: "archival detail".into(),
        },
        opening: None,
    };
    let mut state = DramaState::default();
    state.directions.push(direction.clone());
    for id in ["referenced", "unreferenced"] {
        let mut direction = direction.clone();
        direction.core.id = id.into();
        state.ended.push(RetiredDirection {
            direction,
            exit: ExitKind::Completed,
            turn: 3,
            reason: "archival reason".into(),
        });
    }
    state.creative.hooks.push(events::Hook {
        id: "hook-open".into(),
        detail: "open detail".into(),
        earliest_time: None,
        status: events::HookStatus::Established,
        evidence: vec![events::Citation { turn: 1 }],
        ready_since: None,
        payoff_backoff_until_turn: None,
        payoff_miss_count: 0,
        created_turn: 2,
        created_at: "2026-09-06T08:05:00+09:00".into(),
    });
    state.creative.hooks.push(events::Hook {
        id: "hook-closed".into(),
        detail: "closed detail".into(),
        earliest_time: None,
        status: events::HookStatus::Recovered,
        evidence: vec![events::Citation { turn: 1 }, events::Citation { turn: 2 }],
        ready_since: Some(2),
        payoff_backoff_until_turn: None,
        payoff_miss_count: 0,
        created_turn: 2,
        created_at: "2026-09-06T08:05:00+09:00".into(),
    });
    let archived = serde_json::to_value(&state).unwrap();
    let review = serde_json::to_value(state.review_model_view()).unwrap();
    assert!(review.get("activities").is_none());
    assert!(review.get("creative").is_none());
    assert!(review.get("selected_payoff").is_none());
    assert_eq!(review["directions"][0]["id"], "referenced");
    assert!(review["directions"][0].get("created_at").is_none());
    assert!(review["directions"][0].get("evidence").is_none());
    assert!(review["directions"][0].get("reason").is_none());
    assert!(review["directions"][0].get("opening").is_none());
    assert!(review["directions"][0]["selections"][0]["facet"].get("characters").is_none());
    assert!(review["directions"][0]["selections"][0]["facet"].get("impact").is_none());
    assert!(review.get("retired_direction_references").is_none());
    for field in [
        "ended",
        "appearances",
        "appearances_through",
        "pressure",
        "cooldown_remaining",
        "decided_at",
        "hooks",
        "activities",
    ] {
        assert!(review.get(field).is_none(), "{field}");
    }
    assert_eq!(serde_json::to_value(&state).unwrap(), archived);
    assert_eq!(state.creative.hooks.len(), 2);
    assert!(state.creative.hooks[0].status.is_open());
    assert!(!state.creative.hooks[1].status.is_open());
}

#[test]
fn review_selected_payoff_flattens_evidence_while_persisted_state_keeps_citations() {
    let mut state = DramaState::default();
    state.creative.hooks.push(events::Hook {
        id: "hook-open".into(),
        detail: "open detail".into(),
        earliest_time: None,
        status: events::HookStatus::Ready,
        evidence: vec![events::Citation { turn: 1 }],
        ready_since: Some(2),
        payoff_backoff_until_turn: None,
        payoff_miss_count: 0,
        created_turn: 2,
        created_at: "2026-09-06T08:05:00+09:00".into(),
    });
    state.creative.selected_payoff = Some(events::SelectedPayoff {
        hook_id: "hook-open".into(),
        opening: events::Opening {
            cue: "切入".into(),
            actors: vec!["巧克力".into()],
            selection_actors: vec!["巧克力".into()],
        },
    });
    let review = serde_json::to_value(state.review_model_view()).unwrap();
    assert_eq!(review["selected_payoff"]["hook_id"], "hook-open");
    assert_eq!(review["selected_payoff"]["detail"], "open detail");
    assert_eq!(review["selected_payoff"]["evidence"], serde_json::json!([1]));
    let persisted = serde_json::to_value(&state).unwrap();
    assert_eq!(
        persisted["creative"]["hooks"][0]["evidence"],
        serde_json::json!([{"turn": 1}])
    );
    state.creative.hooks[0].evidence.clear();
    let review_empty = serde_json::to_value(state.review_model_view()).unwrap();
    assert!(review_empty["selected_payoff"].get("evidence").is_none());
}
