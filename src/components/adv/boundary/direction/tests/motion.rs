use super::*;

fn m(p: usize, op: &str, who: &str, to: &str, evidence: &str) -> Value {
    let mut v = step(p, op, who, evidence);
    v["to"] = json!(to);
    v
}

fn sided(p: usize, op: &str, who: &str, to: Option<&str>, side: &str, evidence: &str) -> Value {
    json!({
        "p": p,
        "op": op,
        "who": who,
        "to": to,
        "side": side,
        "evidence": evidence,
    })
}

fn run(lines: &[&str], shots: Value, moves: Value) -> Result<Value, DirectionError> {
    let mut value = json!({"actions": [], "expressions": []});
    value["shots"] = shots;
    value["moves"] = moves;
    decide(&task(lines), value)
}

fn check_record(lines: &[&str], frames: &Value) -> Result<(), &'static str> {
    let record: Record = serde_json::from_value(json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": frames,
    }))
    .unwrap();
    record.check(&catalog().cast, 0, &task(lines).pages)
}

#[test]
fn swap_and_join_keep_new_marks_across_gestures_and_inserts() {
    let f = run(
        &[
            "合影", "互换", "靠近", "俯身", "切走", "回来", "直起", "鞠躬",
        ],
        json!([
            {"p": 1, "cast": ["枫", "桂", "香草"]},
            {"p": 5, "cast": ["巧克力"]},
            {"p": 6, "cast": ["枫", "桂", "香草"]}
        ]),
        json!([
            m(2, "swap", "枫", "桂", "互换"),
            m(3, "join", "枫", "香草", "靠近"),
            m(4, "lean_hold", "桂", "物件", "俯身"),
            step(7, "straighten", "桂", "直起"),
            m(8, "bow", "桂", "玩家", "鞠躬")
        ]),
    )
    .unwrap();
    assert_eq!(f[1]["actors"][0]["id"], "cinnamon");
    assert_eq!(f[1]["actors"][1]["id"], "maple");
    assert_eq!(f[0]["actors"][2], f[2]["actors"][2]);
    assert_ne!(f[1]["actors"][1]["x"], f[2]["actors"][1]["x"]);
    assert_eq!(f[2]["actors"], f[5]["actors"]);
    assert_eq!(f[2]["actors"], f[7]["actors"]);
    assert_eq!(
        f[5]["staging"]["state"]["leaning"],
        json!([{"id": "cinnamon", "dir": 1}])
    );
    assert_eq!(f[6]["staging"]["state"]["leaning"], json!([]));
}

#[test]
fn distance_is_independent_and_only_existing_returns_bind() {
    let f = run(
        &[
            "两人",
            "我走近",
            "她走近",
            "转头",
            "我退回",
            "她退回",
            "转回",
        ],
        json!([{"p": 1, "cast": ["巧克力", "香草"]}]),
        json!([
            m(2, "toward", "玩家", "巧克力", "我走近"),
            m(3, "toward", "香草", "玩家", "她走近"),
            m(4, "turn", "玩家", "香草", "转头"),
            step(5, "back", "玩家", "我退回"),
            step(6, "back", "香草", "她退回"),
            m(7, "turn_back", "玩家", "香草", "转回")
        ]),
    )
    .unwrap();
    assert_eq!(f[3]["staging"]["state"]["pan"], -8);
    assert_eq!(f[4]["staging"]["state"]["nearPlayer"], json!(["vanilla"]));
    assert_eq!(f[4]["staging"]["moves"][0]["to"], "chocola");
    assert_eq!(f[5]["staging"]["moves"][0]["to"], "玩家");
    assert_eq!(f[6]["staging"]["state"], f[0]["staging"]["state"]);
    let mut next = task(&["继续"]);
    next.previous = serde_json::from_value(f[3].clone()).unwrap();
    assert_eq!(
        next.payload(&[])["state"],
        json!({"playerNear": "巧克力", "nearPlayer": ["香草"], "facing": "香草", "leaning": []})
    );
    let kept = accept(&next, json!([])).unwrap();
    assert_eq!(kept[0]["staging"]["state"], f[3]["staging"]["state"]);
    assert_eq!(kept[0]["staging"]["moves"], json!([]));
}

#[test]
fn exchange_and_shared_evidence_survive_replay() {
    let lines = ["合影", "枫走出，双子一起进来", "原地"];
    let f = run(
        &lines,
        json!([
            {"p": 1, "cast": ["枫", "桂"]},
            {"p": 2, "cast": ["桂", "巧克力", "香草"]}
        ]),
        json!([
            step(2, "exit", "枫", "枫走出"),
            step(2, "enter", "巧克力", "双子一起进来"),
            step(2, "enter", "香草", "双子一起进来")
        ]),
    )
    .unwrap();
    assert_eq!(f[1]["cue"], "exchange");
    assert_eq!(f[1]["actors"], f[2]["actors"]);
    check_record(&lines, &f).unwrap();
    for (path, bad) in [
        ("/1/staging/moves/0/evidence", json!("不存在")),
        ("/1/staging/moves/0/who", json!("vanilla")),
        ("/1/staging/start/pan", json!(8)),
        (
            "/1/staging/state/leaning",
            json!([{"id": "maple", "dir": 1}]),
        ),
        (
            "/0/staging/start/leaning",
            json!([{"id": "maple", "dir": 0}]),
        ),
        (
            "/0/staging/start/leaning",
            json!([{"id": "maple", "dir": 2}]),
        ),
        (
            "/0/staging/start/leaning",
            json!([{"id": "maple", "dir": 1}, {"id": "maple", "dir": -1}]),
        ),
        ("/1/staging/lens", json!(0)),
        ("/1/staging/before", json!([])),
    ] {
        let mut wrong = f.clone();
        *wrong.pointer_mut(path).unwrap() = bad;
        assert!(check_record(&lines, &wrong).is_err(), "{path}");
    }
}

#[test]
fn invalid_anchors_participants_and_paths_are_rejected() {
    let shots = json!([{"p": 1, "cast": ["枫", "桂"]}]);
    for moves in [
        json!([step(1, "enter", "枫", "走")]),
        json!([step(1, "enter", "枫", "别页")]),
        json!([step(1, "exit", "枫", "走近")]),
        json!([
            step(1, "enter", "枫", "走近"),
            m(1, "toward", "枫", "玩家", "走近我")
        ]),
        json!([m(1, "swap", "枫", "桂", "走近")]),
        json!([m(1, "join", "桂", "桂", "走近")]),
        json!([m(1, "join_before", "桂", "枫", "走近")]),
        json!([m(1, "back", "桂", "玩家", "走近")]),
        json!([m(1, "turn", "桂", "枫", "走近")]),
        json!([step(1, "straighten", "桂", "走近")]),
        json!([
            m(1, "toward", "玩家", "枫", "走近"),
            m(1, "back", "玩家", "桂", "走开")
        ]),
        json!([
            step(1, "enter", "枫", "走近"),
            step(1, "enter", "枫", "走开")
        ]),
    ] {
        assert!(
            run(&["走近我又走开"], shots.clone(), moves.clone()).is_err(),
            "{moves}"
        );
    }
}

#[test]
fn join_can_precede_a_cut_or_establish_a_new_pair() {
    let f = run(
        &["两人凑近", "靠过去再看别处"],
        json!([
            {"p": 1, "cast": ["枫", "桂"]},
            {"p": 2, "cast": ["香草"]}
        ]),
        json!([
            m(1, "join", "枫", "桂", "凑近"),
            m(2, "join_before", "枫", "桂", "靠过去")
        ]),
    )
    .unwrap();
    assert_eq!(f[1]["staging"]["moves"][0]["op"], "join_before");
    assert_eq!(f[1]["actors"][0]["id"], "vanilla");
}

#[test]
fn enter_toward_handles_single_step_entry_exchange_and_conflicts() {
    let lines = [
        "巧克力从左侧走来跟前",
        "巧克力退回一步",
        "巧克力离开，香草从右侧走到面前",
    ];
    let f = run(
        &lines,
        json!([
            {"p": 1, "cast": ["巧克力"]},
            {"p": 3, "cast": ["香草"]}
        ]),
        json!([
            sided(
                1,
                "enter_toward",
                "巧克力",
                Some("玩家"),
                "left",
                "从左侧走来跟前"
            ),
            step(2, "back", "巧克力", "退回一步"),
            step(3, "exit", "巧克力", "巧克力离开"),
            sided(
                3,
                "enter_toward",
                "香草",
                Some("玩家"),
                "right",
                "从右侧走到面前"
            )
        ]),
    )
    .unwrap();
    assert_eq!(f[0]["cue"], "enter");
    assert_eq!(f[0]["staging"]["state"]["nearPlayer"], json!(["chocola"]));
    assert_eq!(f[0]["staging"]["moves"][0]["op"], "enter_toward");
    assert_eq!(f[0]["staging"]["moves"][0]["side"], "left");
    assert_eq!(f[1]["staging"]["state"]["nearPlayer"], json!([]));
    assert_eq!(f[1]["staging"]["moves"][0]["to"], "玩家");
    assert_eq!(f[2]["cue"], "exchange");
    assert_eq!(f[2]["staging"]["state"]["nearPlayer"], json!(["vanilla"]));
    check_record(&lines, &f).unwrap();

    // Two explicit distinct steps (enter + toward) remain allowed when evidence does not overlap.
    let two_step = run(
        &["枫进门站定，随后向我走近"],
        json!([{"p": 1, "cast": ["枫"]}]),
        json!([
            step(1, "enter", "枫", "进门站定"),
            m(1, "toward", "枫", "玩家", "向我走近")
        ]),
    )
    .unwrap();
    assert_eq!(two_step[0]["cue"], "enter");
    assert_eq!(
        two_step[0]["staging"]["state"]["nearPlayer"],
        json!(["maple"])
    );

    // Top/bottom sides are allowed on enter_toward, while toward forbids non-auto sides.
    for side in ["top", "bottom"] {
        assert!(
            run(
                &["枫走来"],
                json!([{"p": 1, "cast": ["枫"]}]),
                json!([sided(1, "enter_toward", "枫", Some("玩家"), side, "走来")]),
            )
            .is_ok(),
            "{side}"
        );
    }
    assert!(
        run(
            &["枫走近"],
            json!([{"p": 1, "cast": ["枫"]}]),
            json!([sided(1, "toward", "枫", Some("玩家"), "left", "走近")]),
        )
        .is_err()
    );

    // Same-page conflicts and precondition violations for enter_toward are rejected.
    let shots = json!([{"p": 1, "cast": ["枫"]}]);
    for moves in [
        json!([
            step(1, "enter", "枫", "进门"),
            m(1, "enter_toward", "枫", "玩家", "走来")
        ]),
        json!([
            m(1, "enter_toward", "枫", "玩家", "进门"),
            m(1, "toward", "枫", "玩家", "走来")
        ]),
        json!([
            m(1, "enter_toward", "枫", "玩家", "进门"),
            m(1, "back", "枫", "玩家", "退开")
        ]),
        json!([m(1, "enter_toward", "玩家", "枫", "走来")]),
        json!([step(1, "enter_toward", "枫", "走来")]),
        json!([m(1, "enter_toward", "枫", "桂", "走来")]),
    ] {
        assert!(
            run(&["进门走来再退开"], shots.clone(), moves.clone()).is_err(),
            "{moves}"
        );
    }

    // Already-visible actor cannot enter_toward on the next page.
    assert!(
        run(
            &["枫在场", "枫又走近"],
            json!([{"p": 1, "cast": ["枫"]}]),
            json!([m(2, "enter_toward", "枫", "玩家", "又走近")]),
        )
        .is_err()
    );
}

#[test]
fn empty_shot_clears_all_staging_state() {
    let lines = [
        "我靠近巧克力，香草走来，转头看香草，巧克力俯身",
        "切到空房间",
        "回到两人",
    ];
    let f = run(
        &lines,
        json!([
            {"p": 1, "cast": ["巧克力", "香草"]},
            {"p": 2, "cast": []},
            {"p": 3, "cast": ["巧克力", "香草"]}
        ]),
        json!([
            m(1, "toward", "玩家", "巧克力", "靠近巧克力"),
            m(1, "toward", "香草", "玩家", "香草走来"),
            m(1, "turn", "玩家", "香草", "转头看香草"),
            m(1, "lean_hold", "巧克力", "物件", "巧克力俯身"),
            m(3, "toward", "玩家", "巧克力", "回到"),
            m(3, "lean_hold", "巧克力", "香草", "两人")
        ]),
    )
    .unwrap();
    assert_eq!(f[0]["staging"]["state"]["playerNear"], "chocola");
    assert_eq!(f[0]["staging"]["state"]["nearPlayer"], json!(["vanilla"]));
    assert_eq!(f[0]["staging"]["state"]["facing"], "vanilla");
    assert_eq!(f[0]["staging"]["state"]["pan"], -8);
    assert_eq!(
        f[0]["staging"]["state"]["leaning"],
        json!([{"id": "chocola", "dir": 1}])
    );
    assert_eq!(
        f[1]["staging"]["state"],
        json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": []})
    );
    assert_eq!(f[1]["staging"]["lens"], 0);
    assert_eq!(
        f[2]["staging"]["start"],
        json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": []})
    );
    assert_eq!(
        f[2]["staging"]["state"]["leaning"],
        json!([{"id": "chocola", "dir": 1}])
    );
    check_record(&lines, &f).unwrap();
}

#[test]
fn lean_hold_records_direction_and_projects_only_actor_names() {
    let lines = ["枫朝桂俯身，桂朝枫俯身", "插镜看香草", "切回两人"];
    let f = run(
        &lines,
        json!([
            {"p": 1, "cast": ["枫", "桂"]},
            {"p": 2, "cast": ["香草"]},
            {"p": 3, "cast": ["枫", "桂"]}
        ]),
        json!([
            m(1, "lean_hold", "枫", "桂", "枫朝桂俯身"),
            m(1, "lean_hold", "桂", "枫", "桂朝枫俯身")
        ]),
    )
    .unwrap();
    let expected = json!([{"id": "maple", "dir": 1}, {"id": "cinnamon", "dir": -1}]);
    assert_eq!(f[0]["staging"]["state"]["leaning"], expected);
    assert_eq!(f[1]["staging"]["state"]["leaning"], expected);
    assert_eq!(f[2]["staging"]["state"]["leaning"], expected);
    check_record(&lines, &f).unwrap();

    // Projection to LLM still exposes only short names, never dir.
    let mut next = task(&["继续"]);
    next.previous = serde_json::from_value(f[2].clone()).unwrap();
    assert_eq!(next.payload(&[])["state"]["leaning"], json!(["枫", "桂"]));

    // Leaning toward a non-actor object aims at center (50).
    let obj = run(
        &["桂俯身看桌"],
        json!([{"p": 1, "cast": ["枫", "桂"]}]),
        json!([m(1, "lean_hold", "桂", "物件", "俯身看桌")]),
    )
    .unwrap();
    assert_eq!(
        obj[0]["staging"]["state"]["leaning"],
        json!([{"id": "cinnamon", "dir": -1}])
    );
}

#[test]
fn pair_placement_handles_edge_turns_and_signed_gaps() {
    let single_at = |id: &str, x: u8| {
        let mut frame = Frame::empty();
        frame.set_cast(&catalog().cast, &[id]);
        frame.actors[0].x = x;
        frame
    };

    // turn == true near left edge (x = 5) falls back to pair instead of colliding.
    let mut left_edge = task(&["转头看左边进来"]);
    left_edge.previous = single_at("fraise", 5);
    let frames = decide(
        &left_edge,
        json!({
            "shots": [{"p": 1, "cast": ["时雨", "草莓"]}],
            "moves": [
                sided(1, "enter", "时雨", None, "left", "左边进来"),
                sided(1, "turn", "玩家", Some("时雨"), "left", "转头")
            ],
            "actions": [],
            "expressions": []
        }),
    )
    .unwrap();
    assert_eq!(frames[0]["actors"][0]["id"], "shigure");
    assert_eq!(frames[0]["actors"][1]["id"], "fraise");
    assert_eq!(frames[0]["actors"][0]["x"], 37);
    assert_eq!(frames[0]["actors"][1]["x"], 72);

    // turn == true near right edge (x = 95) falls back to pair instead of colliding.
    let mut right_edge = task(&["转头看右边进来"]);
    right_edge.previous = single_at("fraise", 95);
    let frames = decide(
        &right_edge,
        json!({
            "shots": [{"p": 1, "cast": ["草莓", "时雨"]}],
            "moves": [
                sided(1, "enter", "时雨", None, "right", "右边进来"),
                sided(1, "turn", "玩家", Some("时雨"), "right", "转头")
            ],
            "actions": [],
            "expressions": []
        }),
    )
    .unwrap();
    assert_eq!(frames[0]["actors"][0]["id"], "fraise");
    assert_eq!(frames[0]["actors"][1]["id"], "shigure");
    assert_eq!(frames[0]["actors"][0]["x"], 31);
    assert_eq!(frames[0]["actors"][1]["x"], 69);

    // turn == true with room (x = 50) keeps the existing actor anchored.
    let mut center_turn = task(&["转头看左边进来"]);
    center_turn.previous = single_at("fraise", 50);
    let frames = decide(
        &center_turn,
        json!({
            "shots": [{"p": 1, "cast": ["时雨", "草莓"]}],
            "moves": [
                sided(1, "enter", "时雨", None, "left", "左边进来"),
                sided(1, "turn", "玩家", Some("时雨"), "left", "转头")
            ],
            "actions": [],
            "expressions": []
        }),
    )
    .unwrap();
    assert_eq!(frames[0]["actors"][0]["id"], "shigure");
    assert_eq!(frames[0]["actors"][0]["x"], 16);
    assert_eq!(frames[0]["actors"][1]["id"], "fraise");
    assert_eq!(frames[0]["actors"][1]["x"], 50);

    // turn == false with single at x = 8 and Side::Left places shigure left of fraise.
    for (op, to) in [("enter", None), ("enter_toward", Some("玩家"))] {
        let mut left_arrival = task(&["时雨从左走进来"]);
        left_arrival.previous = single_at("fraise", 8);
        let frames = decide(
            &left_arrival,
            json!({
                "shots": [{"p": 1, "cast": ["时雨", "草莓"]}],
                "moves": [sided(1, op, "时雨", to, "left", "从左走进来")],
                "actions": [],
                "expressions": []
            }),
        )
        .unwrap();
        assert_eq!(frames[0]["actors"][0]["id"], "shigure", "{op}");
        assert_eq!(frames[0]["actors"][1]["id"], "fraise", "{op}");
        assert_eq!(frames[0]["actors"][0]["x"], 37, "{op}");
        assert_eq!(frames[0]["actors"][1]["x"], 72, "{op}");
    }
}

#[test]
fn cross_turn_continuous_entries_widen_lens_without_rewriting_inherited_prefix() {
    // Turn 1: single actor on lens 1.
    let turn1 = run(
        &["巧克力在场"],
        json!([{"p": 1, "cast": ["巧克力"]}]),
        json!([]),
    )
    .unwrap();
    assert_eq!(turn1[0]["staging"]["lens"], 1);
    let frame1: Frame = serde_json::from_value(turn1[0].clone()).unwrap();

    // Turn 2: continuous 1 -> 3 enter widens lens from 1 to 3.
    let mut turn2 = task(&["香草和枫进来"]);
    turn2.previous = frame1.clone();
    let frames2 = decide(
        &turn2,
        json!({
            "shots": [{"p": 1, "cast": ["巧克力", "香草", "枫"]}],
            "moves": [
                step(1, "enter", "香草", "香草和枫进来"),
                step(1, "enter", "枫", "香草和枫进来")
            ],
            "actions": [],
            "expressions": []
        }),
    )
    .unwrap();
    assert_eq!(frames2[0]["cue"], "enter");
    assert_eq!(frames2[0]["staging"]["lens"], 3);
    check_record(&["香草和枫进来"], &frames2).unwrap();

    // Turn 3: 3 -> 4 keeps shared "group" lens 3, then 4 -> 5 widens to 5.
    let mut turn3 = task(&["桂进来", "红豆也进来"]);
    turn3.previous = serde_json::from_value(frames2[0].clone()).unwrap();
    let frames3 = decide(
        &turn3,
        json!({
            "shots": [
                {"p": 1, "cast": ["巧克力", "香草", "枫", "桂"]},
                {"p": 2, "cast": ["巧克力", "香草", "枫", "桂", "红豆"]}
            ],
            "moves": [
                step(1, "enter", "桂", "桂进来"),
                step(2, "enter", "红豆", "红豆也进来")
            ],
            "actions": [],
            "expressions": []
        }),
    )
    .unwrap();
    assert_eq!(frames3[0]["staging"]["lens"], 3);
    assert_eq!(frames3[1]["staging"]["lens"], 5);
    check_record(&["桂进来", "红豆也进来"], &frames3).unwrap();

    // Multi-page continuation from lens 1: [1 -> 2, 2 -> 3, 3 -> 5] keeps page 1 at
    // committed lens 1 and reserves lens 5 across the widened tail [page 2, page 3].
    let mut tail = task(&["香草进来", "枫进来", "桂和红豆进来"]);
    tail.previous = frame1;
    let tail_frames = decide(
        &tail,
        json!({
            "shots": [
                {"p": 1, "cast": ["巧克力", "香草"]},
                {"p": 2, "cast": ["巧克力", "香草", "枫"]},
                {"p": 3, "cast": ["巧克力", "香草", "枫", "桂", "红豆"]}
            ],
            "moves": [
                step(1, "enter", "香草", "香草进来"),
                step(2, "enter", "枫", "枫进来"),
                step(3, "enter", "桂", "桂和红豆进来"),
                step(3, "enter", "红豆", "桂和红豆进来")
            ],
            "actions": [],
            "expressions": []
        }),
    )
    .unwrap();
    assert_eq!(tail_frames[0]["staging"]["lens"], 1);
    assert_eq!(tail_frames[1]["staging"]["lens"], 5);
    assert_eq!(tail_frames[2]["staging"]["lens"], 5);
    check_record(&["香草进来", "枫进来", "桂和红豆进来"], &tail_frames).unwrap();
}

#[test]
fn evidence_rejects_cross_language_bom_whitespace() {
    let lines = ["\u{feff}枫走来\u{feff}"];
    let shots = json!([{"p": 1, "cast": ["枫"]}]);
    for bad in ["\u{feff}枫走来", "枫走来\u{feff}"] {
        assert!(
            run(&lines, shots.clone(), json!([step(1, "enter", "枫", bad)])).is_err(),
            "{bad:?}"
        );
    }
    assert!(run(&lines, shots, json!([step(1, "enter", "枫", "枫走来")])).is_ok());
}
