use super::*;
const NOW: &str = "2026-10-01T08:00:00Z";
fn update() -> BackgroundUpdate {
    BackgroundUpdate {
        target_time: NOW.into(),
        foreground: vec!["a".into()],
        updates: vec![BackgroundAction {
            actor: "b".into(),
            location: "卧室".into(),
            action: "睡觉".into(),
        }],
        visible: vec![],
        offscreen_exits: vec![],
    }
}
fn cast() -> Vec<String> {
    vec!["a".into(), "b".into(), "player".into()]
}
#[test]
fn sparse_updates_author_changes_without_waiting_for_foreground_prose() {
    let state = BackgroundState::default()
        .apply(&update(), &cast(), "player", NOW)
        .unwrap();
    let mut u = update();
    u.updates.clear();
    assert_eq!(state.apply(&u, &cast(), "player", NOW).unwrap(), state);
    u.updates.push(BackgroundAction {
        actor: "b".into(),
        location: "卧室".into(),
        action: "醒来，收好被子后挑选今天想穿的衣服".into(),
    });
    let next = state.apply(&u, &cast(), "player", NOW).unwrap();
    assert!(next.actors["b"].action.contains("醒来"));
    assert_eq!(state.actors["b"].action, "睡觉");
}
#[test]
fn arrival_requires_perception_and_removes_offscreen_state() {
    let state = BackgroundState::default()
        .apply(&update(), &cast(), "player", NOW)
        .unwrap();
    let mut u = update();
    u.updates.clear();
    u.foreground.push("b".into());
    let err = state.apply(&u, &cast(), "player", NOW).unwrap_err();
    assert!(
        err.to_string()
            .contains("moved from offscreen background.actors into foreground")
    );
    assert!(err.to_string().contains("\"b\""));
    u.visible.push(Perceptible {
        actor: "b".into(),
        observation: "走进起居室".into(),
        perception_basis: "玩家可以看见门口".into(),
    });
    assert!(
        state
            .apply(&u, &cast(), "player", NOW)
            .unwrap()
            .actors
            .is_empty()
    );
}
#[test]
fn departure_requires_visible_or_offscreen_exit_and_validates_exit_entries() {
    let state = BackgroundState::default()
        .apply(&update(), &cast(), "player", NOW)
        .unwrap();
    let exit_action = BackgroundAction {
        actor: "a".into(),
        location: "厨房".into(),
        action: "准备点心".into(),
    };
    let base_exit = || BackgroundUpdate {
        target_time: NOW.into(),
        foreground: vec![],
        updates: vec![exit_action.clone()],
        visible: vec![],
        offscreen_exits: vec![],
    };

    // Silent foreground -> background exit on normal turn is rejected.
    let err = state.apply(&base_exit(), &cast(), "player", NOW).unwrap_err();
    assert!(
        err.to_string()
            .contains("moved from foreground into background.actors without an exit record")
    );
    assert!(err.to_string().contains("\"a\""));

    // Perceptible current-turn departure via `visible` succeeds.
    let mut via_visible = base_exit();
    via_visible.visible.push(Perceptible {
        actor: "a".into(),
        observation: "转身走向厨房准备点心".into(),
        perception_basis: "起居室可直接看见她离开".into(),
    });
    let next_visible = state.apply(&via_visible, &cast(), "player", NOW).unwrap();
    assert!(next_visible.foreground.is_empty());
    assert_eq!(next_visible.actors["a"].location, "厨房");

    // Non-visible exit via `offscreen_exits` succeeds for both PlayerLeft and LeftInPriorTurn.
    for reason in [
        OffscreenExitReason::PlayerLeft,
        OffscreenExitReason::LeftInPriorTurn,
    ] {
        let mut via_offscreen = base_exit();
        via_offscreen.offscreen_exits.push(OffscreenExit {
            actor: "a".into(),
            reason,
            basis: "上一轮正文已写她离开，或玩家离开原房间".into(),
        });
        let next = state.apply(&via_offscreen, &cast(), "player", NOW).unwrap();
        assert!(next.foreground.is_empty());
        assert_eq!(next.actors["a"].location, "厨房");
    }

    // Overlap between `visible` and `offscreen_exits` is rejected.
    let mut overlap = via_visible.clone();
    overlap.offscreen_exits.push(OffscreenExit {
        actor: "a".into(),
        reason: OffscreenExitReason::LeftInPriorTurn,
        basis: "重复登记".into(),
    });
    assert!(state.apply(&overlap, &cast(), "player", NOW).is_err());

    // Blank basis is rejected.
    let mut blank_basis = base_exit();
    blank_basis.offscreen_exits.push(OffscreenExit {
        actor: "a".into(),
        reason: OffscreenExitReason::PlayerLeft,
        basis: "   ".into(),
    });
    assert!(state.apply(&blank_basis, &cast(), "player", NOW).is_err());

    // Actor already offscreen (not in previous foreground) cannot be listed in `offscreen_exits`.
    let mut not_prev_fg = update();
    not_prev_fg.updates.clear();
    not_prev_fg.offscreen_exits.push(OffscreenExit {
        actor: "b".into(),
        reason: OffscreenExitReason::LeftInPriorTurn,
        basis: "b 本就不在前台".into(),
    });
    assert!(state.apply(&not_prev_fg, &cast(), "player", NOW).is_err());

    // Actor remaining in foreground cannot be listed in `offscreen_exits`.
    let mut still_fg = update();
    still_fg.updates.clear();
    still_fg.offscreen_exits.push(OffscreenExit {
        actor: "a".into(),
        reason: OffscreenExitReason::PlayerLeft,
        basis: "a 仍在前台".into(),
    });
    assert!(state.apply(&still_fg, &cast(), "player", NOW).is_err());

    // Duplicate actor in `offscreen_exits` is rejected.
    let mut duplicate = base_exit();
    duplicate.offscreen_exits.push(OffscreenExit {
        actor: "a".into(),
        reason: OffscreenExitReason::PlayerLeft,
        basis: "玩家离开".into(),
    });
    duplicate.offscreen_exits.push(OffscreenExit {
        actor: "a".into(),
        reason: OffscreenExitReason::PlayerLeft,
        basis: "重复".into(),
    });
    assert!(state.apply(&duplicate, &cast(), "player", NOW).is_err());

    // Time-jump turn does not require `visible` or `offscreen_exits` for foreground -> background.
    let jump_update = BackgroundUpdate {
        target_time: "2026-10-01T09:00:00Z".into(),
        foreground: vec![],
        updates: vec![
            exit_action,
            BackgroundAction {
                actor: "b".into(),
                location: "卧室".into(),
                action: "刚睡醒".into(),
            },
        ],
        visible: vec![],
        offscreen_exits: vec![],
    };
    let jumped = state.apply(&jump_update, &cast(), "player", NOW).unwrap();
    assert!(jumped.foreground.is_empty());
    assert_eq!(jumped.actors.len(), 2);
}
#[test]
fn jump_requires_endpoint_coverage_not_replayed_intermediate_events() {
    let state = BackgroundState::default()
        .apply(&update(), &cast(), "player", NOW)
        .unwrap();
    let mut u = update();
    u.target_time = "2026-10-02T08:00:00Z".into();
    u.updates.clear();
    assert!(state.apply(&u, &cast(), "player", NOW).is_err());
    u.updates.push(BackgroundAction {
        actor: "b".into(),
        location: "厨房".into(),
        action: "正在烤面包".into(),
    });
    let next = state.apply(&u, &cast(), "player", NOW).unwrap();
    assert_eq!(next.actors.len(), 1);
    assert_eq!(next.actors["b"].action, "正在烤面包");
    u.foreground.push("player".into());
    assert!(state.apply(&u, &cast(), "player", NOW).is_err());
}
#[test]
fn offscreen_timing_tracks_stint_trajectory_deduplicates_echoes_and_resets_on_reentry_or_jump() {
    let t0 = "2026-10-01T08:00:00Z";
    let t1 = "2026-10-01T08:05:00Z";
    let t2 = "2026-10-01T08:12:00Z";
    let t3 = "2026-10-01T08:15:00Z";
    let t4 = "2026-10-01T08:20:00Z";
    let t5 = "2026-10-01T09:30:00Z";

    // Initial placement sets offscreen_since == updated_at and empty prior_updates.
    let s0 = BackgroundState::default()
        .apply(&update(), &cast(), "player", t0)
        .unwrap();
    assert_eq!(s0.actors["b"].offscreen_since, t0);
    assert_eq!(s0.actors["b"].updated_at, t0);
    assert!(s0.actors["b"].prior_updates.is_empty());

    // Identical (location, action) echo must not reset updated_at or push duplicate history.
    let echo = BackgroundUpdate {
        target_time: t1.into(),
        foreground: vec!["a".into()],
        updates: vec![BackgroundAction {
            actor: "b".into(),
            location: "卧室".into(),
            action: "睡觉".into(),
        }],
        visible: vec![],
        offscreen_exits: vec![],
    };
    let s1 = s0.apply(&echo, &cast(), "player", t1).unwrap();
    assert_eq!(s1.actors["b"].offscreen_since, t0);
    assert_eq!(s1.actors["b"].updated_at, t0);
    assert!(s1.actors["b"].prior_updates.is_empty());

    // Real change archives previous (at, location, action) into prior_updates.
    let move1 = BackgroundUpdate {
        target_time: t2.into(),
        foreground: vec!["a".into()],
        updates: vec![BackgroundAction {
            actor: "b".into(),
            location: "走廊".into(),
            action: "走向厨房".into(),
        }],
        visible: vec![],
        offscreen_exits: vec![],
    };
    let s2 = s1.apply(&move1, &cast(), "player", t2).unwrap();
    assert_eq!(s2.actors["b"].offscreen_since, t0);
    assert_eq!(s2.actors["b"].updated_at, t2);
    assert_eq!(
        s2.actors["b"].prior_updates,
        vec![BackgroundUpdateRecord {
            at: t0.into(),
            location: "卧室".into(),
            action: "睡觉".into(),
        }]
    );

    // View separation: review view strips timing/history; planning_view includes them (and omits empty prior_updates).
    let review_json = serde_json::to_value(s2.view()).unwrap();
    assert!(review_json["actors"]["b"].get("offscreen_since").is_none());
    assert!(review_json["actors"]["b"].get("updated_at").is_none());
    assert!(review_json["actors"]["b"].get("prior_updates").is_none());
    let planning_json = serde_json::to_value(s2.planning_view()).unwrap();
    assert_eq!(planning_json["actors"]["b"]["offscreen_since"], t0);
    assert_eq!(planning_json["actors"]["b"]["updated_at"], t2);
    assert_eq!(
        planning_json["actors"]["b"]["prior_updates"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let initial_planning_json = serde_json::to_value(s0.planning_view()).unwrap();
    assert!(
        initial_planning_json["actors"]["b"]
            .get("prior_updates")
            .is_none()
    );

    // Entering foreground drops offscreen stint; later exit starts a fresh stint.
    let enter_fg = BackgroundUpdate {
        target_time: t3.into(),
        foreground: vec!["a".into(), "b".into()],
        updates: vec![],
        visible: vec![Perceptible {
            actor: "b".into(),
            observation: "走进起居室".into(),
            perception_basis: "客厅门口可见".into(),
        }],
        offscreen_exits: vec![],
    };
    let s3 = s2.apply(&enter_fg, &cast(), "player", t3).unwrap();
    assert!(s3.actors.is_empty());

    let leave_fg = BackgroundUpdate {
        target_time: t4.into(),
        foreground: vec!["a".into()],
        updates: vec![BackgroundAction {
            actor: "b".into(),
            location: "院子".into(),
            action: "浇花".into(),
        }],
        visible: vec![Perceptible {
            actor: "b".into(),
            observation: "出门去院子浇花".into(),
            perception_basis: "当面可见".into(),
        }],
        offscreen_exits: vec![],
    };
    let s4 = s3.apply(&leave_fg, &cast(), "player", t4).unwrap();
    assert_eq!(s4.actors["b"].offscreen_since, t4);
    assert_eq!(s4.actors["b"].updated_at, t4);
    assert!(s4.actors["b"].prior_updates.is_empty());

    // Time jump resets offscreen_since, updated_at, and clears prior_updates.
    let jump = BackgroundUpdate {
        target_time: t5.into(),
        foreground: vec!["a".into()],
        updates: vec![BackgroundAction {
            actor: "b".into(),
            location: "厨房".into(),
            action: "准备早茶".into(),
        }],
        visible: vec![],
        offscreen_exits: vec![],
    };
    let s5 = s2.apply(&jump, &cast(), "player", t2).unwrap();
    assert_eq!(s5.actors["b"].offscreen_since, t5);
    assert_eq!(s5.actors["b"].updated_at, t5);
    assert!(s5.actors["b"].prior_updates.is_empty());
}

#[test]
fn pair_in_scene_handles_player_and_offscreen_counterparts() {
    let state = BackgroundState {
        actors: BTreeMap::new(),
        foreground: vec!["a".into(), "c".into()],
    };
    assert!(state.has_pair_in_scene("player", "a", "player"));
    assert!(state.has_pair_in_scene("player", "a", "c"));
    assert!(!state.has_pair_in_scene("player", "a", "b"));
    assert!(!state.has_pair_in_scene("player", "b", "player"));
}
#[test]
fn background_state_rejects_unknown_fields() {
    let valid = serde_json::json!({"actors": {}, "foreground": []});
    assert!(serde_json::from_value::<BackgroundState>(valid).is_ok());
    let invalid = serde_json::json!({"actors": {}, "foreground": [], "extra": 1});
    assert!(serde_json::from_value::<BackgroundState>(invalid).is_err());
}
