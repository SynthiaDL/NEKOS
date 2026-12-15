use super::{CheckedPlanningState, PlanningState, StoredPlanningState};

#[test]
fn current_state_roundtrips_and_historical_versions_require_explicit_migration() {
    let state = PlanningState::default();
    let mut value = serde_json::to_value(&state).unwrap();
    assert_eq!(
        PlanningState::decode(&value.to_string()).unwrap().as_state(),
        &state
    );
    assert_eq!(CheckedPlanningState::initial().as_state(), &state);
    assert_eq!(
        serde_json::to_value(CheckedPlanningState::initial()).unwrap(),
        value
    );
    for version in [
        16,
        18,
        26,
        27,
        28,
        29,
        30,
        31,
        32,
        33,
        34,
        35,
        36,
        37,
        38,
        39,
        40,
        PlanningState::VERSION + 1,
    ] {
        value["version"] = serde_json::json!(version);
        let error = PlanningState::decode(&value.to_string()).unwrap_err();
        assert!(error.to_string().contains("nekos-storage-migrate"));
    }
    value["version"] = serde_json::json!(PlanningState::VERSION);
    value["drama"]["activities"]["recheck_required"] = serde_json::json!(false);
    assert!(PlanningState::decode(&value.to_string()).is_err());

    // Malformed offscreen timing or legacy actor format is rejected at decode/check boundary.
    let mut bad_actors = serde_json::to_value(&state).unwrap();
    bad_actors["background"]["actors"] = serde_json::json!({
        "b": {
            "location": "卧室",
            "action": "睡觉",
            "offscreen_since": "2026-10-01T08:10:00Z",
            "updated_at": "2026-10-01T08:05:00Z",
            "prior_updates": []
        }
    });
    assert!(PlanningState::decode(&bad_actors.to_string()).is_err());
    let bad_actor_state: PlanningState = serde_json::from_value(bad_actors.clone()).unwrap();
    assert!(StoredPlanningState::new(bad_actor_state).check().is_err());

    bad_actors["background"]["actors"] = serde_json::json!({
        "b": {
            "location": "卧室",
            "action": "睡觉",
            "offscreen_since": "2026-10-01T08:00:00Z",
            "updated_at": "2026-10-01T08:10:00Z",
            "prior_updates": [{"at": "2026-10-01T08:15:00Z", "location": "客厅", "action": "喝茶"}]
        }
    });
    assert!(PlanningState::decode(&bad_actors.to_string()).is_err());

    bad_actors["background"]["actors"] = serde_json::json!({
        "b": {
            "actor": "b",
            "location": "卧室",
            "action": "睡觉"
        }
    });
    assert!(PlanningState::decode(&bad_actors.to_string()).is_err());

    let bad_version = PlanningState {
        version: PlanningState::VERSION - 1,
        ..PlanningState::default()
    };
    assert!(StoredPlanningState::new(bad_version).check().is_err());

    let bad_time = PlanningState {
        through_time: Some("not-rfc3339".into()),
        ..PlanningState::default()
    };
    assert!(StoredPlanningState::new(bad_time).check().is_err());

    let checked = CheckedPlanningState::initial();
    let rechecked = checked.clone().into_unchecked().check().unwrap();
    assert_eq!(rechecked, checked);
    assert_eq!(rechecked.into_state(), state);
}

#[test]
fn creative_selections_have_the_same_constraints_in_memory_and_on_disk() {
    use crate::components::planning::drama::events::{
        ComedyPermission, EnvironmentTier, EnvironmentTriggerKind, PendingEnvironmentReview,
    };
    use crate::components::planning::persistence::planning_document;

    let reject = |state: &PlanningState, reason: &str| {
        let raw = serde_json::to_string(state).unwrap();
        for error in [
            StoredPlanningState::new(state.clone()).check().unwrap_err(),
            PlanningState::decode(&raw).unwrap_err(),
        ] {
            assert!(error.to_string().contains(reason), "{error}");
        }
    };
    let mut state = PlanningState::default();
    state.drama.as_mut().unwrap().creative.comedy_permission = Some(ComedyPermission::Facet {
        actors: vec![],
        single_beat: true,
    });
    reject(&state, "facet comedy needs actors");

    let creative = &mut state.drama.as_mut().unwrap().creative;
    creative.comedy_permission = Some(ComedyPermission::Facet {
        actors: vec!["巧克力".into()],
        single_beat: true,
    });
    creative.pending_environment_review = Some(PendingEnvironmentReview {
        id: "env".into(),
        turn: 1,
        trigger_kind: EnvironmentTriggerKind::Entry,
        departure_tier: EnvironmentTier::Everyday,
    });
    reject(&state, "conflicting plot");
    state.drama.as_mut().unwrap().creative.comedy_permission = None;
    let checked = StoredPlanningState::new(state.clone()).check().unwrap();
    let (_, _, payload) = planning_document(&checked).unwrap().into_parts();
    assert_eq!(
        PlanningState::decode(&payload.unwrap().to_string()).unwrap(),
        checked
    );
    state
        .drama
        .as_mut()
        .unwrap()
        .creative
        .pending_environment_review
        .as_mut()
        .unwrap()
        .turn = 0;
    reject(&state, "invalid pending_environment_review");
}
