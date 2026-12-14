use super::*;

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
fn escalation_rejects_recasting_and_new_premise() {
    let foreground = vec!["甲".to_owned(), "乙".to_owned()];
    let mut opening = ComedyOpening {
        mode: ComedyBeatMode::Closing,
        buildup: "铺垫".into(),
        punch: "反转".into(),
        aftershock: None,
        actors: vec!["甲".into()],
        selection_actors: vec![],
        unresolved: None,
        gag_premise: None,
    };
    let valid = |v: &ComedyOpening| {
        valid_escalation_opening(v, ComedyBeatMode::Closing, &foreground, "主控")
    };
    assert!(valid(&opening));
    opening.gag_premise = Some("新前提".into());
    assert!(!valid(&opening));
    opening.gag_premise = None;
    opening.actors = vec!["场外".into()];
    assert!(!valid(&opening));
    opening.actors = vec!["甲".into()];
    opening.selection_actors = vec!["甲".into()];
    assert!(!valid(&opening));
}
