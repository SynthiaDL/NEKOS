use super::*;
use crate::cli::repl::command::DramaAction;
use nekos::components::planning::drama::ExitKind;
use nekos::components::planning::drama::RetiredDirection;

fn fixture() -> DramaState {
    let direction: Direction = serde_json::from_value(json!({
        "direction": {
            "id":"d23", "created_turn":23, "created_at":"2026-10-19T10:35:00Z",
            "status":"active", "reason":"测试方向",
            "selections":[{
                "actor":"巧克力",
                "facet":{"id":"attention", "characters":["巧克力"], "description":"争取关注",
                    "impact":"single_or_multi_beat"},
                "realization":{"scale":"multi_beat", "required":true, "relation":"interaction",
                    "counterpart":"嘉祥", "player_dependent":true},
                "characterization":{"id":"c1", "characterization":"主动展示刚完成的工作"}
            }],
            "evidence":[{"actor":"巧克力", "facet_id":"attention", "realized":true, "turn":24}]
        }
    }))
    .unwrap();
    let mut s = DramaState::default();
    s.directions.push(direction);
    s.creative.last_setup_turn = Some(24);
    s.creative.hooks.push(
        serde_json::from_value(json!({
            "id":"h08", "detail":"留在桌上的便签", "earliest_time":null,
            "status":"established", "evidence":[{"turn":24}],
            "ready_since":null, "payoff_backoff_until_turn":null, "payoff_miss_count":0,
            "created_turn":24, "created_at":"2026-10-19T10:40:00Z"
        }))
        .unwrap(),
    );
    s.last_trace = Some(
        json!({"turn":24, "pressure_before":2.0, "pressure_after":0.0,
            "cooldown_before":0, "cooldown_after":2, "probability":0.8, "roll":0.2,
            "realizations":s.directions[0].core.selections,
            "casting":{"draws":[{"actors":["巧克力"], "actor_weights":[1000], "actor_roll":42}]},
            "filtered_eligibility":[{"actor":"香草", "exclusions":["quiet"]}]
        }),
    );
    s
}

#[test]
fn summary_separates_plans_and_hooks_without_dumping_configuration() {
    let s = fixture();
    let text = format(Some(&s), 24, None).unwrap();
    for expected in [
        "已提交 24 轮",
        "当前创作方向（1）",
        "d23：进行中 · 已提交 2 轮",
        "巧克力 / attention",
        "争取关注",
        "主动展示刚完成的工作",
        "第 24 轮",
        "活跃伏笔数：1",
        "上次伏笔扫描轮次：第 24 轮",
        "h08：已成立 · 第 24 轮（2026-10-19T10:40:00Z）",
        "留在桌上的便签",
    ] {
        assert!(text.contains(expected), "missing {expected}: {text}");
    }
    for hidden in [
        "profiles",
        "人物权重",
        "筛选后资格",
        "established_interaction",
        "实际事件",
    ] {
        assert!(!text.contains(hidden), "summary exposed {hidden}");
    }
}

#[test]
fn draw_uses_saved_turn_and_explains_success_failure_and_missing_data() {
    let mut s = fixture();
    let text = format(Some(&s), 25, Some(&DramaAction::Draw)).unwrap();
    for expected in [
        "第 24 轮 · 已提交",
        "当前已提交第 25 轮",
        "已选中表现",
        "人物权重",
        "1000",
        "人物骰点",
        "排除项：quiet",
        "最终选中表现",
    ] {
        assert!(text.contains(expected), "missing {expected}: {text}");
    }
    s.last_trace = Some(json!({"turn":25, "skip":"cooldown"}));
    let text = format(Some(&s), 25, Some(&DramaAction::Draw)).unwrap();
    assert!(text.contains("第 25 轮 · 已提交"));
    assert!(text.contains("跳过常规抽选（冷却中）"));
    assert!(text.contains("压力（之前）：未记录"));
    assert!(!text.contains("已选中表现"));
    s.last_trace = Some(json!({"turn":25, "roll":0.9, "probability":0.2}));
    assert!(draw(&s, 25, true).contains("概率未触发"));
    s.last_trace = Some(json!({"casting":{}}));
    let text = draw(&s, 25, true);
    assert!(text.contains("轮次未记录"));
    assert!(text.contains("结果：未记录"));
    s.last_trace = None;
    assert!(draw(&s, 25, true).contains("暂无抽选记录"));
}

#[test]
fn history_is_reverse_chronological_and_ids_resolve_all_record_types() {
    let mut s = fixture();
    for (id, turn) in [("old", 20), ("recent", 23)] {
        let mut d = s.directions[0].clone();
        d.core.id = id.into();
        s.ended.push(RetiredDirection {
            direction: d,
            exit: ExitKind::Completed,
            turn,
            reason: "表现已完成".into(),
        });
    }
    let text = history(&s).unwrap();
    assert!(text.find("recent").unwrap() < text.find("old").unwrap());
    assert!(text.contains("证据"));
    assert!(text.contains("退出类型：完成"));
    for (id, expected) in [
        ("d23", "表现规模限制"),
        ("recent", "表现已完成"),
        ("h08", "留在桌上的便签"),
    ] {
        assert!(detail(&s, id).unwrap().contains(expected));
    }
    assert!(detail(&s, "d2").unwrap().contains(USAGE));
    assert!(detail(&s, "draw extra").unwrap().contains(USAGE));
}

#[test]
fn json_keeps_original_structure_and_unrealized_calculation() {
    let mut s = fixture();
    let value: Value =
        serde_json::from_str(&format(Some(&s), 24, Some(&DramaAction::Json)).unwrap()).unwrap();
    assert_eq!(value["drama"], serde_json::to_value(&s).unwrap());
    assert_eq!(
        value["direction_debug"],
        json!([{"id":"d23", "committed_rounds":2, "unrealized":[]}])
    );
    s.directions[0].core.evidence.clear();
    let value: Value =
        serde_json::from_str(&format(Some(&s), 24, Some(&DramaAction::Json)).unwrap()).unwrap();
    assert_eq!(
        value["direction_debug"][0]["unrealized"],
        json!(s.directions[0].core.selections)
    );
}

#[test]
fn disabled_and_empty_states_and_long_text_are_readable() {
    for view in [
        None,
        Some(DramaAction::Draw),
        Some(DramaAction::History),
        Some(DramaAction::Json),
        Some(DramaAction::Show("unknown".into())),
    ] {
        assert_eq!(format(None, 0, view.as_ref()).unwrap(), "Drama 未启用");
    }
    let s = DramaState::default();
    assert!(format(Some(&s), 0, None).unwrap().contains("方向：无"));
    assert!(history(&s).unwrap().contains("历史：无"));
    let mut out = String::new();
    field(&mut out, "说明", &"长内容".repeat(80), 1);
    assert!(out.lines().count() > 2);
    assert!(out.lines().skip(1).all(|line| line.starts_with("    ")));
}

#[test]
fn invalidated_hook_renders_chinese_in_summary_and_detail() {
    let mut s = fixture();
    s.creative.hooks.push(
        serde_json::from_value(json!({
            "id":"h09", "detail":"十二点前叫醒午睡的香草", "earliest_time":null,
            "status":"invalidated", "evidence":[{"turn":18}],
            "ready_since":null, "payoff_backoff_until_turn":null, "payoff_miss_count":0,
            "created_turn":18, "created_at":"2026-10-19T09:00:00Z"
        }))
        .unwrap(),
    );
    let text = format(Some(&s), 24, None).unwrap();
    assert!(text.contains("活跃伏笔数：1"), "{text}");
    assert!(text.contains("已失效：1"), "{text}");
    assert!(!text.contains("h09：已失效"), "{text}");
    let shown = detail(&s, "h09").unwrap();
    assert!(shown.contains("状态：已失效"), "{shown}");
    assert!(shown.contains("创建时间：2026-10-19T09:00:00Z"), "{shown}");
    assert!(shown.contains("十二点前叫醒午睡的香草"), "{shown}");
}

#[test]
fn wish_summary_and_detail_render_in_chinese() {
    use nekos::components::planning::drama::events::{
        CharacterWish, SelectedWish, WishStatus, WishSurfaceMode,
    };
    let mut s = DramaState::default();
    s.creative.wish_pressure = 4.5;
    s.creative.wish_cooldown_remaining = 1;
    s.creative.last_wish_generation_turn = Some(3);
    s.creative.wishes.push(CharacterWish {
        id: "wish_3_1".into(),
        owner: "桂".into(),
        facet_id: "cinnamon_1".into(),
        preferred_partner: Some("巧克力".into()),
        wish: "想拉巧克力玩蒙眼猜味小游戏".into(),
        origin_turn: 3,
        status: WishStatus::Surfaced,
        surfaced_turn: Some(4),
        unperformed_attempts: 0,
        closed_reason: None,
    });
    s.creative.selected_wish = Some(SelectedWish {
        wish_id: "wish_3_1".into(),
        surface_mode: WishSurfaceMode::ActNow,
    });
    let text = format(Some(&s), 4, None).unwrap();
    assert!(text.contains("待机人物愿望"), "{text}");
    assert!(text.contains("愿望压力：4.50"), "{text}");
    assert!(text.contains("立即实行"), "{text}");
    assert!(text.contains("想拉巧克力玩蒙眼猜味小游戏"), "{text}");
    let shown = detail(&s, "wish_3_1").unwrap();
    assert!(shown.contains("发起人物：桂"), "{shown}");
    assert!(shown.contains("状态：已浮现"), "{shown}");
}

#[test]
fn reactive_comedy_foreground_filter_skips_render_in_chinese() {
    for (skip, expected) in [
        ("interaction_target_offscreen", "直接互动对象已离屏"),
        ("scene_transition", "本轮发生转场或跳时"),
    ] {
        let mut s = DramaState::default();
        s.last_trace = Some(serde_json::json!({
            "turn": 338,
            "reactive_comedy": {
                "turn_tone": { "tone_category": "riffable", "interaction_targets": [] },
                "probability": 1.0,
                "triggered": false,
                "skip": skip
            }
        }));
        let shown = format(Some(&s), 338, Some(&DramaAction::Draw)).unwrap();
        assert!(shown.contains(expected), "{shown}");
    }
}

#[test]
fn continuation_summary_explains_the_local_writer_decision() {
    for (mode, phrase) in [
        ("advance", "主动加码"),
        ("player_led", "主控主动接梗"),
        ("closing_only", "仅收尾或放下"),
    ] {
        let raw = serde_json::json!({
            "last_trace":{"turn":4,"plot":"comedy_escalation"},
            "creative":{"opening_trace":{"continuation_mode":mode}}
        });
        let summary = super::draw_attempt_summary(&raw).unwrap();
        assert!(summary.contains(phrase), "{summary}");
    }
}

#[test]
fn motive_draw_explains_skips_in_attempt_and_committed_views() {
    for (outcome, expected) in [
        ("probability_miss", "概率骰点未命中"),
        ("no_candidates", "没有符合条件的伏笔"),
    ] {
        let mut s = DramaState::default();
        let trace = json!({"turn": 3,"motive_draw": {"outcome": outcome, "roll": 0.125}});
        s.last_trace = Some(trace.clone());
        for summary in [
            draw_attempt_summary(&trace).unwrap(),
            format(Some(&s), 3, Some(&DramaAction::Draw)).unwrap(),
        ] {
            assert!(
                summary.contains(expected) && summary.contains("0.125"),
                "{summary}"
            );
        }
    }
}

#[test]
fn facet_comedy_opening_trace_renders_in_attempt_and_committed_draw_views() {
    let mut s = DramaState::default();
    let trace = json!({"turn": 75, "plot": "facet_comedy"});
    let opening = json!({
        "phase": "facet_comedy",
        "facet_comedy": {
            "enabled": true,
            "probability": 0.25,
            "requested": true,
            "facets": [{"actor": "桂", "facet_id": "cinnamon_3", "eligible": true, "roll": 0.09, "requested": true}]
        }
    });
    s.last_trace = Some(trace.clone());
    s.creative.opening_trace = Some(opening.clone());
    let attempt_raw = json!({"last_trace": trace, "creative": {"opening_trace": opening}});
    for summary in [
        draw_attempt_summary(&attempt_raw).unwrap(),
        format(Some(&s), 75, Some(&DramaAction::Draw)).unwrap(),
    ] {
        assert!(summary.contains("侧面喜剧抽签"), "{summary}");
        assert!(summary.contains("cinnamon_3"), "{summary}");
        assert!(summary.contains("0.09"), "{summary}");
    }
}
