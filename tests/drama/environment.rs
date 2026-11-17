use nekos::components::planning::designer::dedup_environment_candidates;
use nekos::components::planning::drama::events::{
    CreativeState, EnvironmentCandidates, EnvironmentGateVerdict, EnvironmentTier,
    EnvironmentTriggerKind, FactReview, PendingEnvironmentReview,
};
use serde_json::json;

#[test]
fn environment_gate_verdict_wire_validation_enforces_invariants() {
    let entry: EnvironmentGateVerdict = serde_json::from_value(json!({
        "trigger_kind": "entry",
        "stage_context": "清晨开店迎客，店内尚未有客人。",
        "prohibition_reason": null
    }))
    .unwrap();
    assert_eq!(entry.trigger_kind, EnvironmentTriggerKind::Entry);
    assert!(entry.stage_context.is_some());
    assert!(entry.prohibition_reason.is_none());

    let none: EnvironmentGateVerdict = serde_json::from_value(json!({
        "trigger_kind": "none",
        "stage_context": null,
        "prohibition_reason": "玩家已自行指定晴朗无风的早晨。"
    }))
    .unwrap();
    assert_eq!(none.trigger_kind, EnvironmentTriggerKind::None);
    assert!(none.stage_context.is_none());
    assert!(none.prohibition_reason.is_some());

    // Invalid combinations and unknown fields are rejected.
    for bad in [
        json!({"trigger_kind": "entry", "stage_context": null, "prohibition_reason": null}),
        json!({"trigger_kind": "mid_scene", "stage_context": "   ", "prohibition_reason": null}),
        json!({"trigger_kind": "entry", "stage_context": "ok", "prohibition_reason": "extra"}),
        json!({"trigger_kind": "none", "stage_context": "unexpected", "prohibition_reason": "ok"}),
        json!({"trigger_kind": "none", "stage_context": null, "prohibition_reason": ""}),
        json!({"trigger_kind": "entry", "stage_context": "ok", "prohibition_reason": null, "extra": 1}),
    ] {
        assert!(
            serde_json::from_value::<EnvironmentGateVerdict>(bad.clone()).is_err(),
            "expected error for {bad}"
        );
    }
}

#[test]
fn environment_candidates_validation_and_dedup_preserve_order() {
    let valid_empty: EnvironmentCandidates = serde_json::from_value(json!({
        "candidates": []
    }))
    .unwrap();
    assert!(
        dedup_environment_candidates(&valid_empty, 4)
            .unwrap()
            .is_empty()
    );

    let two: EnvironmentCandidates = serde_json::from_value(json!({
        "candidates": [
            {"condition": "街口雾气未散。", "sensory_details": ["门口风铃挂着细水珠。"]},
            {"condition": " 街口雾气未散。 ", "sensory_details": ["重复项应被去重。"]},
            {"condition": "对面面包房今天休业。", "sensory_details": ["卷帘门半落。", "门前空荡安静。"]}
        ]
    }))
    .unwrap();
    let deduped = dedup_environment_candidates(&two, 3).unwrap();
    assert_eq!(deduped.len(), 2);
    assert_eq!(deduped[0].condition, "街口雾气未散。");
    assert_eq!(deduped[1].condition, "对面面包房今天休业。");

    // Exceeding candidate_count, blank condition, or 0/3 sensory_details are rejected.
    let too_many: EnvironmentCandidates = serde_json::from_value(json!({
        "candidates": [
            {"condition": "一", "sensory_details": ["a"]},
            {"condition": "二", "sensory_details": ["b"]}
        ]
    }))
    .unwrap();
    assert!(dedup_environment_candidates(&too_many, 1).is_err());

    let blank_cond: EnvironmentCandidates = serde_json::from_value(json!({
        "candidates": [{"condition": "   ", "sensory_details": ["a"]}]
    }))
    .unwrap();
    assert!(dedup_environment_candidates(&blank_cond, 4).is_err());

    let zero_sensory: EnvironmentCandidates = serde_json::from_value(json!({
        "candidates": [{"condition": "一", "sensory_details": []}]
    }))
    .unwrap();
    assert!(dedup_environment_candidates(&zero_sensory, 4).is_err());

    let three_sensory: EnvironmentCandidates = serde_json::from_value(json!({
        "candidates": [{"condition": "一", "sensory_details": ["a", "b", "c"]}]
    }))
    .unwrap();
    assert!(dedup_environment_candidates(&three_sensory, 4).is_err());
}

#[test]
fn events_environment_performed_updates_cooldown_and_dedup_window() {
    let mut creative = CreativeState {
        pending_environment_review: Some(PendingEnvironmentReview {
            id: "env-1".into(),
            trigger_kind: EnvironmentTriggerKind::Entry,
            departure_tier: EnvironmentTier::Everyday,
            condition: "第一条实况".into(),
            turn: 1,
        }),
        ..CreativeState::default()
    };

    // Missing environment_performed when pending_environment_review is Some must fail.
    let bad_missing = FactReview {
        environment_performed: None,
        ..FactReview::default()
    };
    assert!(
        creative
            .reconcile_with(
                &bad_missing,
                &[(1, "text")],
                &[],
                "2026-10-01T12:00:00Z",
                2,
                5,
                2,
                2
            )
            .is_err()
    );

    // environment_performed = Some(true) pushes to recent_realized_environments & sets cooldown.
    let performed = FactReview {
        environment_performed: Some(true),
        ..FactReview::default()
    };
    creative
        .reconcile_with(
            &performed,
            &[(1, "text")],
            &[],
            "2026-10-01T12:00:00Z",
            2,
            5,
            2,
            2,
        )
        .unwrap();
    assert!(creative.pending_environment_review.is_none());
    assert_eq!(creative.environment_cooldown_remaining, 2);
    assert_eq!(creative.recent_realized_environments.len(), 1);

    // Add two more with dedup_window = 2 to verify oldest eviction.
    for (turn, cond) in [(2, "第二条实况"), (3, "第三条实况")] {
        creative.pending_environment_review = Some(PendingEnvironmentReview {
            id: format!("env-{turn}"),
            trigger_kind: EnvironmentTriggerKind::MidScene,
            departure_tier: EnvironmentTier::Offbeat,
            condition: cond.into(),
            turn,
        });
        creative
            .reconcile_with(
                &performed,
                &[(turn, "text")],
                &[],
                "2026-10-01T12:05:00Z",
                turn + 1,
                5,
                2,
                2,
            )
            .unwrap();
    }
    assert_eq!(creative.recent_realized_environments.len(), 2);
    assert_eq!(
        creative.recent_realized_environments[0].condition,
        "第二条实况"
    );
    assert_eq!(
        creative.recent_realized_environments[1].condition,
        "第三条实况"
    );

    // environment_performed = Some(false) does not push or reset cooldown.
    creative.environment_cooldown_remaining = 0;
    creative.pending_environment_review = Some(PendingEnvironmentReview {
        id: "env-4".into(),
        trigger_kind: EnvironmentTriggerKind::Entry,
        departure_tier: EnvironmentTier::Everyday,
        condition: "被放弃的实况".into(),
        turn: 4,
    });
    let skipped = FactReview {
        environment_performed: Some(false),
        ..FactReview::default()
    };
    creative
        .reconcile_with(
            &skipped,
            &[(4, "text")],
            &[],
            "2026-10-01T12:10:00Z",
            5,
            5,
            2,
            2,
        )
        .unwrap();
    assert_eq!(creative.environment_cooldown_remaining, 0);
    assert_eq!(creative.recent_realized_environments.len(), 2);

    // Providing environment_performed = Some(...) when pending_environment_review is None must fail.
    assert!(
        creative
            .reconcile_with(
                &performed,
                &[(5, "text")],
                &[],
                "2026-10-01T12:15:00Z",
                6,
                5,
                2,
                2
            )
            .is_err()
    );
}
