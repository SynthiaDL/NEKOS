mod motion;
use super::*;
use crate::catalog_fixture::catalog;

fn first_page(
    timeline: &Timeline,
    start: &str,
    target: &str,
    additions: Value,
) -> Result<CheckedTrack, &'static str> {
    use super::super::{Track, Unchecked};
    let mut locations = json!({"predictions":[]});
    locations["additions"] = additions;
    let track = Track {
        data: serde_json::from_value(json!({
            "status":"selected","start":start,"pages":1,"input_pages":0,
            "changes":[{"page":1,"narrative":"continuous","background":target}]
        }))
        .unwrap(),
        extension: Some(serde_json::from_value(locations).unwrap()),
        direction: None,
        state: Unchecked,
    };
    track.check(&timeline.assets, start, &timeline.registry, 0, 1)
}

#[test]
fn first_page_background_changes_leave_references_canonical() {
    let mut timeline = Timeline::new(catalog());
    let new_image = |id: &str, reference: &str| {
        json!({
            "visual":{"id":id,"title":"客厅","mode":"variation","reference":reference,
                      "space":null,"condition":"夜晚"},
            "asset":uuid::Uuid::now_v7()
        })
    };
    let image = new_image("local-dark", "living-morning");
    let first = first_page(&timeline, "living-dawn", "local-dark", json!([image])).unwrap();
    assert_eq!(first.jobs().count(), 1);
    let same_turn = json!([image, new_image("local-night", "local-dark")]);
    assert_eq!(
        first_page(&timeline, "living-dawn", "local-dark", same_turn).unwrap_err(),
        "未登记的参考背景"
    );
    timeline.insert("a".into(), first);
    for target in ["living-dawn", "living-morning", "shop-day", "unlisted"] {
        let turn = first_page(&timeline, "local-dark", target, json!([])).unwrap();
        assert_eq!(turn.jobs().count(), 0);
    }
    // Stored references must be canonical even when the alias exists.
    for id in ["living-dawn", "local-dark"] {
        let bad = json!([new_image("local-night", id)]);
        assert_eq!(
            first_page(&timeline, "local-dark", "local-night", bad).unwrap_err(),
            "参考背景不是该机位底图"
        );
    }
    let next = first_page(
        &timeline,
        "local-dark",
        "local-night",
        json!([new_image("local-night", "living-morning")]),
    )
    .unwrap();
    assert_eq!(next.jobs().count(), 1);
}

fn task(lines: &[&str]) -> Direction {
    Direction {
        assets: catalog(),
        previous: Frame::empty(),
        blocking: Blocking::default(),
        pages: lines.iter().map(|s| (*s).into()).collect(),
        input_pages: 0,
        viewpoint: "嘉祥".into(),
    }
}
fn step(p: usize, op: &str, who: &str, evidence: &str) -> Value {
    json!({"p":p,"op":op,"who":who,"to":null,"side":"auto","evidence":evidence})
}
fn accept(task: &Direction, edits: Value) -> Result<Value, String> {
    let mut answer = json!({"actions":[], "moves":[], "expressions":[]});
    answer["shots"] = edits;
    decide(task, answer).map_err(|e| e.to_string())
}

fn decide(task: &Direction, response: Value) -> Result<Value, DirectionError> {
    let directed = task.accept(response, &schema(&task.assets.cast))?;
    Ok(json!(directed.0)["frames"].take())
}

#[test]
fn changes_of_angle_room_and_lighting_preserve_order_and_expression() {
    let mut timeline = Timeline::new(catalog());
    let reverse = json!({
        "visual":{"id":"local-reverse","title":"客厅反向","mode":"new_angle",
                  "reference":"living-morning","space":"从桌旁看向门口","condition":"白天"},
        "asset":uuid::Uuid::now_v7()
    });
    let night = json!({
        "visual":{"id":"local-night","title":"客厅反向","mode":"variation",
                  "reference":"local-reverse","space":null,"condition":"夜晚"},
        "asset":uuid::Uuid::now_v7()
    });
    let mut previous = Frame::empty();
    let mut start = "living-dawn";
    let pair = json!(["巧克力", "香草"]);
    let swapped = json!(["香草", "巧克力"]);
    for (turn, (target, additions, order)) in [
        ("living-morning", json!([]), Some(&pair)),
        ("local-reverse", json!([reverse]), Some(&swapped)),
        ("local-night", json!([night]), Some(&swapped)),
        ("living-dawn", json!([]), Some(&pair)),
        ("local-reverse", json!([]), None),
        ("local-night", json!([]), Some(&swapped)),
        ("shop-day", json!([]), None),
        ("unlisted", json!([]), Some(&swapped)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut track = first_page(&timeline, start, target, additions).unwrap();
        let mut scene = task(&["[巧克力和香草坐在桌旁。]"]);
        let expressions = if previous.actors.is_empty() {
            json!([{"p":1,"who":"巧克力","target":"smile","eye":null,"phrase":null},
                   {"p":1,"who":"香草","target":"sad","eye":null,"phrase":null}])
        } else {
            json!([])
        };
        scene.previous = previous.clone();
        scene.blocking = timeline.blocking.clone();
        let edits = order.map_or_else(|| json!([]), |who| json!([{"p":1,"cast":who}]));
        let answer = json!({"actions":[], "moves":[], "shots":edits, "expressions":expressions});
        let schema = schema(&scene.assets.cast);
        scene.accept(answer, &schema).unwrap().apply(&mut track);
        let Some(Record::Directed { frames, .. }) = &track.direction else {
            panic!()
        };
        let frame = &frames[0];
        assert_eq!(frame.cue, if turn == 0 { Cue::Cut } else { Cue::Hold });
        assert_eq!(frame.actors.len(), 2);
        assert_eq!(frame.actors[0].id, "chocola");
        if order.is_none() {
            assert_eq!(frame.actors, previous.actors);
        }
        for actor in &frame.actors {
            assert_eq!(
                actor.end_expression(&timeline.assets.cast),
                if actor.id == "chocola" {
                    ("smile", None)
                } else {
                    ("sad", None)
                }
            );
        }
        previous = frame.clone();
        timeline.insert(turn.to_string(), track);
        start = target;
    }
}

#[test]
fn retired_look_is_only_a_stored_decision() {
    let scene = task(&["[有人敲门。]"]);
    let schema = schema(&scene.assets.cast);
    assert_eq!(
        schema["properties"]["actions"]["items"]["properties"]["op"]["enum"],
        json!(["lift"])
    );
    let raw = json!({
        "actors":[{"id":"chocola","x":50,"focus":true,"expression":null}],
        "camera":"normal","staging":null,"cue":"hold","action":"look"
    });
    let frame: Frame = serde_json::from_value(raw.clone()).unwrap();
    frame.check(&scene.assets.cast, &scene.viewpoint).unwrap();
    assert_eq!(json!(frame), raw);
    assert_eq!(DirectionFrame(&frame).action(), None);
    assert_eq!(DirectionFrame(&frame).story_motion(), "cut");
    let record = Record::Directed {
        viewpoint: scene.viewpoint,
        input_pages: 0,
        frames: vec![frame],
    };
    assert!(
        record.summary().contains("微动作 0 次"),
        "{}",
        record.summary()
    );
}

#[test]
fn holding_and_reacting_preserve_blocking_and_group_motion() {
    let lines = [
        "[巧克力、香草在门边。]",
        "[换个方向看。]",
        "[她们继续说话。]",
    ];
    let cut = json!({"p":1,"cast":["巧克力","香草"]});
    let swap = json!({"p":3,"cast":["香草","巧克力"]});
    for (actions, expected) in [
        (json!([]), Value::Null),
        (json!([{"p":2,"op":"lift","who":"巧克力"}]), json!("lift")),
    ] {
        let frames = decide(
            &task(&lines),
            json!({"moves":[], "shots":[cut,swap],"actions":actions,"expressions":[]}),
        )
        .unwrap();
        assert_eq!(frames[1]["cue"], "hold");
        assert_eq!(frames[1]["action"], expected);
        assert_eq!(frames[1]["actors"][0]["id"], "chocola");
        assert_eq!(frames[2]["actors"][0]["id"], "chocola");
        assert_eq!(frames[2]["cue"], "hold");
    }
    // These group sizes share a lens, so both transitions use physical motion.
    let lines = ["[巧克力、香草和枫在门边。]", "[桂进来了。]", "[桂离开了。]"];
    let edits = json!([
        {"p":1,"cast":["巧克力","香草","枫"]},
        {"p":2,"cast":["巧克力","香草","枫","桂"]},
        {"p":3,"cast":["巧克力","香草","枫"]}
    ]);
    let frames = decide(&task(&lines),json!({"shots":edits,"actions":[],"expressions":[],"moves":[step(2,"enter","桂","桂进来了"),step(3,"exit","桂","桂离开了")]})).unwrap();
    assert_eq!(frames[1]["actors"].as_array().unwrap().len(), 4);
    assert_eq!(frames[1]["cue"], "enter");
    assert_eq!(
        frames[2]["actors"].as_array().unwrap(),
        &frames[1]["actors"].as_array().unwrap()[..3]
    );
    assert_eq!(frames[2]["cue"], "exit");
}

#[test]
fn a_close_up_preserves_order_until_an_explicit_empty_shot() {
    let mut pair = Frame::empty();
    pair.set_cast(&catalog().cast, &["chocola", "vanilla"]);
    let mut history = Blocking::default();
    history.remember(&pair);
    pair.set_cast(&catalog().cast, &["vanilla"]);
    pair.camera = Camera::Near;
    history.remember(&pair);
    let mut t = task(&[
        "[香草和巧克力正等你。]",
        "[空荡荡的门厅。]",
        "[她们走过来。]",
    ]);
    t.previous = pair;
    t.blocking = history;
    let frames = accept(
        &t,
        json!([
            {"p":1,"cast":["香草","巧克力"]},
            {"p":2,"cast":[]},
            {"p":3,"cast":["香草","巧克力"]}
        ]),
    )
    .unwrap();
    assert_eq!(frames[0]["actors"][0]["id"], "chocola");
    assert_eq!(frames[1]["camera"], "empty");
    assert_eq!(frames[2]["actors"][0]["id"], "vanilla");
}

#[test]
fn changing_speaker_never_selects_an_actor_and_old_reaction_targets_expire() {
    let mut t = task(&[
        "香草：*看向柜台*轮到谁了？",
        "巧克力：*指指自己*巧克力！",
        "香草：*点头*好。",
        "巧克力：*应声*嗯。",
    ]);
    t.previous
        .set_cast(&catalog().cast, &["chocola", "vanilla"]);
    // A saved turn may still carry the previous speaker's selection.
    t.previous.actors[0].focus = false;
    let frames = decide(
        &t,
        json!({"moves":[], "shots":[],"actions":[{"p":2,"op":"lift","who":"巧克力"}],"expressions":[]}),
    )
    .unwrap();
    let all = json!([
        {"id":"chocola","x":31,"focus":true,"expression":{"initial":"neutral","initial_eye":null,"after":[]}},
        {"id":"vanilla","x":69,"focus":true,"expression":{"initial":"neutral","initial_eye":null,"after":[]}}
    ]);
    for page in [0, 2, 3] {
        assert_eq!(frames[page]["actors"], all);
        assert_eq!(frames[page]["cue"], "hold");
    }
    assert_eq!(frames[1]["actors"][0]["focus"], true);
    assert_eq!(frames[1]["actors"][1]["focus"], false);
    assert_eq!(frames[1]["action"], "lift");
}

#[test]
fn every_cast_size_survives_replay_and_departures_preserve_the_gaps() {
    let names = ["巧克力", "香草", "枫", "桂", "红豆", "椰子", "时雨", "草莓"];
    let mut shots = vec![];
    let mut moves = vec![];
    for (i, name) in names.iter().enumerate() {
        shots.push(json!({"p":i+1,"cast":&names[..=i]}));
        moves.push(step(i + 1, "enter", name, "进来"));
    }
    for (i, name) in names.iter().enumerate() {
        shots.push(json!({"p":i+9,"cast":&names[i+1..]}));
        moves.push(step(i + 9, "exit", name, "离开"));
    }
    let lines = std::array::from_fn::<_, 16, _>(|i| {
        if i < 8 {
            "[有人进来。]"
        } else {
            "[有人离开。]"
        }
    });
    let frames = decide(
        &task(&lines),
        json!({"shots":shots,"moves":moves,"actions":[],"expressions":[]}),
    )
    .unwrap();
    let record: Record = serde_json::from_value(json!({
        "status":"directed", "viewpoint":"嘉祥", "input_pages":0, "frames":frames
    }))
    .unwrap();
    record
        .check(&catalog().cast, 0, &task(&lines).pages)
        .unwrap();
    let Record::Directed { frames, .. } = record else {
        unreachable!()
    };
    for (i, frame) in frames.iter().enumerate() {
        let n = if i < 8 { i + 1 } else { 15 - i };
        let expected = if i < 8 { &names[..n] } else { &names[8 - n..] };
        assert!(
            frame
                .actors
                .iter()
                .map(|s| s.id.as_str())
                .eq(expected
                    .iter()
                    .map(|s| catalog().cast.actor(s).unwrap().id.clone()))
        );
        let xs: Vec<_> = frame.actors.iter().map(|s| s.x).collect();
        assert_eq!(xs.len(), n);
        if i == 0 {
            assert_eq!(xs, [50]);
        }
        if i == 1 {
            assert_eq!(xs, [31, 69]);
        }
        if i >= 8 {
            assert!(
                xs.iter()
                    .copied()
                    .eq(frames[i - 1].actors.iter().skip(1).map(|s| s.x))
            );
        }
        assert_eq!(frame.cue, if i < 8 { Cue::Enter } else { Cue::Exit });
    }
}

#[test]
fn a_group_photo_can_cut_back_to_a_pair_without_parsing_names() {
    let group = json!(["时雨", "红豆", "枫", "巧克力", "香草", "椰子", "桂", "草莓"]);
    let edits = json!([
        {"p":1,"cast":group},
        {"p":3,"cast":["香草","巧克力"]}
    ]);
    let mut lines = [
        "[时雨、红豆、枫、巧克力、香草、椰子、桂、草莓排好队。]",
        "[铃响了。]",
        "[双子走上前。]",
    ];
    let frames = decide(
        &task(&lines),
        json!({"moves":[], "shots":edits,"actions":[{"p":2,"op":"lift","who":"香草"}],"expressions":[]}),
    )
    .unwrap();
    assert_eq!(frames[0]["actors"].as_array().unwrap().len(), 8);
    assert_eq!(frames[1]["actors"][4]["focus"], true);
    assert_eq!(frames[1]["action"], "lift");
    assert_eq!(frames[2]["actors"][0]["id"], "chocola");
    assert_eq!(frames[2]["camera"], "normal");
    let mut t = task(&lines);
    t.viewpoint = "枫".into();
    assert!(accept(&t, edits.clone()).unwrap_err().contains("主控"));
    lines[0] = "[大家排好队。]";
    assert!(accept(&task(&lines), edits).is_ok());
}

#[test]
fn sparse_actions_do_not_survive_page_boundaries() {
    let frames = decide(
        &task(&[
            "[红豆和椰子站在柜台。]",
            "红豆：*笑*好",
            "枫：*隔门*在吗",
            "[安静下来。]",
            "[你走到厨房。]",
            "水无月时雨：*招手*哥哥。",
        ]),
        json!({"moves":[], "shots":[
            {"p":1,"cast":["红豆","椰子"]},
            {"p":5,"cast":[]},
            {"p":6,"cast":["时雨"]}
        ],"actions":[
            {"op":"lift","p":2,"who":"红豆"},
            {"op":"lift","p":3,"who":"椰子"}
        ],"expressions":[]}),
    )
    .unwrap();
    assert!(frames[3]["action"].is_null());
    assert_eq!(frames[1]["action"], "lift");
    assert_eq!(frames[2]["action"], "lift");
    assert_eq!(frames[2]["actors"][0]["focus"], false);
    assert_eq!(frames[2]["actors"][1]["focus"], true);
    assert_eq!(frames[3]["cue"], "hold");
    assert_eq!(frames[3]["actors"], frames[0]["actors"]);
    assert_eq!(frames[4]["actors"], json!([]));
    assert_eq!(frames[4]["camera"], "empty");
    assert_eq!(frames[4]["cue"], "cut");
    assert!(frames[4]["action"].is_null());
    assert_eq!(frames[5]["actors"][0]["id"], "shigure");
}
#[test]
fn actions_target_the_final_cast_and_cannot_edit_it() {
    let scene = task(&["[她们一起收碗。]", "[门开了。]", "[只剩一人。]"]);
    let edits = json!([
        {"p":1,"cast":["枫","桂"]},
        {"p":2,"cast":["枫","桂","红豆"]},
        {"p":3,"cast":["红豆"]}
    ]);
    let decide_actions = |actions: Value| {
        decide(
            &scene,
            json!({
                "moves":[], "shots":edits,"actions":actions,
                "expressions":[{"p":1,"who":"桂","target":"smile","eye":null,"phrase":null}]
            }),
        )
    };
    let frames = decide_actions(json!([
        {"p":1,"op":"lift","who":"桂"},
        {"p":2,"op":"lift","who":"红豆"},
        {"p":3,"op":"lift","who":"红豆"}
    ]))
    .unwrap();
    assert_eq!(frames[0]["cue"], "cut");
    assert_eq!(frames[0]["actors"][1]["expression"]["initial"], "smile");
    assert_eq!(frames[0]["actors"][1]["focus"], true);
    assert_eq!(frames[1]["actors"][2]["focus"], true);
    assert_eq!(frames[2]["camera"], "normal");
    assert_eq!(frames[2]["action"], "lift");
    for bad in [
        json!([{"p":1,"op":"look","who":"枫"}]),
        json!([{"p":0,"op":"lift","who":"枫"}]),
        json!([{"p":4,"op":"lift","who":"红豆"}]),
        json!([{"p":3,"op":"lift","who":"桂"}]),
        json!([{"p":1,"op":"lift","who":"枫"},{"p":1,"op":"lift","who":"桂"}]),
        json!([{"p":2,"op":"lift","who":"桂"},{"p":1,"op":"lift","who":"枫"}]),
        json!([{"p":1,"cast":"桂"}]),
        json!([{"p":1,"op":"lift","who":["枫"]}]),
    ] {
        assert!(matches!(decide_actions(bad), Err(DirectionError::Shot(_))));
    }
    for malformed in [
        json!({"moves":[], "shots":[],"expressions":[]}),
        json!({"moves":[], "shots":[{"p":1,"op":"lift","who":["枫"]}],"actions":[],"expressions":[]}),
    ] {
        assert!(matches!(
            decide(&scene, malformed),
            Err(DirectionError::Shot(_))
        ));
    }
}

#[test]
fn malformed_edits_and_viewpoint_are_rejected() {
    for (answer, error) in [
        (json!([{"p":0,"cast":[]}]), "分镜页码"),
        (json!([{"p":3,"cast":[]}]), "分镜页码"),
        (
            json!([{"p":1,"cast":["枫"]},{"p":1,"cast":["枫"]}]),
            "分镜页码",
        ),
        (json!([{"p":1,"cast":["枫","枫"]}]), "重复"),
        (
            json!([{"p":1,"cast":["枫","椰子","香草","红豆","巧克力","时雨","草莓","桂","枫"]}]),
            "超额",
        ),
    ] {
        let reason = accept(&task(&["[枫走近。]", "香草：*问*你好。"]), answer).unwrap_err();
        assert!(reason.contains(error), "{reason}");
    }
    let mut t = task(&["[时雨。]"]);
    t.viewpoint = "水无月时雨".into();
    assert!(
        !t.payload(&[])["actors"]
            .as_array()
            .unwrap()
            .contains(&json!("时雨"))
    );
    assert!(
        accept(&t, json!([{"p":1,"cast":["时雨"]}]))
            .unwrap_err()
            .contains("主控")
    );
    for edit in [
        json!({"p":1,"cast":["陌生人"]}),
        json!({"p":1,"op":"zoom","who":["红豆"]}),
        json!({"p":1,"cast":[],"x":12}),
    ] {
        assert!(accept(&task(&["[红豆。]"]), json!([edit])).is_err());
    }
}
#[test]
fn entering_joins_the_existing_cast_until_an_explicit_cut() {
    let frames=decide(&task(&["[枫、椰子、桂。]","[香草走进来。]","[她挥手。]"]),json!({"shots":[{"p":1,"cast":["枫","椰子","桂"]},{"p":2,"cast":["枫","椰子","桂","香草"]},{"p":3,"cast":["香草"]}],"moves":[step(2,"enter","香草","走进来")],"actions":[],"expressions":[]})).unwrap();
    assert_eq!(frames[0]["camera"], "group");
    assert_eq!(frames[1]["actors"].as_array().unwrap().len(), 4);
    assert_eq!(frames[1]["cue"], "enter");
    assert_eq!(frames[2]["camera"], "normal");
    assert_eq!(frames[2]["actors"][0]["id"], "vanilla");
}
#[test]
fn accompanying_actor_stays_visible_on_both_legs_of_a_round_trip() {
    let scene = task(&[
        "[椰子走到你身边。]",
        "[你们一起出门。]",
        "椰子：*笑*这边。",
        "[你们一起回到店里。]",
        "椰子：*点头*好了。",
        "[香草走来。]",
    ]);
    let answer = json!({
        "actions":[], "moves":[], "shots":[{"p":1,"cast":["椰子"]}, {"p":6,"cast":["香草"]}],
        "expressions":[
            {"p":3,"who":"椰子","target":"smile","eye":null,"phrase":null},
            {"p":5,"who":"椰子","target":"surprise","eye":null,"phrase":null},
            {"p":6,"who":"香草","target":"smile","eye":null,"phrase":null}
        ]
    });
    let frames = decide(&scene, answer).unwrap();
    for (i, expected) in ["neutral", "neutral", "smile", "smile", "surprise", "smile"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            frames[i]["actors"][0]["id"],
            if i == 5 { "vanilla" } else { "coconut" }
        );
        assert_eq!(frames[i]["actors"][0]["expression"]["initial"], expected);
        assert_eq!(
            frames[i]["cue"],
            if i == 0 || i == 5 { "cut" } else { "hold" }
        );
    }
}

#[test]
fn old_unavailable_direction_is_readable_and_ends_blocking_history() {
    let mut timeline = Timeline::new(catalog());
    let mut prior = Frame::empty();
    prior.set_cast(&timeline.assets.cast, &["chocola", "vanilla"]);
    timeline.blocking.remember(&prior);
    assert!(!timeline.blocking.order.is_empty());

    let mut track = first_page(&timeline, "living-dawn", "shop-day", json!([])).unwrap();
    let unavailable: Record = serde_json::from_value(json!({"status":"unavailable"})).unwrap();
    unavailable
        .check(&timeline.assets.cast, 0, &["[柜台旁。]".into()])
        .unwrap();
    track.direction = Some(unavailable);
    assert!(track.frames().is_none());
    assert!(track.summary().contains("立绘分镜不可用"));
    timeline.insert("old".into(), track);
    assert!(timeline.blocking.order.is_empty());
}

#[test]
fn persisted_frames_are_rechecked_without_an_installed_pack() {
    let record = json!({"status":"directed","viewpoint":"嘉祥","input_pages":0,
    "frames":[{"actors":[{"id":"vanilla","x":50,"focus":true,"expression":null}],"staging":null,"cue":"cut","action":null,"camera":"normal"}]});
    let check = |v: Value| {
        serde_json::from_value::<Record>(v).unwrap().check(
            &catalog().cast,
            0,
            &["[香草在。]".into()],
        )
    };
    assert!(check(record.clone()).is_ok());
    for (path, value) in [
        ("/frames/0/actors/0/x", json!(109)),
        ("/frames/0/actors/0/focus", json!(false)),
        ("/frames/0/actors/0/id", json!("path")),
        ("/frames/0/camera", json!("group")),
        ("/viewpoint", json!("香草")),
        ("/input_pages", json!(1)),
    ] {
        let mut v = record.clone();
        *v.pointer_mut(path).unwrap() = value;
        assert!(check(v).is_err(), "{path}");
    }
}

#[test]
fn expressions_follow_continuously_visible_actors_across_reblocking_only() {
    let t = task(&[
        "[巧克力和香草来了。]",
        "巧克力：*递给香草*这是给香草的。",
        "[枫走了过来。]",
        "[香草红了脸。]",
        "[两人相视。]",
        "[一起进了店。]",
    ]);
    let response = json!({
        "actions":[], "moves":[], "shots":[
            {"p":1,"cast":["巧克力","香草"]},
            {"p":3,"cast":["枫","香草","巧克力"]},
            {"p":4,"cast":["香草"]},
            {"p":5,"cast":["巧克力","香草"]},
            {"p":6,"cast":["巧克力","香草"]}
        ],
        "expressions":[
            {"p":2,"who":"香草","target":"surprise","eye":null,"phrase":"给香草的"},
            {"p":2,"who":"巧克力","target":"smile","eye":null,"phrase":null},
            {"p":3,"who":"巧克力","target":"smile","eye":null,"phrase":"过来"},
            {"p":6,"who":"巧克力","target":"sad","eye":null,"phrase":null}
        ]
    });
    let frames = decide(&t, response).unwrap();
    let held = |target: &str| json!({"initial":target,"initial_eye":null,"after":[]});
    let face = |i: usize, slot: usize| &frames[i]["actors"][slot]["expression"];
    assert_eq!(frames[1]["cue"], "hold");
    assert_eq!(face(1, 0), &held("smile"));
    assert_eq!(
        face(1, 1),
        &json!({"initial":"neutral","initial_eye":null,"after":[{"phrase":"给香草的","target":"surprise","eye":null}]})
    );
    assert_eq!(face(2, 0), &held("neutral"));
    assert_eq!(frames[2]["actors"][1]["id"], "chocola");
    assert_eq!(face(2, 1), &held("smile"));
    assert_eq!(face(2, 2), &held("surprise"));
    assert_eq!(face(3, 0), &held("surprise"));
    assert_eq!(face(4, 0), &held("neutral"));
    assert_eq!(face(4, 1), &held("surprise"));
    assert_eq!(face(5, 0), &held("sad"));
    assert_eq!(face(5, 1), &held("surprise"));
}

#[test]
fn interleaved_reactions_keep_each_actors_order_and_inherit_the_last_target() {
    let scene = task(&["水无月时雨：*看向香草*要走了？我也去！"]);
    let answer = json!({
        "actions":[], "moves":[], "shots":[{"p":1,"cast":["时雨","香草"]}],
        "expressions":[
            {"p":1,"who":"时雨","target":"surprise","eye":null,"phrase":null},
            {"p":1,"who":"香草","target":"surprise","eye":null,"phrase":"要走了"},
            {"p":1,"who":"水无月时雨","target":"sad","eye":null,"phrase":"要走了"},
            {"p":1,"who":"时雨","target":"surprise","eye":null,"phrase":"我也去"},
            {"p":1,"who":"香草","target":"smile","eye":"circle_eyes","phrase":"也去"}
        ]
    });
    let Directed(record) = scene.accept(answer, &schema(&scene.assets.cast)).unwrap();
    assert!(record.summary().contains("短语触发表情 4 次"));
    assert!(record.summary().contains("漫画眼 1 次"));
    let saved = json!(record);
    assert_eq!(
        saved["frames"][0]["actors"][0]["expression"],
        json!({
            "initial":"surprise","initial_eye":null,"after":[
                {"phrase":"要走了","target":"sad","eye":null},
                {"phrase":"我也去","target":"surprise","eye":null}
            ]
        })
    );
    assert_eq!(
        saved["frames"][0]["actors"][1]["expression"],
        json!({
            "initial":"neutral","initial_eye":null,"after":[
                {"phrase":"要走了","target":"surprise","eye":null},
                {"phrase":"也去","target":"smile","eye":"circle_eyes"}
            ]
        })
    );
    let restored: Record = serde_json::from_value(saved).unwrap();
    restored.check(&scene.assets.cast, 0, &scene.pages).unwrap();
    let Record::Directed { mut frames, .. } = restored else {
        panic!()
    };
    let mut next = task(&["时雨：*点头*嗯！"]);
    next.previous = frames.pop().unwrap();
    assert_eq!(
        next.payload(&[])["previous_expressions"],
        json!({"时雨":{"target":"surprise","eye":null},"香草":{"target":"smile","eye":"circle_eyes"}})
    );
    let frames = accept(&next, json!([])).unwrap();
    for (slot, (target, eye)) in [("surprise", None), ("smile", Some("circle_eyes"))]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            frames[0]["actors"][slot]["expression"],
            json!({"initial":target,"initial_eye":eye,"after":[]})
        );
    }
}

#[test]
fn no_ops_are_folded_against_the_preceding_effective_target() {
    let scene = task(&[
        "香草：*接过*先拿着，再打开。",
        "香草：*摇头*嗯，好吧。",
        "香草：*点头*好。",
    ]);
    let answer = json!({
        "actions":[], "moves":[], "shots":[{"p":1,"cast":["香草"]}],
        "expressions":[
            {"p":1,"who":"香草","target":"smile","eye":null,"phrase":null},
            {"p":1,"who":"香草","target":"smile","eye":null,"phrase":"先拿着"},
            {"p":1,"who":"香草","target":"surprise","eye":null,"phrase":"再打开"},
            {"p":2,"who":"香草","target":"neutral","eye":null,"phrase":"嗯"},
            {"p":2,"who":"香草","target":"neutral","eye":null,"phrase":"好吧"}
        ]
    });
    let Directed(record) = scene.accept(answer, &schema(&scene.assets.cast)).unwrap();
    assert!(record.summary().contains("短语触发表情 2 次"));
    let frames = &json!(record)["frames"];
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({"initial":"smile","initial_eye":null,"after":[{"phrase":"再打开","target":"surprise","eye":null}]})
    );
    assert_eq!(
        frames[1]["actors"][0]["expression"],
        json!({"initial":"surprise","initial_eye":null,"after":[{"phrase":"嗯","target":"neutral","eye":null}]})
    );
    assert_eq!(
        frames[2]["actors"][0]["expression"],
        json!({"initial":"neutral","initial_eye":null,"after":[]})
    );

    // Eye-only switches and clears are kept while identical (target, eye) pairs fold;
    // summary counts non-null comic-eye entry/switch events rather than inherited frames.
    let eye_scene = task(&[
        "巧克力：*瞪眼*先呆住，再放光！",
        "巧克力：*点头*换表情但保持星眼。",
        "巧克力：*叹气*先缓一口气，又吓呆了。",
    ]);
    let eye_answer = json!({
        "actions":[], "moves":[], "shots":[{"p":1,"cast":["巧克力"]}],
        "expressions":[
            {"p":1,"who":"巧克力","target":"neutral","eye":"circle_eyes","phrase":null},
            {"p":1,"who":"巧克力","target":"neutral","eye":"circle_eyes","phrase":"先呆住"},
            {"p":1,"who":"巧克力","target":"neutral","eye":"star_eyes","phrase":"再放光"},
            {"p":2,"who":"巧克力","target":"smile","eye":"star_eyes","phrase":null},
            {"p":3,"who":"巧克力","target":"smile","eye":null,"phrase":"先缓一口气"},
            {"p":3,"who":"巧克力","target":"surprise","eye":"circle_eyes","phrase":"又吓呆了"}
        ]
    });
    let Directed(eye_record) = eye_scene
        .accept(eye_answer, &schema(&eye_scene.assets.cast))
        .unwrap();
    assert!(
        eye_record.summary().contains("短语触发表情 3 次"),
        "{}",
        eye_record.summary()
    );
    assert!(
        eye_record.summary().contains("漫画眼 3 次"),
        "{}",
        eye_record.summary()
    );
    let eye_frames = &json!(eye_record)["frames"];
    assert_eq!(
        eye_frames[0]["actors"][0]["expression"],
        json!({
            "initial":"neutral","initial_eye":"circle_eyes",
            "after":[{"phrase":"再放光","target":"neutral","eye":"star_eyes"}]
        })
    );
    assert_eq!(
        eye_frames[1]["actors"][0]["expression"],
        json!({"initial":"smile","initial_eye":"star_eyes","after":[]})
    );
    assert_eq!(
        eye_frames[2]["actors"][0]["expression"],
        json!({
            "initial":"smile","initial_eye":"star_eyes",
            "after":[
                {"phrase":"先缓一口气","target":"smile","eye":null},
                {"phrase":"又吓呆了","target":"surprise","eye":"circle_eyes"}
            ]
        })
    );
}

#[test]
fn raw_quotas_and_anchor_order_apply_across_aliases_even_to_no_ops() {
    let scene = task(&["水无月时雨：*微笑*哥哥回来了。"]);
    for (phrases, reason) in [
        (vec![Some("哥哥"), None], "页首"),
        (vec![Some("哥哥"), Some("哥哥")], "重复"),
        (vec![Some("哥哥回"), Some("回")], "重复"),
        (vec![Some("来了"), Some("哥哥")], "逆序"),
        (vec![Some("哥哥"), Some("回"), Some("来了")], "超过两项"),
        (
            vec![None, Some("哥哥"), Some("回"), Some("来了")],
            "超过两项",
        ),
    ] {
        let count = phrases.len();
        let mut decisions = vec![];
        for (i, phrase) in phrases.into_iter().enumerate() {
            let who = if i + 1 == count {
                "水无月时雨"
            } else {
                "时雨"
            };
            decisions.push(json!({"p":1,"who":who,"target":"neutral","eye":null,"phrase":phrase}));
        }
        let answer = json!({
            "actions":[], "moves":[], "shots":[{"p":1,"cast":["时雨"]}],
            "expressions":decisions
        });
        let Err(DirectionError::Expression(message)) = decide(&scene, answer) else {
            panic!("expected an expression error for {reason}")
        };
        for detail in ["第 1 页", "水无月时雨", &format!("第 {count} 项"), reason] {
            assert!(message.contains(detail), "{message}");
        }
    }
}

#[test]
fn invalid_expression_batch_requires_repair_of_expressions_only() {
    let scene = || task(&["枫：*抬头*哈哈哈。", "香草：*问*怎么了？"]);
    let cut = json!({"p":1,"cast":["枫"]});
    let next = json!({"p":2,"who":"枫","target":"sad","eye":null,"phrase":null});
    for (key, value, reason) in [
        ("who", json!("未命名"), "名册"),
        ("who", json!("香草"), "镜内"),
        ("p", json!(-1), "越界"),
        ("p", json!(0), "越界"),
        ("p", json!(3), "越界"),
        ("p", json!(2), "重复"),
        ("target", json!("missing"), "目标"),
        ("eye", json!("star_eyes"), "特殊眼型"),
        ("phrase", json!("抬头"), "短语"),
        ("phrase", json!("枫"), "短语"),
        ("phrase", json!("怎么了"), "短语"),
        ("phrase", json!("哈哈"), "唯一"),
        ("phrase", json!(""), "短语"),
    ] {
        let mut bad = json!({"p":1,"who":"枫","target":"smile","eye":null,"phrase":null});
        *bad.get_mut(key).unwrap() = value;
        let response = json!({"actions":[], "moves":[], "shots":[cut],"expressions":[next,bad]});
        let Err(DirectionError::Expression(message)) = decide(&scene(), response) else {
            panic!("expected an expression error for {reason}");
        };
        assert!(message.contains(reason), "{message}");
    }
    for malformed in [
        json!({"actions":[], "moves":[], "shots":[cut]}),
        json!({"moves":[], "shots":[cut],"actions":[],"expressions":[{"p":1,"who":"枫","target":"smile","eye":null}]}),
        json!({"moves":[], "shots":[cut],"actions":[],"expressions":[{"p":1,"who":"枫","target":"smile","phrase":null}]}),
        json!({"actions":[], "moves":[], "shots":[cut],"expressions":[{"p":1,"who":["枫"],"target":"smile","eye":null,"phrase":null}]}),
    ] {
        assert!(matches!(
            decide(&scene(), malformed),
            Err(DirectionError::Expression(_))
        ));
    }
    let malformed = json!({"actions":[], "moves":[], "shots":[cut],"expressions":[next,{"p":1,"who":"枫","target":"sad","eye":null}]});
    let error = decide(&scene(), malformed).unwrap_err().to_string();
    for detail in ["第 1 页", "枫", "第 2 项", "phrase"] {
        assert!(error.contains(detail), "{error}");
    }
}

#[test]
fn shot_errors_take_precedence_even_with_malformed_expressions() {
    let scene = task(&["[枫走到你身边。]", "香草：*抬手*我也在。"]);
    for expressions in [json!([]), json!([{"p":1}])] {
        let response = json!({"actions":[], "moves":[step(1,"exit","香草","枫走到你身边")], "shots":[], "expressions":expressions});
        let Err(DirectionError::Shot(error)) = scene.accept(response, &schema(&scene.assets.cast))
        else {
            panic!("invalid shot cannot be locked for expression repair");
        };
        for detail in ["第 1 页", "离场人物"] {
            assert!(error.to_string().contains(detail), "{error}");
        }
    }
    for malformed in [
        json!({"actions":[], "moves":[], "shots":null,"expressions":[]}),
        json!({"moves":[], "shots":[],"actions":[],"expressions":null,"extra":1}),
        json!(null),
    ] {
        assert!(matches!(
            scene.accept(malformed, &schema(&scene.assets.cast)),
            Err(DirectionError::Shot(_))
        ));
    }
}

#[test]
fn signatures_and_anchors_use_the_readers_literal_and_formatted_lines() {
    let mut t = task(&[
        "\u{feff}A. 嘉祥 :   早安🌥️",
        "https://example.org",
        " [招手] ",
        "[她走来。\n门铃响了。]",
        "水无月时雨：*说早安*早安。",
        "枫：未署名",
        "*张望*到啦。",
        "### 时间：2026-12-25T12:34Z",
    ]);
    t.input_pages = 3;
    assert_eq!(
        t.payload(&[])["speakers"],
        json!(["A. 嘉祥", null, null, null, "水无月时雨", null, null, null])
    );
    let reaction = |i: usize, phrase: &str| {
        let answer = json!({
            "actions":[], "moves":[], "shots":[],
            "expressions":[{"p":i+1,"who":"香草","target":"smile","eye":null,"phrase":phrase}]
        });
        let mut scene = task(&[]);
        scene.pages.clone_from(&t.pages);
        scene.input_pages = t.input_pages;
        scene.previous.set_cast(&catalog().cast, &["vanilla"]);
        decide(&scene, answer).is_ok()
    };
    for (i, good, bad) in [
        (0, "早安🌥️", "嘉祥"),
        (1, "https", "example.org "),
        (2, "招手", "[招手]"),
        (3, "门铃", "[她"),
        (4, "早安", "说早安"),
        (5, "未署名", "未署名\u{feff}"),
        (6, "到啦", "张望"),
    ] {
        assert!(reaction(i, good));
        assert!(!reaction(i, bad));
    }
    assert!(!reaction(7, "2026"));
}

#[test]
fn expressions_resolve_actor_aliases_and_reject_alias_duplicates() {
    let scene = || task(&["水无月时雨：*微笑*哥哥回来啦。"]);
    let cut = json!({"p":1,"cast":["时雨"]});
    let frames = decide(
        &scene(),
        json!({
            "actions":[], "moves":[], "shots":[cut],
            "expressions":[{"p":1,"who":"水无月时雨","target":"smile","eye":null,"phrase":null}]
        }),
    )
    .unwrap();
    assert_eq!(frames[0]["actors"][0]["id"], "shigure");
    assert_eq!(
        frames[0]["actors"][0]["expression"],
        json!({"initial":"smile","initial_eye":null,"after":[]})
    );

    let error = decide(
        &scene(),
        json!({
            "actions":[], "moves":[], "shots":[cut],
            "expressions":[
                {"p":1,"who":"时雨","target":"smile","eye":null,"phrase":null},
                {"p":1,"who":"水无月时雨","target":"sad","eye":null,"phrase":null}
            ]
        }),
    )
    .unwrap_err();
    assert!(matches!(error, DirectionError::Expression(message) if message.contains("重复")));
}

#[test]
fn shared_cross_language_anchor_fixture_matches_rust_boundary() {
    #[derive(Deserialize)]
    struct Case {
        origin: String,
        line: String,
        speaker: Option<String>,
        anchor: String,
        accept: Vec<String>,
        reject: Vec<String>,
    }
    let cases: Vec<Case> = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/adv-expression-anchors.json"
    ))
    .unwrap();
    let inputs: Vec<&Case> = cases.iter().filter(|c| c.origin == "input").collect();
    let bodies: Vec<&Case> = cases.iter().filter(|c| c.origin == "body").collect();
    assert!(!inputs.is_empty() && !bodies.is_empty());
    assert_eq!(inputs.len() + bodies.len(), cases.len());

    let ordered: Vec<&Case> = inputs.iter().chain(&bodies).copied().collect();
    let mut batch = task(&[]);
    batch.pages = ordered.iter().map(|c| c.line.clone()).collect();
    batch.input_pages = inputs.len();
    let expected_speakers: Vec<Value> = ordered
        .iter()
        .map(|c| c.speaker.as_deref().map_or(Value::Null, |s| json!(s)))
        .collect();
    assert_eq!(
        batch.payload(&[])["speakers"],
        Value::Array(expected_speakers)
    );

    let cast = &catalog().cast;
    for (i, case) in ordered.iter().enumerate() {
        let is_input = i < inputs.len();
        assert_eq!(
            expression::speaker(&case.line, is_input),
            case.speaker.as_deref(),
            "speaker mismatch for {:?}",
            case.line
        );
        assert_eq!(
            expression::anchor_text(&case.line, is_input).unwrap_or(""),
            case.anchor,
            "anchor mismatch for {:?}",
            case.line
        );
        let check_phrase = |phrase: &str| {
            let answer = json!({
                "actions":[], "moves":[], "shots":[],
                "expressions":[{"p":i+1,"who":"香草","target":"smile","eye":null,"phrase":phrase}]
            });
            let mut scene = task(&[]);
            scene.pages.clone_from(&batch.pages);
            scene.input_pages = batch.input_pages;
            scene.previous.set_cast(cast, &["vanilla"]);
            match scene.accept(answer, &schema(cast)) {
                Ok(Directed(record)) => {
                    record.check(cast, batch.input_pages, &batch.pages).unwrap();
                    true
                }
                Err(DirectionError::Expression(_)) => false,
                Err(DirectionError::Shot(error)) => panic!("{error}"),
            }
        };
        for phrase in &case.accept {
            assert!(
                check_phrase(phrase),
                "expected accept for phrase {phrase:?} on {:?}",
                case.line
            );
        }
        for phrase in &case.reject {
            assert!(
                !check_phrase(phrase),
                "expected reject for phrase {phrase:?} on {:?}",
                case.line
            );
        }
    }
}

#[test]
fn persisted_expressions_require_explicit_fields_and_valid_page_text() {
    let record = json!({"status":"directed","viewpoint":"嘉祥","input_pages":0,
        "frames":[{"actors":[
            {"id":"vanilla","x":31,"focus":true,"expression":{"initial":"neutral","initial_eye":null,"after":[
                {"target":"smile","eye":"circle_eyes","phrase":"收下"},{"target":"smile","eye":null,"phrase":"吧"}
            ]}},
            {"id":"chocola","x":69,"focus":true,"expression":{"initial":"sad","initial_eye":"star_eyes","after":[]}}
        ],"staging":null,"cue":"cut","action":null,"camera":"normal"}]});
    let check = |v: Value| {
        serde_json::from_value::<Record>(v).is_ok_and(|r| {
            r.check(&catalog().cast, 0, &["巧克力：*低头*收下吧。".into()])
                .is_ok()
        })
    };
    assert!(check(record.clone()));
    for (field, bad) in [
        ("initial", json!("unknown")),
        ("initial_eye", json!("star_eyes")),
        ("initial_eye", json!("unknown")),
        ("after", Value::Null),
        (
            "after",
            json!({"target":"smile","eye":null,"phrase":"收下"}),
        ),
        ("after/0/phrase", json!("低头")),
        ("after/0/target", json!("unknown")),
        ("after/0/eye", json!("star_eyes")),
        ("after/1/phrase", json!("收")),
        ("after/1/phrase", json!("下")),
        ("after/1/phrase", json!("不在原文")),
        ("after/1/target", json!("unknown")),
        ("after/1/eye", json!("circle_eyes")),
        (
            "after",
            json!([
                {"target":"smile","eye":null,"phrase":"收下"},
                {"target":"neutral","eye":null,"phrase":"吧"},
                {"target":"sad","eye":null,"phrase":"。"}
            ]),
        ),
    ] {
        let mut v = record.clone();
        *v.pointer_mut(&format!("/frames/0/actors/0/expression/{field}"))
            .unwrap() = bad.clone();
        assert!(!check(v), "{field} -> {bad}");
    }
    for (path, field) in [
        ("/frames/0/actors/0", "expression"),
        ("/frames/0/actors/0/expression", "initial_eye"),
        ("/frames/0/actors/0/expression", "after"),
        ("/frames/0/actors/0/expression/after/0", "eye"),
    ] {
        let mut v = record.clone();
        v.pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(field)
            .unwrap();
        assert!(!check(v));
    }
    let mut mixed = record;
    mixed["frames"][0]["actors"][1]["expression"] = Value::Null;
    assert!(!check(mixed));
}

#[test]
fn payload_projects_expression_overrides_by_actor_name_and_excludes_viewpoint() {
    let dir = tempfile::tempdir().unwrap();
    let assets = std::path::Path::new("tests/fixtures/config/assets");
    let mut cast_json: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/config/assets/characters/v1-internal/manifest.json"
    ))
    .unwrap();
    cast_json["expressions"]["overrides"] = json!({
        "shigure": {"smile": "时雨的温和轻笑"},
        "maple": {"sad": "枫的克制失落"}
    });
    let cast_path = dir.path().join("cast.json");
    std::fs::write(&cast_path, cast_json.to_string()).unwrap();
    let custom = Catalog::load(
        &assets.join("backgrounds/manifest.json"),
        &cast_path,
        "fixture",
        "Offline fixture",
    )
    .unwrap();
    let mut scene = Direction {
        assets: custom,
        previous: Frame::empty(),
        blocking: Blocking::default(),
        pages: vec!["[枫和时雨在客厅。]".into()],
        input_pages: 0,
        viewpoint: "嘉祥".into(),
    };
    assert_eq!(
        scene.payload(&[])["expressions"]["overrides"],
        json!({
            "时雨": {"smile": "时雨的温和轻笑"},
            "枫": {"sad": "枫的克制失落"}
        })
    );
    // Exclude viewpoint even when addressed by an alias.
    scene.viewpoint = "水无月时雨".into();
    assert_eq!(
        scene.payload(&[])["expressions"]["overrides"],
        json!({"枫": {"sad": "枫的克制失落"}})
    );
    // Special eye catalog is also projected by actor display name and excludes viewpoint.
    assert_eq!(
        scene.payload(&[])["expressions"]["eyes"],
        json!({
            "labels": {"circle_eyes": "空心圆眼", "star_eyes": "星眼"},
            "actors": {"巧克力": ["circle_eyes", "star_eyes"], "香草": ["circle_eyes"]},
            "overrides": {"香草": {"circle_eyes": "冷面空心圆眼"}}
        })
    );
    scene.viewpoint = "巧克力".into();
    assert_eq!(
        scene.payload(&[])["expressions"]["eyes"],
        json!({
            "labels": {"circle_eyes": "空心圆眼"},
            "actors": {"香草": ["circle_eyes"]},
            "overrides": {"香草": {"circle_eyes": "冷面空心圆眼"}}
        })
    );
}

#[test]
fn direction_frames_expose_typed_read_only_views_and_cue_motion() {
    let timeline = Timeline::new(catalog());
    let mut track = first_page(&timeline, "living-dawn", "shop-day", json!([])).unwrap();
    assert!(track.direction_frames().is_none());

    let unavailable: Record = serde_json::from_value(json!({"status":"unavailable"})).unwrap();
    track.direction = Some(unavailable);
    assert!(track.direction_frames().is_none());

    let scene = task(&[
        "[巧克力站在柜台旁。]",
        "巧克力：*招手*欢迎光临，这边坐。",
        "[香草也走过来了。]",
    ]);
    let answer = json!({
        "actions":[{"p":2,"op":"lift","who":"巧克力"}],
        "moves":[step(3,"enter","香草","走过来了")], "shots": [
            {"p": 1, "cast": ["巧克力"]},
            {"p":3,"cast":["巧克力","香草"]}
        ],
        "expressions": [
            {"p": 1, "who": "巧克力", "target": "smile", "eye": "star_eyes", "phrase": null},
            {"p": 2, "who": "巧克力", "target": "surprise", "eye": null, "phrase": "这边坐"}
        ]
    });
    let directed = scene.accept(answer, &schema(&scene.assets.cast)).unwrap();
    directed.apply(&mut track);

    let frames: Vec<_> = track.direction_frames().unwrap().collect();
    assert_eq!(frames.len(), 3);

    assert_eq!(frames[0].camera(), Camera::Normal);
    assert_eq!(frames[0].cue(), Cue::Cut);
    let first_actors: Vec<_> = frames[0].actors().collect();
    assert_eq!(first_actors.len(), 1);
    assert_eq!(first_actors[0].id(), "chocola");
    assert_eq!(first_actors[0].x(), 50);
    assert!(first_actors[0].focus());
    let expr0 = first_actors[0].expression().unwrap();
    assert_eq!(expr0.initial(), "smile");
    assert_eq!(expr0.initial_eye(), Some("star_eyes"));
    assert_eq!(
        serde_json::to_value(expr0).unwrap(),
        json!({"initial": "smile", "initial_eye": "star_eyes", "after": []})
    );

    assert_eq!(frames[1].camera(), Camera::Normal);
    assert_eq!(frames[0].story_motion(), "cut");
    assert_eq!(frames[1].cue(), Cue::Hold);
    assert_eq!(frames[1].action(), Some(Action::Lift));
    assert_eq!(frames[1].story_motion(), "step");
    let expr1 = frames[1].actors().next().unwrap().expression().unwrap();
    assert_eq!(expr1.initial(), "smile");
    assert_eq!(expr1.initial_eye(), Some("star_eyes"));
    assert_eq!(
        serde_json::to_value(expr1).unwrap(),
        json!({"initial": "smile", "initial_eye": "star_eyes", "after": [{"phrase": "这边坐", "target": "surprise", "eye": null}]})
    );

    assert_eq!(frames[2].camera(), Camera::Normal);
    assert_eq!(frames[2].cue(), Cue::Enter);
    let third_ids: Vec<_> = frames[2].actors().map(|s| s.id()).collect();
    assert_eq!(third_ids, ["chocola", "vanilla"]);

    let legacy_idle: Record = serde_json::from_value(json!({
        "status": "directed",
        "viewpoint": "嘉祥",
        "input_pages": 0,
        "frames": [{
            "actors": [{"id": "vanilla", "x": 50, "focus": true, "expression": null}],
            "camera": "normal",
            "staging":null,"cue":"hold","action":null
        }]
    }))
    .unwrap();
    track.direction = Some(legacy_idle);
    let legacy_frame = track.direction_frames().unwrap().next().unwrap();
    assert_eq!(legacy_frame.camera(), Camera::Normal);
    assert_eq!(legacy_frame.cue(), Cue::Hold);
    assert!(legacy_frame.actors().next().unwrap().expression().is_none());
}

#[test]
fn protocol_canonical_output_restores_locked_shots_after_expression_repair() {
    use super::super::{Decision, Protocol, Repair, Scope};
    use std::num::NonZeroUsize;

    let repair = Repair::new(NonZeroUsize::new(2).unwrap(), "修正输出".into())
        .check()
        .unwrap();

    // Direction passing on the first round leaves the accepted output unchanged.
    let make_protocol = |scene: Direction| {
        let req = StructuredRequest {
            name: STAGE.into(),
            instructions: "direct".into(),
            logical_context: None,
            input: CallInput::Text(scene.payload(&[]).to_string()),
            schema: schema(&scene.assets.cast),
            options: CallOptions::default(),
        };
        Protocol::direction(scene, req, &repair)
    };
    let mut direct_pass = make_protocol(task(&["[巧克力挥了挥手。]"]));
    let clean = json!({
        "actions":[], "moves":[], "shots": [{"p": 1, "cast": ["巧克力"]}],
        "expressions": [{"p": 1, "who": "巧克力", "target": "smile", "eye": null, "phrase": null}]
    });
    assert!(matches!(
        direct_pass.accept(&clean),
        Ok(Decision::Foreground(_))
    ));
    assert_eq!(direct_pass.canonical_output(clean.clone()), clean);

    // Direction entering expression repair locks edits and restores them in canonical_output.
    let mut protocol = make_protocol(task(&["巧克力：*微笑*欢迎光临。"]));
    let locked_shots = json!([{"p": 1, "cast": ["巧克力"]}]);
    let locked_moves = json!([step(1, "enter", "巧克力", "微笑")]);
    let bad_expr = json!({
        "moves":locked_moves, "shots": locked_shots, "actions":[{"p":1,"op":"lift","who":"巧克力"}],
        "expressions": [{"p": 1, "who": "巧克力", "target": "nonexistent", "eye": null, "phrase": null}]
    });
    let rejection = protocol.accept(&bad_expr).err().unwrap();
    assert_eq!(rejection.scope, Scope::Expressions);
    protocol.correct(bad_expr, rejection.error).unwrap();

    let tampered = json!({"moves":[], "shots":[],"actions":[{"p":1,"op":"lift","who":"巧克力"}],"expressions":[]});
    assert_eq!(
        protocol.accept(&tampered).err().unwrap().scope,
        Scope::Expressions
    );
    let repaired = json!({
        "actions":[], "moves":[], "shots": [],
        "expressions": [{"p": 1, "who": "巧克力", "target": "smile", "eye": "star_eyes", "phrase": null}]
    });
    assert!(matches!(
        protocol.accept(&repaired),
        Ok(Decision::Foreground(_))
    ));
    let canonical = protocol.canonical_output(repaired);
    assert_eq!(
        canonical,
        json!({
            "moves":locked_moves, "shots": [{"p": 1, "cast": ["巧克力"]}],"actions":[{"p":1,"op":"lift","who":"巧克力"}],
            "expressions": [{"p": 1, "who": "巧克力", "target": "smile", "eye": "star_eyes", "phrase": null}]
        })
    );

    // The canonical output replays cleanly through a fresh Protocol::direction.
    let mut replay = make_protocol(task(&["巧克力：*微笑*欢迎光临。"]));
    assert!(matches!(
        replay.accept(&canonical),
        Ok(Decision::Foreground(_))
    ));
}

#[test]
fn binding_direction_exposes_director_and_validates_blank_instructions() {
    use super::super::{Installation, Portraits, Repair, Settings};
    use crate::components::{context::StoryContext, writing::TurnDraft};
    use nekos_contracts::persistence::Session;
    use std::num::NonZeroUsize;

    let repair = Repair::new(NonZeroUsize::MIN, "修正输出".into())
        .check()
        .unwrap();
    let assets = catalog();

    let dir = tempfile::tempdir().unwrap();
    let layout = serde_json::to_value(assets.portrait_layout()).unwrap();
    let width = u32::try_from(layout["canvas"]["width"].as_u64().unwrap()).unwrap();
    let height = u32::try_from(layout["canvas"]["height"].as_u64().unwrap()).unwrap();
    let (w, h) = (
        usize::try_from(width).unwrap(),
        usize::try_from(height).unwrap(),
    );
    let mut png_bytes = Vec::new();
    {
        let mut pixels = vec![0u8; w * h * 4];
        let interior = (w + 1) * 4;
        pixels[interior..interior + 4].copy_from_slice(&[255, 255, 255, 255]);
        let mut encoder = png::Encoder::new(&mut png_bytes, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
    }
    for actor in &assets.cast.actors {
        std::fs::write(dir.path().join(format!("{}.png", actor.id)), &png_bytes).unwrap();
    }
    let portraits = std::sync::Arc::new(
        Portraits::read(&assets, dir.path(), Installation::Required)
            .unwrap()
            .unwrap(),
    );

    let blank_bind = Settings::new("   \n".into(), repair.clone())
        .bind("sel-client")
        .err()
        .unwrap();
    assert!(
        blank_bind
            .to_string()
            .contains("adv.instructions_file must not be blank")
    );

    let binding = Settings::new("select".into(), repair.clone())
        .bind("sel-client")
        .unwrap();
    assert!(binding.direction().is_none());

    let blank_update = binding
        .clone()
        .with_instructions("  ".into())
        .err()
        .unwrap();
    assert!(
        blank_update
            .to_string()
            .contains("adv.instructions_file must not be blank")
    );

    let too_many_history = binding
        .clone()
        .with_direction(
            std::num::NonZeroUsize::new(17).unwrap(),
            "dir-client",
            "direct".into(),
            repair.clone(),
            portraits.clone(),
        )
        .err()
        .unwrap();
    assert!(
        too_many_history
            .to_string()
            .contains("history_turns must be in 1..=16")
    );

    let blank_dir = binding
        .clone()
        .with_direction(
            std::num::NonZeroUsize::new(2).unwrap(),
            "dir-client",
            "\t ".into(),
            repair.clone(),
            portraits.clone(),
        )
        .err()
        .unwrap();
    assert!(
        blank_dir
            .to_string()
            .contains("adv.direction.instructions_file must not be blank")
    );

    let binding = binding
        .with_direction(
            std::num::NonZeroUsize::new(2).unwrap(),
            "dir-client",
            "direct".into(),
            repair,
            portraits.clone(),
        )
        .unwrap();
    let blank_dir_update = binding
        .clone()
        .with_direction_instructions(String::new())
        .err()
        .unwrap();
    assert!(
        blank_dir_update
            .to_string()
            .contains("adv.direction.instructions_file must not be blank")
    );

    let director = binding.direction().unwrap();
    assert_eq!(*director.client(), "dir-client");
    assert_eq!(director.repair().attempts(), 1);
    assert!(std::sync::Arc::ptr_eq(director.portraits(), &portraits));

    let story = StoryContext {
        session: Session {
            id: "s1".into(),
            player_character: "嘉祥".into(),
            scene_id: Some("opening".into()),
            fork_origin: None,
            last_turn_id: None,
            context_revision: 0,
        },
        current_time: "2026-10-01T08:00:00Z".into(),
        scene_context: String::new(),
        transcript: Vec::new(),
    };
    let turn = TurnContext::new(&story, "早安", "req-1", "att-1");
    let draft = TurnDraft::new(1, "[巧克力挥了挥手。]".into())
        .check("嘉祥")
        .unwrap();
    let timeline = Timeline::new(assets);
    let (_task, request) = Direction::prepare(&timeline, &turn, &draft, director);
    assert_eq!(request.name, STAGE);
    assert_eq!(request.instructions, "direct");
}
