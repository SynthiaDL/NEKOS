use super::*;

#[test]
fn relationship_intent_is_visible_only_in_its_selected_turn_to_writer_and_review() {
    let mut state = super::super::state::PlanningState::default();
    state.relationships.choice = Some(super::super::relationship::Choice {
        turn: 4,
        group_id: "vanilla_chocola_fond".into(),
        actor: "香草".into(),
        counterpart: "巧克力".into(),
        candidate_id: "vanilla_chocola:fond_amusement".into(),
        characterization: "香草觉得巧克力眼前的样子可爱。".into(),
    });
    let inputs = WorldInputs::from_background(super::super::background::BackgroundUpdate {
        target_time: "2026-01-01T00:00:00Z".into(),
        foreground: vec!["香草".into(), "巧克力".into()],
        updates: vec![],
        visible: vec![],
        offscreen_exits: vec![],
    });
    let contracts = WriterContracts {
        running_gag: None,
        drama: None,
        environment: None,
        wish: None,
        relationship: Some("Fixture relationship contract".into()),
    };
    for view in [
        serde_json::to_value(inputs.writing_view(Some(&state), 4, &contracts).unwrap())
            .unwrap(),
        serde_json::to_value(state.review_view(4, &inputs.background().visible)).unwrap(),
    ] {
        let intent = &view["relationship_characterization"];
        assert_eq!(intent["actor"], "香草");
        assert_eq!(intent["counterpart"], "巧克力");
        assert_eq!(intent["characterization"], "香草觉得巧克力眼前的样子可爱。");
        assert!(intent.get("group_id").is_none());
        assert!(intent.get("candidate_id").is_none());
    }
    let empty_contracts = WriterContracts {
        running_gag: None,
        drama: None,
        environment: None,
        wish: None,
        relationship: None,
    };
    assert!(inputs.writing_view(Some(&state), 4, &empty_contracts).is_err());
    for turn in [3, 5] {
        assert!(
            serde_json::to_value(
                inputs
                    .writing_view(Some(&state), turn, &empty_contracts)
                    .unwrap()
            )
            .unwrap()
            .get("relationship_characterization")
            .is_none()
        );
        assert!(
            serde_json::to_value(state.review_view(turn, &[]))
                .unwrap()
                .get("relationship_characterization")
                .is_none()
        );
    }
    assert!(state.drama.unwrap().directions.is_empty());
}
