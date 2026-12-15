use nekos::components::planning::drama::events::{
    CreativeState, EnvironmentGateVerdict, EnvironmentReview, EnvironmentTier,
    EnvironmentTriggerKind, FactReview, PendingEnvironmentReview,
};
use serde_json::json;

#[test]
fn environment_gate_verdict_wire_validation_enforces_invariants() {
    let entry: EnvironmentGateVerdict = serde_json::from_value(json!({
        "trigger_kind": "entry"
    }))
    .unwrap();
    assert_eq!(entry.trigger_kind, EnvironmentTriggerKind::Entry);

    let none: EnvironmentGateVerdict = serde_json::from_value(json!({
        "trigger_kind": "none"
    }))
    .unwrap();
    assert_eq!(none.trigger_kind, EnvironmentTriggerKind::None);

    // Invalid trigger kinds and legacy/unknown fields are rejected.
    for bad in [
        json!({"trigger_kind": "unknown"}),
        json!({"trigger_kind": "entry", "stage_context": "清晨开店迎客"}),
        json!({"trigger_kind": "none", "stage_context": null}),
        json!({"trigger_kind": "entry", "prohibition_reason": null}),
        json!({"trigger_kind": "entry", "extra": 1}),
    ] {
        assert!(
            serde_json::from_value::<EnvironmentGateVerdict>(bad.clone()).is_err(),
            "expected error for {bad}"
        );
    }
}

fn pending(turn: usize) -> PendingEnvironmentReview {
    PendingEnvironmentReview {
        id: format!("env-{turn}"),
        turn,
        trigger_kind: EnvironmentTriggerKind::MidScene,
        departure_tier: EnvironmentTier::Offbeat,
    }
}
fn review(turn: usize, condition: Option<&str>) -> FactReview {
    FactReview {
        environment_review: Some(EnvironmentReview {
            turn,
            condition: condition.map(str::to_owned),
        }),
        ..FactReview::default()
    }
}
const AT: &str = "2026-10-01T12:05:00Z";

#[test]
fn environment_review_wire_requires_a_nullable_condition() {
    for bad in [
        json!({"turn":1}),
        json!({"turn":1,"condition":true}),
        json!({"turn":1,"condition":"雨","id":"private"}),
    ] {
        assert!(serde_json::from_value::<EnvironmentReview>(bad).is_err());
    }
    for condition in [json!(null), json!("风吹动门口的招牌")] {
        assert!(
            serde_json::from_value::<EnvironmentReview>(json!({"turn":1,"condition":condition}))
                .is_ok()
        );
    }
}

#[test]
fn environment_review_rejects_wrong_or_missing_evidence_without_consuming_the_offer() {
    let mut state = CreativeState {
        pending_environment_review: Some(pending(1)),
        environment_pressure: 3.0,
        ..Default::default()
    };
    let before = state.clone();
    for facts in [FactReview::default(), review(2, None), review(1, Some(" "))] {
        assert!(
            state
                .reconcile_with(&facts, &[(1, AT), (2, AT)], AT, 3, 5, 2, 2)
                .is_err()
        );
        assert_eq!(state, before);
    }
    assert!(
        state
            .reconcile_with(&review(1, Some("rain")), &[], AT, 2, 5, 2, 2)
            .is_err()
    );
    assert_eq!(state, before);
    assert!(
        CreativeState::default()
            .reconcile_with(&review(1, None), &[(1, AT)], AT, 2, 5, 2, 2)
            .is_err()
    );
}

#[test]
fn only_performed_environments_reset_pressure_start_cooldown_and_fill_the_bounded_window() {
    let mut state = CreativeState::default();
    for turn in 1..=3 {
        state.pending_environment_review = Some(pending(turn));
        state.environment_pressure = 3.0;
        let condition = format!("change {turn}");
        state
            .reconcile_with(
                &review(turn, Some(&condition)),
                &[(turn, AT)],
                AT,
                turn + 1,
                5,
                2,
                2,
            )
            .unwrap();
        assert_eq!(state.environment_cooldown_remaining, 2);
        assert!(state.environment_pressure.abs() < f64::EPSILON);
        assert!(state.pending_environment_review.is_none());
    }
    assert_eq!(
        state
            .recent_realized_environments
            .iter()
            .map(|r| r.condition.as_str())
            .collect::<Vec<_>>(),
        ["change 2", "change 3"]
    );
    let history = state.recent_realized_environments.clone();
    state.environment_pressure = 6.0;
    state.pending_environment_review = Some(pending(4));
    state
        .reconcile_with(&review(4, None), &[(4, AT)], AT, 5, 5, 2, 2)
        .unwrap();
    assert_eq!(state.recent_realized_environments, history);
    assert_eq!(state.environment_cooldown_remaining, 1);
    assert!((state.environment_pressure - 6.0).abs() < f64::EPSILON);
    let mut entry = pending(5);
    entry.trigger_kind = EnvironmentTriggerKind::Entry;
    state.pending_environment_review = Some(entry);
    state
        .reconcile_with(&review(5, Some(" entry ")), &[(5, AT)], AT, 6, 5, 2, 2)
        .unwrap();
    assert!((state.environment_pressure - 6.0).abs() < f64::EPSILON);
    assert_eq!(
        state.recent_realized_environments.last().unwrap().condition,
        "entry"
    );
}
