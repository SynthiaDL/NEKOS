use super::*;
use crate::components::planning::drama::events::{ComedyOpening, ComedyOpenings, Openings};

fn sample_opening(buildup: &str) -> ComedyOpening {
    ComedyOpening {
        mode: ComedyBeatMode::Closing,
        buildup: buildup.into(),
        punch: "这可是头等大事。".into(),
        aftershock: Some("香草冷静吐槽拆穿".into()),
        actors: vec!["巧克力".into(), "香草".into()],
        selection_actors: vec!["巧克力".into()],
        unresolved: None,
        gag_premise: None,
    }
}

#[test]
fn payoff_accepts_zero_to_limit_and_preserves_candidate_filtering() {
    use crate::components::planning::drama::events::Opening;
    use nekos_inference::types::SchemaValue;

    let constraints = OpeningConstraints {
        foreground: vec!["香草".into(), "嘉祥".into()],
        required: vec![],
        counterparts: vec![],
    };
    let opening = |index| Opening {
        cue: format!("切入 {index}"),
        actors: vec!["香草".into()],
        selection_actors: vec!["香草".into()],
    };
    let schema = Openings::schema(5).unwrap();
    for count in [0, 1, 3, 5] {
        let result = Openings::new((0..count).map(opening).collect());
        assert!(
            SchemaValue::new(serde_json::to_value(&result).unwrap())
                .check(&schema, "payoff")
                .is_ok()
        );
        assert_eq!(
            result.check_payoff(&constraints, 5).unwrap().indices(),
            (0..count).collect::<Vec<_>>()
        );
    }
    let excessive = Openings::new((0..6).map(opening).collect());
    assert!(
        SchemaValue::new(serde_json::to_value(&excessive).unwrap())
            .check(&schema, "payoff")
            .is_err()
    );
    assert!(excessive.check_payoff(&constraints, 5).is_err());
    let mut offscreen = opening(2);
    offscreen.actors = vec!["椰子".into()];
    offscreen.selection_actors = vec!["椰子".into()];
    let result = Openings::new(vec![opening(0), opening(0), opening(1), offscreen]);
    assert_eq!(
        result.check_payoff(&constraints, 5).unwrap().indices(),
        &[0, 2]
    );
}

#[test]
fn comedy_accepts_zero_to_candidate_count_and_deduplicates_by_buildup_and_punch() {
    let constraints = OpeningConstraints {
        foreground: vec!["巧克力".into(), "香草".into()],
        required: vec!["巧克力".into()],
        counterparts: vec!["香草".into()],
    };
    let empty = ComedyOpenings::new(vec![]);
    assert!(
        empty
            .check_comedy(&constraints, 3, true, "")
            .unwrap()
            .indices()
            .is_empty()
    );
    let two_of_three = ComedyOpenings::new(vec![
        sample_opening("a"),
        sample_opening(" a "),
        sample_opening("b"),
    ]);
    assert_eq!(
        two_of_three
            .check_comedy(&constraints, 3, true, "")
            .unwrap()
            .indices(),
        &[0, 2]
    );
    let too_many = ComedyOpenings::new(vec![
        sample_opening("a"),
        sample_opening("b"),
        sample_opening("c"),
        sample_opening("d"),
    ]);
    assert!(too_many.check_comedy(&constraints, 3, true, "").is_err());

    let mut blank = sample_opening("  ");
    assert!(!blank.validate(&constraints.foreground, &constraints.required));
    blank.buildup = "ok".into();
    blank.aftershock = Some(" ".into());
    assert!(!blank.validate(&constraints.foreground, &constraints.required));
    blank.aftershock = None;
    assert!(blank.validate(&constraints.foreground, &constraints.required));
}

#[test]
fn comedy_beat_text_rejects_action_markers_and_player_speaker_prefix_while_allowing_beat_colons() {
    assert!(valid_comedy_beat_text(
        "香草补了一句：按时雨的蓝图得铺成全家大通铺。",
        "嘉祥"
    ));
    assert!(valid_comedy_beat_text(
        "香草宣布这是关乎全家生死存亡的紧急床铺危机",
        "嘉祥"
    ));
    assert!(!valid_comedy_beat_text("嘉祥：我才没有", "嘉祥"));
    assert!(!valid_comedy_beat_text("嘉祥: 我才没有", "嘉祥"));
    assert!(!valid_comedy_beat_text("*推了推眼镜* 这不科学", "嘉祥"));
    assert!(!valid_comedy_beat_text("   ", "嘉祥"));
}

#[test]
fn dual_mode_initiation_and_reactive_validation_enforce_mode_gag_premise_alignment() {
    let constraints = OpeningConstraints {
        foreground: vec!["巧克力".into(), "香草".into(), "嘉祥".into()],
        required: vec!["巧克力".into()],
        counterparts: vec!["香草".into()],
    };
    let mut volley_without_premise = sample_opening("a");
    volley_without_premise.mode = ComedyBeatMode::Volley;
    volley_without_premise.unresolved = Some("香草如何回应".into());
    let mut closing_with_premise = sample_opening("b");
    closing_with_premise.gag_premise = Some("连续梗".into());
    let mut valid_volley = sample_opening("c");
    valid_volley.mode = ComedyBeatMode::Volley;
    valid_volley.unresolved = Some("香草如何回应".into());
    valid_volley.gag_premise = Some("连续梗".into());

    let mixed = ComedyOpenings::new(vec![
        volley_without_premise,
        closing_with_premise,
        valid_volley,
    ]);
    assert_eq!(
        mixed
            .check_comedy(&constraints, 3, true, "")
            .unwrap()
            .indices(),
        &[2]
    );

    let mut reactive_closing = sample_opening("r1");
    reactive_closing.selection_actors.clear();
    let mut reactive_volley = sample_opening("r2");
    reactive_volley.selection_actors.clear();
    reactive_volley.mode = ComedyBeatMode::Volley;
    reactive_volley.unresolved = Some("香草怎么接招".into());
    reactive_volley.gag_premise = Some("续接梗".into());
    let mut reactive_bad_prefix = sample_opening("r3");
    reactive_bad_prefix.selection_actors.clear();
    reactive_bad_prefix.punch = "嘉祥：抢话了".into();
    let reactive =
        ComedyOpenings::new(vec![reactive_closing, reactive_volley, reactive_bad_prefix]);
    assert_eq!(
        reactive
            .check_reactive(&constraints.foreground, "嘉祥", 3)
            .unwrap()
            .indices(),
        &[0, 1]
    );
}
