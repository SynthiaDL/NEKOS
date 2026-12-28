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
        facet_comedy: None,
        reactive_comedy: None,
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
        facet_comedy: None,
        reactive_comedy: None,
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

#[test]
fn comedy_opportunity_projects_top_level_with_proximal_contract_and_requires_matching_config() {
    use super::super::drama::events::{ComedyPermission, FacetComedyWriterContracts};

    let inputs = WorldInputs::from_background(super::super::background::BackgroundUpdate {
        target_time: "2026-01-01T00:00:00Z".into(),
        foreground: vec!["红豆".into()],
        updates: vec![],
        visible: vec![],
        offscreen_exits: vec![],
    });
    let contracts = WriterContracts {
        facet_comedy: Some(FacetComedyWriterContracts {
            single_beat: "FACET_SINGLE".into(),
            multi_beat: "FACET_MULTI".into(),
        }),
        reactive_comedy: Some("REACTIVE_CONTRACT".into()),
        running_gag: None,
        drama: None,
        environment: None,
        wish: None,
        relationship: None,
    };
    let empty_contracts = WriterContracts {
        facet_comedy: None,
        reactive_comedy: None,
        running_gag: None,
        drama: None,
        environment: None,
        wish: None,
        relationship: None,
    };

    let mut reactive_state = super::super::state::PlanningState::default();
    reactive_state.drama.as_mut().unwrap().creative.comedy_permission =
        Some(ComedyPermission::Reactive {
            interaction_targets: vec!["红豆".into()],
        });
    let reactive_view =
        serde_json::to_value(inputs.writing_view(Some(&reactive_state), 2, &contracts).unwrap())
            .unwrap();
    assert_eq!(
        reactive_view["comedy_opportunity"],
        serde_json::json!({
            "kind": "reactive",
            "interaction_targets": ["红豆"],
            "contract": "REACTIVE_CONTRACT"
        })
    );
    assert!(reactive_view.get("drama_directions").is_none());
    assert!(
        inputs
            .writing_view(Some(&reactive_state), 2, &empty_contracts)
            .is_err()
    );

    for (single_beat, expected_contract) in [(true, "FACET_SINGLE"), (false, "FACET_MULTI")] {
        let mut facet_state = super::super::state::PlanningState::default();
        facet_state.drama.as_mut().unwrap().creative.comedy_permission =
            Some(ComedyPermission::Facet {
                actors: vec!["红豆".into()],
                single_beat,
            });
        let facet_view =
            serde_json::to_value(inputs.writing_view(Some(&facet_state), 2, &contracts).unwrap())
                .unwrap();
        assert_eq!(
            facet_view["comedy_opportunity"],
            serde_json::json!({
                "kind": "facet",
                "actors": ["红豆"],
                "single_beat": single_beat,
                "contract": expected_contract
            })
        );
        assert!(
            inputs
                .writing_view(Some(&facet_state), 2, &empty_contracts)
                .is_err()
        );
    }
}
