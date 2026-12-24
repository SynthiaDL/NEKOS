use super::*;
use crate::catalog_fixture::catalog;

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
fn accept(task: Direction, edits: Value, reset: &[usize]) -> Result<Value, String> {
    let mut response = json!({});
    response["edits"] = edits;
    let decoded = SchemaValue::new(response)
        .check(&schema(&task.assets.cast), STAGE)
        .map_err(|e| e.to_string())?;
    let answer: Answer = decoded.decode().map_err(|e| e.to_string())?;
    Ok(json!(task.compile(&answer, reset)?)["frames"].take())
}
#[test]
fn a_close_up_never_swaps_the_previous_pair_and_a_new_room_can() {
    let mut prior = Frame::empty();
    prior.set_cast(&catalog().cast, &["chocola", "vanilla"], false);
    let mut history = Blocking::default();
    history.remember(&prior);
    prior.set_cast(&catalog().cast, &["vanilla"], true);
    history.remember(&prior);
    for (changes, left) in [(vec![], "chocola"), (vec![1], "vanilla")] {
        let mut t = task(&["[香草和巧克力正等你。]"]);
        t.previous = prior.clone();
        t.blocking = history.clone();
        let frames = accept(
            t,
            json!([{"p":1,"op":"cut","who":["香草","巧克力"]}]),
            &changes,
        )
        .unwrap();
        assert_eq!(frames[0]["actors"][0]["id"], left);
    }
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
        .set_cast(&catalog().cast, &["chocola", "vanilla"], false);
    // A saved turn may still carry the previous speaker's selection.
    t.previous.actors[0].focus = false;
    let frames = accept(t, json!([{"p":2,"op":"lift","who":["巧克力"]}]), &[]).unwrap();
    let all = json!([
        {"id":"chocola","x":31,"focus":true},
        {"id":"vanilla","x":69,"focus":true}
    ]);
    for page in [0, 2, 3] {
        assert_eq!(frames[page]["actors"], all);
        assert_eq!(frames[page]["cue"], "hold");
    }
    assert_eq!(frames[1]["actors"][0]["focus"], true);
    assert_eq!(frames[1]["actors"][1]["focus"], false);
    assert_eq!(frames[1]["cue"], "lift");
}

#[test]
fn every_cast_size_survives_replay_and_departures_close_the_gaps() {
    let names = ["巧克力", "香草", "枫", "桂", "红豆", "椰子", "时雨", "草莓"];
    let mut edits = vec![];
    for name in names {
        edits.push(json!({"p":edits.len()+1,"op":"in","who":[name]}));
    }
    for name in names {
        edits.push(json!({"p":edits.len()+1,"op":"out","who":[name]}));
    }
    let mut lines = ["[她们向你挥了挥手。]"; 16];
    lines[0] = "[巧克力、香草、枫、桂、红豆、椰子、时雨和草莓依次来到柜台前。]";
    let frames = accept(task(&lines), json!(edits), &[]).unwrap();
    let record: Record = serde_json::from_value(json!({
        "status":"directed", "viewpoint":"嘉祥", "input_pages":0, "frames":frames
    }))
    .unwrap();
    record.check(&catalog().cast, 0, lines.len()).unwrap();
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
        match expected {
            ["时雨", "草莓"] => assert_eq!(xs, [37, 72]),
            [_] => assert_eq!(xs, [50]),
            [_, _] => assert_eq!(xs, [31, 69]),
            _ => assert_eq!(xs.len(), n),
        }
        assert_eq!(
            frame.cue,
            match i {
                0 | 3 => Cue::Enter,
                12 | 15 => Cue::Exit,
                _ => Cue::Cut,
            }
        );
    }
}

#[test]
fn a_group_photo_can_cut_back_to_a_pair_without_summoning_absent_actors() {
    let group = json!(["时雨", "红豆", "枫", "巧克力", "香草", "椰子", "桂", "草莓"]);
    let edits = json!([
        {"p":1,"op":"cut","who":group},
        {"p":2,"op":"look","who":["香草"]},
        {"p":3,"op":"cut","who":["香草","巧克力"]}
    ]);
    let mut lines = [
        "[时雨、红豆、枫、巧克力、香草、椰子、桂、草莓排好队。]",
        "[铃响了。]",
        "[双子走上前。]",
    ];
    let frames = accept(task(&lines), edits.clone(), &[]).unwrap();
    assert_eq!(frames[0]["actors"].as_array().unwrap().len(), 8);
    assert_eq!(frames[1]["actors"][4]["focus"], true);
    assert_eq!(frames[1]["cue"], "look");
    assert_eq!(frames[2]["actors"][0]["id"], "chocola");
    assert_eq!(frames[2]["camera"], "normal");
    let mut t = task(&lines);
    t.viewpoint = "枫".into();
    assert!(accept(t, edits.clone(), &[]).unwrap_err().contains("主控"));
    lines[0] = "[大家排好队。]";
    assert!(
        accept(task(&lines), edits, &[])
            .unwrap_err()
            .contains("提前")
    );
}

#[test]
fn sparse_actions_do_not_survive_page_boundaries() {
    let frames = accept(
        task(&[
            "[红豆和椰子站在柜台。]",
            "红豆：*笑*好",
            "枫：*隔门*在吗",
            "[安静下来。]",
            "[你走到厨房。]",
            "水无月时雨：*招手*哥哥。",
        ]),
        json!([
 {"op":"cut","p":1,"who":["红豆","椰子"]},
 {"op":"lift","p":2,"who":["红豆"]},
 {"op":"look","p":3,"who":["椰子"]},
 {"op":"in","p":6,"who":["时雨"]}]),
        &[5],
    )
    .unwrap();
    assert_eq!(frames[1]["cue"], "lift");
    assert_eq!(frames[2]["cue"], "look");
    assert_eq!(frames[2]["actors"][0]["focus"], false);
    assert_eq!(frames[2]["actors"][1]["focus"], true);
    assert_eq!(frames[3]["cue"], "hold");
    assert_eq!(frames[3]["actors"], frames[0]["actors"]);
    assert_eq!(frames[4], json!({"actors":[],"camera":"empty","cue":"cut"}));
    assert_eq!(frames[5]["actors"][0]["id"], "shigure");
}
#[test]
fn malformed_edits_future_leaks_and_viewpoint_are_rejected() {
    for (answer, error) in [
        (json!([{"p":0,"op":"cut","who":[]}]), "分镜页码"),
        (json!([{"p":3,"op":"cut","who":[]}]), "分镜页码"),
        (
            json!([{"p":1,"op":"in","who":["枫"]},{"p":1,"op":"out","who":["枫"]}]),
            "分镜页码",
        ),
        (json!([{"p":1,"op":"in","who":["枫","枫"]}]), "重复"),
        (
            json!([{"p":1,"op":"cut","who":["枫","椰子","香草","红豆","巧克力","时雨","草莓","桂","枫"]}]),
            "超额",
        ),
        (json!([{"p":1,"op":"in","who":["香草"]}]), "提前"),
        (json!([{"p":1,"op":"near","who":[]}]), "近景"),
        (json!([{"p":1,"op":"out","who":["枫"]}]), "离场"),
        (json!([{"p":1,"op":"look","who":["枫"]}]), "反应"),
        (
            json!([{"p":1,"op":"in","who":["枫"]},{"p":2,"op":"in","who":["枫"]}]),
            "进场",
        ),
    ] {
        let reason = accept(task(&["[枫走近。]", "香草：*问*你好。"]), answer, &[]).unwrap_err();
        assert!(reason.contains(error), "{reason}");
    }
    let mut t = task(&["[时雨。]"]);
    t.viewpoint = "水无月时雨".into();
    assert!(
        !t.payload()["actors"]
            .as_array()
            .unwrap()
            .contains(&json!("时雨"))
    );
    assert!(
        accept(t, json!([{"p":1,"op":"in","who":["时雨"]}]), &[])
            .unwrap_err()
            .contains("主控")
    );
    for edit in [
        json!({"p":1,"op":"in","who":["陌生人"]}),
        json!({"p":1,"op":"zoom","who":["红豆"]}),
        json!({"p":1,"op":"cut","who":[],"x":12}),
    ] {
        assert!(accept(task(&["[红豆。]"]), json!([edit]), &[]).is_err());
    }
}
#[test]
fn crossing_rooms_clears_the_old_cast_but_keeps_new_arrivals() {
    let frames = accept(
        task(&["[枫、椰子、桂。]", "[你走到香草身旁。]", "[她挥手。]"]),
        json!([
          {"p":1,"op":"cut","who":["枫","椰子","桂"]},
          {"p":2,"op":"in","who":["香草"]},
          {"p":3,"op":"near","who":["香草"]}
        ]),
        &[2],
    )
    .unwrap();
    assert_eq!(frames[0]["camera"], "group");
    assert_eq!(frames[1]["actors"].as_array().unwrap().len(), 1);
    assert_eq!(frames[1]["cue"], "cut");
    assert_eq!(frames[2]["camera"], "near");
}
#[test]
fn persisted_frames_are_rechecked_without_an_installed_pack() {
    let record = json!({"status":"directed","viewpoint":"嘉祥","input_pages":0,
    "frames":[{"actors":[{"id":"vanilla","x":50,"focus":true}],"cue":"cut","camera":"normal"}]});
    let check = |v: Value| {
        serde_json::from_value::<Record>(v)
            .unwrap()
            .check(&catalog().cast, 0, 1)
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
