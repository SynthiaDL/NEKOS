use nekos::components::planning::drama::events::Opening;

#[test]
fn payoff_accepts_tea_care_initiator_without_a_facet_draw_and_checks_participants() {
    let foreground = vec!["红豆".into(), "嘉祥".into()];
    let mut opening = Opening {
        beginning: "红豆拿起煎茶壶，询问嘉祥要不要续杯。".into(),
        new_details: vec![],
        actors: foreground.clone(),
        selection_actors: vec!["红豆".into()],
        unresolved: "嘉祥是否需要续茶".into(),
    };
    assert!(opening.validate_payoff(&foreground));
    assert!(!opening.validate(&foreground, &[]));
    assert!(opening.validate(&foreground, &["红豆".into()]));
    opening.selection_actors.push("红豆".into());
    assert!(!opening.validate_payoff(&foreground));
    opening.selection_actors = vec!["时雨".into()];
    assert!(!opening.validate_payoff(&foreground));
    opening.actors.push("时雨".into());
    assert!(!opening.validate_payoff(&foreground));
    opening.actors = foreground.clone();
    opening.selection_actors.clear();
    assert!(opening.validate_payoff(&foreground));
    opening.unresolved.clear();
    assert!(!opening.validate_payoff(&foreground));
}
