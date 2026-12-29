use super::*;

#[test]
fn branch_times_only_resolves_ancestors_of_the_document() {
    let turns = [
        ("root", None, 1),
        ("left", Some("root"), 2),
        ("left-tip", Some("left"), 5),
        ("right", Some("root"), 2),
        ("right-tip", Some("right"), 4),
        ("other-root", None, 1),
    ]
    .into_iter()
    .map(|(id, parent, number)| {
        (
            id.to_owned(),
            TurnMetadata {
                session_id: "s".to_owned(),
                parent: parent.map(str::to_owned),
                number,
                time: id.to_owned(),
            },
        )
    })
    .collect();
    let times = BranchTimes::new(&turns);
    for head in turns.keys() {
        for number in 0..=6 {
            let expected = std::iter::successors(turns.get(head), |turn| {
                turn.parent.as_ref().and_then(|id| turns.get(id))
            })
            .find(|turn| turn.number == number)
            .map(|turn| turn.time.as_str());
            assert_eq!(
                times.at(head, number),
                expected,
                "head={head}, number={number}"
            );
        }
    }
}

#[test]
fn stored_background_ids_match_the_catalog_or_the_neutral_sentinel() {
    let cases: Vec<(String, bool)> =
        serde_json::from_str(include_str!("../../tests/fixtures/adv-background-ids.json")).unwrap();
    for (id, accepted) in cases {
        let data = json!({"status":"selected","start":id,"pages":1,"input_pages":0,"changes":[]});
        let result = inspect_backgrounds(&data, false);
        if accepted || id == "unlisted" {
            result.unwrap();
        } else {
            assert_eq!(
                result.unwrap_err().to_string(),
                "invalid ADV start",
                "{id:?}"
            );
        }
    }
}

#[test]
fn adv_inspection_accepts_only_current_commit_records() {
    let inspect = |v, payload: &str| {
        document_payload(
            "nekos.adv.backgrounds",
            v,
            payload,
            Some(1),
            &|_| None,
            None,
            &crate::ExpressionRenames::none(),
        )
    };
    let unavailable = json!({"status":"unavailable"}).to_string();
    let legacy = json!({"status":"selected","start":"living-dawn","pages":3,"input_pages":1,
        "changes":[{"page":2,"background":"unlisted"}]});
    let mut current = legacy.clone();
    current["changes"][0]["narrative"] = json!("continuous");
    for (old, new) in [
        (unavailable.clone(), unavailable),
        (legacy.to_string(), current.to_string()),
    ] {
        assert_eq!(inspect(1, &old).unwrap(), (2, new.clone(), false));
        assert_eq!(inspect(2, &new).unwrap(), (2, new.clone(), false));
        assert!(
            inspect(3, &new)
                .unwrap_err()
                .to_string()
                .contains("version")
        );
    }
    assert!(
        inspect(1, &current.to_string())
            .unwrap_err()
            .to_string()
            .contains("unexpected legacy ADV narrative")
    );
    assert!(
        inspect(2, &legacy.to_string())
            .unwrap_err()
            .to_string()
            .contains("invalid ADV change")
    );
    let bad = json!({"status":"selected","start":"unlisted","pages":2,"input_pages":1,"changes":[{"page":3,"background":"shop-day"}]});
    assert!(
        inspect(1, &bad.to_string())
            .unwrap_err()
            .to_string()
            .contains("page order")
    );
}

#[test]
fn background_narratives_require_known_images_and_only_skip_can_repeat_one() {
    let route = |start: &str, target: &str, narrative: &str| {
        json!({"status":"selected","start":start,"pages":1,"input_pages":0,
            "changes":[{"page":1,"background":target,"narrative":narrative}]})
    };
    // Only the runtime knows whether two distinct IDs share a site or a camera.
    for kind in ["continuous", "light", "door", "travel", "skip"] {
        for (start, target, valid) in [
            ("a", "b", true),
            ("a", "a", kind == "skip"),
            ("a", "unlisted", kind == "continuous"),
            ("unlisted", "a", kind == "continuous"),
            ("unlisted", "unlisted", false),
        ] {
            let value = route(start, target, kind);
            let result = inspect_backgrounds(&value, false);
            if valid {
                result.unwrap();
            } else {
                assert_eq!(
                    result.unwrap_err().to_string(),
                    "invalid ADV background change",
                    "{value}"
                );
            }
        }
    }
    assert_eq!(
        inspect_backgrounds(&route("living-dawn", "shop-day", "cut"), false)
            .unwrap_err()
            .to_string(),
        "invalid ADV narrative"
    );
}

#[test]
fn direction_inspection_requires_explicit_consistent_expression_states() {
    let inspect = |version, value: &Value| {
        document_payload(
            "nekos.adv.direction",
            version,
            &value.to_string(),
            Some(1),
            &|_| None,
            None,
            &crate::ExpressionRenames::none(),
        )
    };
    let legacy = json!({
        "status":"directed","viewpoint":"player","input_pages":0,
        "frames":[{"camera":"normal","cue":"cut","actors":[
            {"id":"a","x":30,"focus":true,"expression":{"initial":"smile","after":null}},
            {"id":"b","x":70,"focus":true,"expression":{"initial":"neutral","after":{
                "phrase":"给你的","target":"surprise_2"
            }}}
        ]}]
    });
    let mut v4 = legacy.clone();
    v4["frames"][0]["actors"][0]["expression"]["after"] = json!([]);
    v4["frames"][0]["actors"][1]["expression"]["after"] =
        json!([{"phrase":"给你的","target":"surprise_2"}]);
    let old = v4.clone();
    v4["frames"][0]["action"] = Value::Null;
    let mut current = v4.clone();
    current["frames"][0]["actors"][0]["expression"]["initial_eye"] = Value::Null;
    current["frames"][0]["actors"][1]["expression"]["initial_eye"] = Value::Null;
    current["frames"][0]["actors"][1]["expression"]["after"][0]["eye"] = Value::Null;
    let v5 = current.clone();
    current["frames"][0]["staging"] = Value::Null;
    assert_eq!(inspect(5, &v5).unwrap(), (6, current.to_string(), false));
    assert!(inspect(6, &v5).is_err());
    assert!(inspect(5, &current).is_err());
    assert_eq!(inspect(3, &old).unwrap(), (6, current.to_string(), false));
    assert_eq!(inspect(4, &v4).unwrap(), (6, current.to_string(), false));
    for op in ["look", "lift"] {
        let mut previous = old.clone();
        previous["frames"][0]["cue"] = json!(op);
        assert!(inspect(3, &previous).is_err());
        previous["frames"][0]["actors"][1]["focus"] = json!(false);
        let (_, encoded, _) = inspect(3, &previous).unwrap();
        let migrated: Value = serde_json::from_str(&encoded).unwrap();
        previous["frames"][0]["cue"] = json!("hold");
        previous["frames"][0]["action"] = json!(op);
        previous["frames"][0]["actors"][0]["expression"]["initial_eye"] = Value::Null;
        previous["frames"][0]["actors"][1]["expression"]["initial_eye"] = Value::Null;
        previous["frames"][0]["actors"][1]["expression"]["after"][0]["eye"] = Value::Null;
        previous["frames"][0]["staging"] = Value::Null;
        assert_eq!(migrated, previous);
    }
    assert!(inspect(4, &old).is_err());
    assert!(inspect(3, &v4).is_err());
    assert!(inspect(4, &current).is_err());
    assert!(inspect(5, &v4).is_err());
    assert_eq!(
        inspect(2, &legacy).unwrap(),
        (6, current.to_string(), false)
    );
    assert_eq!(
        inspect(6, &current).unwrap(),
        (6, current.to_string(), false)
    );
    assert!(
        inspect(1, &legacy)
            .unwrap_err()
            .to_string()
            .contains("legacy expression")
    );
    assert!(
        inspect(2, &v4)
            .unwrap_err()
            .to_string()
            .contains("legacy triggered expression")
    );
    assert!(
        inspect(3, &legacy)
            .unwrap_err()
            .to_string()
            .contains("triggered expression list")
    );
    assert!(
        inspect(7, &current)
            .unwrap_err()
            .to_string()
            .contains("version")
    );
    let after = &mut current["frames"][0]["actors"][1]["expression"]["after"];
    after
        .as_array_mut()
        .unwrap()
        .push(json!({"phrase":"收好","target":"surprise_2","eye":"star_eyes"}));
    assert_eq!(
        inspect(6, &current).unwrap(),
        (6, current.to_string(), false)
    );
    for (expression, cause) in [
        (Value::Null, "mixed idle"),
        (json!({"initial":"smile"}), "initial expression"),
        (json!({"initial":"smile","after":[]}), "initial expression"),
        (
            json!({"initial":"../smile","initial_eye":null,"after":[]}),
            "initial expression",
        ),
        (
            json!({"initial":"smile","initial_eye":"../star","after":[]}),
            "initial expression",
        ),
        (
            json!({"initial":"smile","after":[],"extra":1}),
            "initial expression",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[],"extra":1}),
            "initial expression",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":{"phrase":"你","target":"neutral","eye":null}}),
            "triggered expression list",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[{"phrase":"你","target":"smile","eye":null}]}),
            "triggered expression",
        ),
        (
            json!({"initial":"smile","initial_eye":"star_eyes","after":[{"phrase":"你","target":"smile","eye":"star_eyes"}]}),
            "triggered expression",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[{"phrase":"你 ","target":"neutral","eye":null}]}),
            "triggered expression",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[{"phrase":"\u{feff}你","target":"neutral","eye":null}]}),
            "triggered expression",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[{"phrase":"你","target":"!","eye":null}]}),
            "triggered expression",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[{"phrase":"你","target":"neutral","eye":"!"}]}),
            "triggered expression",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[
                {"phrase":"你","target":"neutral","eye":null},{"phrase":"他","target":"neutral","eye":null}
            ]}),
            "triggered expression at item 2",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[
                {"phrase":"你","target":"neutral","eye":null},{"phrase":"你","target":"smile","eye":null}
            ]}),
            "triggered expression at item 2",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[{"phrase":"你","target":"neutral","extra":1}]}),
            "triggered expression at item 1",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[
                {"phrase":"你","target":"neutral","eye":null},{"phrase":"他","target":"smile","time":1}
            ]}),
            "triggered expression at item 2",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[
                {"phrase":"你","target":"neutral","eye":null},{"phrase":"他","target":"smile","eye":null,"time":1}
            ]}),
            "triggered expression at item 2",
        ),
        (
            json!({"initial":"smile","initial_eye":null,"after":[
                {"phrase":"你","target":"neutral","eye":null},{"phrase":"他","target":"smile","eye":null},
                {"phrase":"我","target":"sad","eye":null}
            ]}),
            "too many triggered expressions",
        ),
    ] {
        current["frames"][0]["actors"][1]["expression"] = expression;
        let err = inspect(6, &current).unwrap_err();
        assert!(err.to_string().contains(cause), "{err}");
    }
    let slot = current["frames"][0]["actors"][1].as_object_mut().unwrap();
    assert!(slot.remove("expression").is_some());
    assert!(
        inspect(6, &current)
            .unwrap_err()
            .to_string()
            .contains("slot")
    );
}

#[test]
fn expression_renames_validate_bijectivity_and_rewrite_initial_and_triggered_targets() {
    for bad in [
        vec!["no_equals".into()],
        vec!["a=b=c".into()],
        vec!["Bad=ok".into()],
        vec!["ok=../bad".into()],
        vec!["same=same".into()],
        vec!["dup=one".into(), "dup=two".into()],
        vec!["one=same_target".into(), "two=same_target".into()],
        vec!["a=b".into(), "b=c".into()],
    ] {
        assert!(
            crate::ExpressionRenames::parse_pairs(bad.clone()).is_err(),
            "{bad:?}"
        );
    }

    let renames =
        crate::ExpressionRenames::parse_pairs(vec!["old_a=new_a".into(), "old_b=new_b".into()])
            .unwrap();
    let doc = json!({
        "status":"directed","viewpoint":"player","input_pages":0,
        "frames":[{"camera":"normal","cue":"cut","actors":[
            {"id":"a","x":30,"focus":true,"expression":{"initial":"old_a","after":null}},
            {"id":"b","x":70,"focus":true,"expression":{"initial":"neutral","after":{
                "phrase":"给你的","target":"old_b"
            }}}
        ]}]
    });
    let (ver, converted, reset) = document_payload(
        "nekos.adv.direction",
        2,
        &doc.to_string(),
        Some(1),
        &|_| None,
        None,
        &renames,
    )
    .unwrap();
    assert_eq!(ver, 6);
    assert!(!reset);
    let parsed: Value = serde_json::from_str(&converted).unwrap();
    assert_eq!(
        parsed["frames"][0]["actors"][0]["expression"]["initial"],
        "new_a"
    );
    assert_eq!(
        parsed["frames"][0]["actors"][0]["expression"]["initial_eye"],
        Value::Null
    );
    assert_eq!(
        parsed["frames"][0]["actors"][1]["expression"]["after"],
        json!([{"phrase":"给你的","target":"new_b","eye":null}])
    );

    // Renaming into a target that already matches the other side of a reaction is rejected.
    let colliding = json!({
        "status":"directed","viewpoint":"player","input_pages":0,
        "frames":[{"camera":"normal","cue":"cut","actors":[
            {"id":"a","x":50,"focus":true,"expression":{"initial":"old_a","after":{
                "phrase":"给你的","target":"new_a"
            }}}
        ]}]
    });
    assert!(
        document_payload(
            "nekos.adv.direction",
            2,
            &colliding.to_string(),
            Some(1),
            &|_| None,
            None,
            &renames,
        )
        .unwrap_err()
        .to_string()
        .contains("triggered expression")
    );

    let mut colliding = colliding;
    colliding["frames"][0]["actors"][0]["expression"] = json!({
        "initial":"neutral","after":[
            {"phrase":"给你的","target":"old_b"},{"phrase":"收好","target":"new_b"}
        ]
    });
    assert!(
        document_payload(
            "nekos.adv.direction",
            3,
            &colliding.to_string(),
            Some(1),
            &|_| None,
            None,
            &renames,
        )
        .unwrap_err()
        .to_string()
        .contains("triggered expression at item 2")
    );
}

#[test]
fn scenery_checks_version_and_identity_after_parsing() {
    let id = "0193210b-abcd-7001-8000-000000000001";
    let mut scene = json!({
        "route":{"status":"selected","start":"unlisted","pages":1,"input_pages":0,
                 "changes":[{"page":1,"background":"local-park","narrative":"continuous"}]},
        "locations":{"predictions":[],"additions":[{"asset":id,"visual":{
            "id":"local-park","title":"park","space":"trees","condition":"day",
            "mode":"new_place","reference":null}}]}
    });
    super::inspect_scenery(&scene).unwrap();
    for bad in [
        "x".repeat(36),
        id.replace("-7001-", "-4001-"),
        id.replace("-8000-", "-0000-"),
    ] {
        let mut invalid = scene.clone();
        invalid["locations"]["additions"][0]["asset"] = json!(bad);
        assert!(
            super::inspect_scenery(&invalid)
                .unwrap_err()
                .to_string()
                .contains("invalid ADV")
        );
    }
    let mut alias = scene["locations"]["additions"][0].clone();
    alias["visual"]["id"] = json!("local-lake");
    alias["asset"] = json!(id.to_uppercase());
    scene["locations"]["additions"]
        .as_array_mut()
        .unwrap()
        .push(alias);
    assert!(super::inspect_scenery(&scene).is_err());
}

#[test]
fn scenery_references_require_an_explicit_mode_and_an_earlier_base() {
    let inspect = |version, value: &Value| {
        document_payload(
            "nekos.adv.scenery",
            version,
            &value.to_string(),
            Some(2),
            &|_| None,
            None,
            &crate::ExpressionRenames::none(),
        )
    };
    let scene = json!({
        "route":{"status":"selected","start":"local-park","pages":2,"input_pages":0,
                 "changes":[{"page":1,"background":"local-park-night"},{"page":2,"background":"local-cafe-counter"}]},
        "locations":{"predictions":[],"additions":[
            {"asset":"0193210b-abcd-7001-8000-000000000001","visual":{
                "id":"local-park-night","title":"park","condition":"night",
                "mode":"variation","space":null,"reference":"local-park"}},
            {"asset":"0193210b-abcd-7001-8000-000000000002","visual":{
                "id":"local-cafe-counter","title":"cafe","condition":"night",
                "mode":"new_angle","space":"toward counter","reference":"cafe-day"}}
        ]}
    });
    let mut current = scene.clone();
    for change in current["route"]["changes"].as_array_mut().unwrap() {
        change["narrative"] = json!("continuous");
    }
    assert_eq!(inspect(2, &scene).unwrap(), (3, current.to_string(), false));
    assert_eq!(
        inspect(3, &current).unwrap(),
        (3, current.to_string(), false)
    );
    assert!(
        inspect(1, &scene)
            .unwrap_err()
            .to_string()
            .contains("legacy ADV")
    );
    assert!(
        inspect(4, &current)
            .unwrap_err()
            .to_string()
            .contains("version")
    );

    for (index, key, value, cause) in [
        (0, "mode", json!("new_place"), "new place"),
        (0, "mode", json!("edit"), "image mode"),
        (0, "space", json!("new layout"), "space for variation"),
        (1, "space", Value::Null, "space for new_angle"),
        (1, "space", json!(" "), "space for new_angle"),
        (1, "reference", Value::Null, "invalid ADV reference"),
        (0, "reference", json!("unlisted"), "invalid ADV reference"),
        (0, "reference", json!("../secret"), "invalid ADV reference"),
        (0, "reference", json!("local-"), "invalid ADV reference"),
        (0, "reference", json!("local-park-night"), "same-turn"),
        (0, "reference", json!("local-cafe-counter"), "same-turn"),
    ] {
        let mut invalid = scene.clone();
        invalid["locations"]["additions"][index]["visual"][key] = value;
        let err = inspect(2, &invalid).unwrap_err();
        assert!(err.to_string().contains(cause), "{err}");
    }
    for key in ["reference", "space"] {
        let mut invalid = scene.clone();
        let visual = invalid["locations"]["additions"][0]["visual"]
            .as_object_mut()
            .unwrap();
        let original = visual.remove(key).unwrap();
        visual.insert("unexpected".into(), original);
        let err = inspect(2, &invalid).unwrap_err();
        assert!(err.to_string().contains(&format!("missing ADV {key}")));
    }
}

fn empty_direction_state() -> Value {
    json!({
        "playerNear": null,
        "nearPlayer": [],
        "facing": null,
        "pan": 0,
        "leaning": []
    })
}

fn direction_actor(id: &str, x: u8) -> Value {
    json!({
        "id": id,
        "x": x,
        "focus": true,
        "expression": {
            "initial": "neutral",
            "initial_eye": null,
            "after": []
        }
    })
}

fn inspect_direction_v6(value: &Value) -> Result<(u32, String, bool)> {
    document_payload(
        "nekos.adv.direction",
        6,
        &value.to_string(),
        Some(1),
        &|_| None,
        None,
        &crate::ExpressionRenames::none(),
    )
}

#[test]
fn direction_v6_staging_accepts_valid_transitions_chaining_and_empty_reset() {
    let s0 = empty_direction_state();
    let s1 = json!({
        "playerNear": null,
        "nearPlayer": ["a"],
        "facing": null,
        "pan": 0,
        "leaning": []
    });
    let s2 = json!({
        "playerNear": null,
        "nearPlayer": ["a"],
        "facing": "b",
        "pan": -8,
        "leaning": [{"id": "b", "dir": -1}, {"id": "a", "dir": 1}]
    });
    let s3 = json!({
        "playerNear": null,
        "nearPlayer": ["c"],
        "facing": null,
        "pan": 0,
        "leaning": []
    });
    let s4 = json!({
        "playerNear": "b",
        "nearPlayer": ["c"],
        "facing": null,
        "pan": 0,
        "leaning": []
    });
    let s5 = empty_direction_state();
    let s6 = json!({
        "playerNear": null,
        "nearPlayer": [],
        "facing": "a",
        "pan": 8,
        "leaning": [{"id": "a", "dir": 1}]
    });
    let s7 = json!({
        "playerNear": null,
        "nearPlayer": [],
        "facing": "a",
        "pan": 8,
        "leaning": [{"id": "a", "dir": 1}]
    });
    let s8 = empty_direction_state();

    let doc = json!({
        "status": "directed",
        "viewpoint": "player",
        "input_pages": 0,
        "frames": [
            {
                "camera": "normal",
                "cue": "enter",
                "action": null,
                "actors": [direction_actor("a", 50)],
                "staging": {
                    "before": [],
                    "start": s0,
                    "state": s1,
                    "lens": 2,
                    "moves": [{
                        "p": 1,
                        "op": "enter_toward",
                        "who": "a",
                        "to": "玩家",
                        "side": "left",
                        "evidence": "从门口径直走到跟前"
                    }]
                }
            },
            {
                "camera": "normal",
                "cue": "enter",
                "action": null,
                "actors": [direction_actor("a", 30), direction_actor("b", 70)],
                "staging": {
                    "before": ["a"],
                    "start": s1,
                    "state": s2,
                    "lens": 2,
                    "moves": [
                        {
                            "p": 2,
                            "op": "enter",
                            "who": "b",
                            "to": null,
                            "side": "right",
                            "evidence": "推门进来"
                        },
                        {
                            "p": 2,
                            "op": "turn",
                            "who": "玩家",
                            "to": "b",
                            "side": "auto",
                            "evidence": "转头看过去"
                        },
                        {
                            "p": 2,
                            "op": "lean_hold",
                            "who": "b",
                            "to": "a",
                            "side": "auto",
                            "evidence": "俯身凑近她"
                        },
                        {
                            "p": 2,
                            "op": "lean_hold",
                            "who": "a",
                            "to": "物件",
                            "side": "auto",
                            "evidence": "探身看桌"
                        }
                    ]
                }
            },
            {
                "camera": "normal",
                "cue": "exchange",
                "action": null,
                "actors": [direction_actor("c", 30), direction_actor("b", 70)],
                "staging": {
                    "before": ["a", "b"],
                    "start": s2,
                    "state": s3,
                    "lens": 2,
                    "moves": [
                        {
                            "p": 3,
                            "op": "exit",
                            "who": "a",
                            "to": null,
                            "side": "bottom",
                            "evidence": "转身离开"
                        },
                        {
                            "p": 3,
                            "op": "enter",
                            "who": "c",
                            "to": null,
                            "side": "top",
                            "evidence": "从走廊走进来"
                        },
                        {
                            "p": 3,
                            "op": "toward",
                            "who": "c",
                            "to": "玩家",
                            "side": "auto",
                            "evidence": "快步凑到身前"
                        },
                        {
                            "p": 3,
                            "op": "straighten",
                            "who": "b",
                            "to": null,
                            "side": "auto",
                            "evidence": "直起身子"
                        },
                        {
                            "p": 3,
                            "op": "turn_back",
                            "who": "玩家",
                            "to": "b",
                            "side": "left",
                            "evidence": "转回正面"
                        }
                    ]
                }
            },
            {
                "camera": "normal",
                "cue": "hold",
                "action": null,
                "actors": [direction_actor("b", 30), direction_actor("c", 70)],
                "staging": {
                    "before": ["c", "b"],
                    "start": s3,
                    "state": s4,
                    "lens": 2,
                    "moves": [
                        {
                            "p": 4,
                            "op": "swap",
                            "who": "c",
                            "to": "b",
                            "side": "auto",
                            "evidence": "两人互换位置"
                        },
                        {
                            "p": 4,
                            "op": "toward",
                            "who": "玩家",
                            "to": "b",
                            "side": "auto",
                            "evidence": "我迈近一步"
                        }
                    ]
                }
            },
            {
                "camera": "empty",
                "cue": "exit",
                "action": null,
                "actors": [],
                "staging": {
                    "before": ["b", "c"],
                    "start": s4,
                    "state": s5,
                    "lens": 0,
                    "moves": [{
                        "p": 5,
                        "op": "exit",
                        "who": "b",
                        "to": null,
                        "side": "left",
                        "evidence": "走出门外"
                    }]
                }
            },
            {
                "camera": "normal",
                "cue": "cut",
                "action": null,
                "actors": [direction_actor("a", 50)],
                "staging": {
                    "before": [],
                    "start": s5,
                    "state": s6,
                    "lens": 1,
                    "moves": [
                        {
                            "p": 6,
                            "op": "turn",
                            "who": "玩家",
                            "to": "a",
                            "side": "left",
                            "evidence": "往左转头"
                        },
                        {
                            "p": 6,
                            "op": "lean_hold",
                            "who": "a",
                            "to": null,
                            "side": "auto",
                            "evidence": "原地前倾"
                        }
                    ]
                }
            },
            {
                "camera": "normal",
                "cue": "cut",
                "action": null,
                "actors": [direction_actor("a", 30), direction_actor("b", 70)],
                "staging": {
                    "before": ["a"],
                    "start": s6,
                    "state": s7,
                    "lens": 2,
                    "moves": [
                        {
                            "p": 7,
                            "op": "join",
                            "who": "b",
                            "to": "a",
                            "side": "auto",
                            "evidence": "靠到她身旁"
                        },
                        {
                            "p": 7,
                            "op": "bow",
                            "who": "b",
                            "to": "玩家",
                            "side": "auto",
                            "evidence": "欠身致意"
                        }
                    ]
                }
            },
            {
                "camera": "empty",
                "cue": "cut",
                "action": null,
                "actors": [],
                "staging": {
                    "before": ["a", "b"],
                    "start": s7,
                    "state": s8,
                    "lens": 0,
                    "moves": [{
                        "p": 8,
                        "op": "join_before",
                        "who": "b",
                        "to": "a",
                        "side": "auto",
                        "evidence": "先凑过去再移开视线"
                    }]
                }
            }
        ]
    });

    assert_eq!(
        inspect_direction_v6(&doc).unwrap(),
        (6, doc.to_string(), false)
    );
}

#[test]
fn direction_v6_staging_rejects_corrupt_frames_chaining_and_moves() {
    let base_frame = |cue: &str, actors: Value, staging: Value| {
        let camera = match actors.as_array().unwrap().len() {
            0 => "empty",
            1 | 2 => "normal",
            _ => "group",
        };
        json!({
            "camera": camera,
            "cue": cue,
            "action": null,
            "actors": actors,
            "staging": staging
        })
    };
    let wrap = |frames: Value| {
        json!({
            "status": "directed",
            "viewpoint": "player",
            "input_pages": 0,
            "frames": frames
        })
    };
    let valid_staging = |before: Value, start: Value, state: Value, lens: u64, moves: Value| {
        json!({
            "before": before,
            "start": start,
            "state": state,
            "lens": lens,
            "moves": moves
        })
    };

    // Mixed null and non-null staging across frames (both orders).
    let f_null = base_frame("cut", json!([direction_actor("a", 50)]), Value::Null);
    let f_staged = base_frame(
        "hold",
        json!([direction_actor("a", 50)]),
        valid_staging(
            json!(["a"]),
            empty_direction_state(),
            empty_direction_state(),
            1,
            json!([]),
        ),
    );
    assert!(
        inspect_direction_v6(&wrap(json!([f_null.clone(), f_staged.clone()])))
            .unwrap_err()
            .to_string()
            .contains("mixed")
    );
    assert!(
        inspect_direction_v6(&wrap(json!([f_staged.clone(), f_null])))
            .unwrap_err()
            .to_string()
            .contains("mixed")
    );

    // Missing or extra key in staging.
    for key in ["before", "start", "state", "moves", "lens"] {
        let mut bad = f_staged.clone();
        bad["staging"].as_object_mut().unwrap().remove(key);
        assert!(
            inspect_direction_v6(&wrap(json!([bad]))).is_err(),
            "missing staging key {key}"
        );
    }
    {
        let mut bad = f_staged.clone();
        bad["staging"]["extra"] = json!(1);
        assert!(inspect_direction_v6(&wrap(json!([bad]))).is_err());
    }

    // Broken frame-to-frame `before` and `start` chaining.
    let f1 = base_frame(
        "enter",
        json!([direction_actor("a", 50)]),
        valid_staging(
            json!([]),
            empty_direction_state(),
            json!({"playerNear": null, "nearPlayer": ["a"], "facing": null, "pan": 0, "leaning": []}),
            1,
            json!([{"p": 1, "op": "enter_toward", "who": "a", "to": "玩家", "side": "auto", "evidence": "走进来"}]),
        ),
    );
    let mut bad_before = base_frame(
        "cut",
        json!([direction_actor("a", 50)]),
        valid_staging(
            json!([]),
            f1["staging"]["state"].clone(),
            f1["staging"]["state"].clone(),
            1,
            json!([]),
        ),
    );
    assert!(
        inspect_direction_v6(&wrap(json!([f1.clone(), bad_before.clone()])))
            .unwrap_err()
            .to_string()
            .contains("before continuity")
    );
    bad_before["staging"]["before"] = json!(["a"]);
    bad_before["cue"] = json!("hold");
    bad_before["staging"]["start"] = empty_direction_state();
    bad_before["staging"]["state"] = empty_direction_state();
    assert!(
        inspect_direction_v6(&wrap(json!([f1, bad_before])))
            .unwrap_err()
            .to_string()
            .contains("start continuity")
    );

    // Invalid leaning entries, pan/facing, lens, and empty-cast non-empty state.
    for bad_state in [
        json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": ["a"]}),
        json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": [{"id": "a", "dir": 0}]}),
        json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": [{"id": "a", "dir": 2}]}),
        json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": [{"id": "a"}]}),
        json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": [{"id": "a", "dir": 1, "extra": 1}]}),
        json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": [{"id": "a", "dir": 1}, {"id": "a", "dir": -1}]}),
        json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 8, "leaning": []}),
        json!({"playerNear": null, "nearPlayer": [], "facing": "a", "pan": 0, "leaning": []}),
        json!({"playerNear": null, "nearPlayer": [], "facing": "a", "pan": 4, "leaning": []}),
        json!({"playerNear": null, "nearPlayer": [], "facing": "a", "pan": 8.0, "leaning": []}),
    ] {
        let f = base_frame(
            "hold",
            json!([direction_actor("a", 50)]),
            valid_staging(json!(["a"]), bad_state.clone(), bad_state, 1, json!([])),
        );
        assert!(inspect_direction_v6(&wrap(json!([f]))).is_err());
    }

    // Empty cast with non-empty state or non-zero lens.
    let non_empty_state =
        json!({"playerNear": null, "nearPlayer": ["a"], "facing": null, "pan": 0, "leaning": []});
    assert!(
        inspect_direction_v6(&wrap(json!([base_frame(
            "cut",
            json!([]),
            valid_staging(
                json!(["a"]),
                non_empty_state.clone(),
                non_empty_state.clone(),
                0,
                json!([])
            )
        )])))
        .is_err()
    );
    assert!(
        inspect_direction_v6(&wrap(json!([base_frame(
            "cut",
            json!([]),
            valid_staging(
                json!(["a"]),
                non_empty_state,
                empty_direction_state(),
                1,
                json!([])
            )
        )])))
        .is_err()
    );

    // Invalid cue with null and non-null staging.
    assert!(
        inspect_direction_v6(&wrap(json!([base_frame(
            "exchange",
            json!([direction_actor("a", 50)]),
            Value::Null
        )])))
        .is_err()
    );
    assert!(
        inspect_direction_v6(&wrap(json!([base_frame(
            "cut",
            json!([direction_actor("a", 50)]),
            valid_staging(
                json!(["a"]),
                empty_direction_state(),
                empty_direction_state(),
                1,
                json!([])
            )
        )])))
        .is_err()
    );
    assert!(
        inspect_direction_v6(&wrap(json!([base_frame(
            "hold",
            json!([direction_actor("a", 50)]),
            valid_staging(
                json!([]),
                empty_direction_state(),
                json!({"playerNear": null, "nearPlayer": ["a"], "facing": null, "pan": 0, "leaning": []}),
                1,
                json!([{"p": 1, "op": "enter_toward", "who": "a", "to": "玩家", "side": "auto", "evidence": "走进"}])
            )
        )])))
        .is_err()
    );

    // Invalid move fields, wrong lean_hold dir, and forbidden side/to combinations.
    for (label, cue, before, actors, start, state, moves) in [
        (
            "enter_toward with null to",
            "enter",
            json!([]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            json!({"playerNear": null, "nearPlayer": ["a"], "facing": null, "pan": 0, "leaning": []}),
            json!([{"p": 1, "op": "enter_toward", "who": "a", "to": null, "side": "auto", "evidence": "走进"}]),
        ),
        (
            "wrong lean_hold dir for x > aim",
            "hold",
            json!(["a", "b"]),
            json!([direction_actor("a", 30), direction_actor("b", 70)]),
            empty_direction_state(),
            json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": [{"id": "b", "dir": 1}]}),
            json!([{"p": 1, "op": "lean_hold", "who": "b", "to": "a", "side": "auto", "evidence": "俯身"}]),
        ),
        (
            "wrong lean_hold dir for x == 50 aim == 50",
            "hold",
            json!(["a"]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            json!({"playerNear": null, "nearPlayer": [], "facing": null, "pan": 0, "leaning": [{"id": "a", "dir": -1}]}),
            json!([{"p": 1, "op": "lean_hold", "who": "a", "to": "玩家", "side": "auto", "evidence": "俯身"}]),
        ),
        (
            "toward with non-auto side",
            "hold",
            json!(["a"]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            json!({"playerNear": null, "nearPlayer": ["a"], "facing": null, "pan": 0, "leaning": []}),
            json!([{"p": 1, "op": "toward", "who": "a", "to": "玩家", "side": "left", "evidence": "走近"}]),
        ),
        (
            "turn with top side",
            "hold",
            json!(["a"]),
            json!([direction_actor("a", 30)]),
            empty_direction_state(),
            json!({"playerNear": null, "nearPlayer": [], "facing": "a", "pan": 8, "leaning": []}),
            json!([{"p": 1, "op": "turn", "who": "玩家", "to": "a", "side": "top", "evidence": "转头"}]),
        ),
        (
            "evidence with BOM whitespace",
            "enter",
            json!([]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            empty_direction_state(),
            json!([{"p": 1, "op": "enter", "who": "a", "to": null, "side": "auto", "evidence": "\u{feff}走进"}]),
        ),
        (
            "wrong move page index",
            "enter",
            json!([]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            empty_direction_state(),
            json!([{"p": 2, "op": "enter", "who": "a", "to": null, "side": "auto", "evidence": "走进"}]),
        ),
        (
            "conflicting turn and turn_back",
            "hold",
            json!(["a"]),
            json!([direction_actor("a", 30)]),
            empty_direction_state(),
            empty_direction_state(),
            json!([
                {"p": 1, "op": "turn", "who": "玩家", "to": "a", "side": "left", "evidence": "转头"},
                {"p": 1, "op": "turn_back", "who": "玩家", "to": "a", "side": "auto", "evidence": "转回"}
            ]),
        ),
        (
            "conflicting toward and back",
            "hold",
            json!(["a"]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            empty_direction_state(),
            json!([
                {"p": 1, "op": "toward", "who": "a", "to": "玩家", "side": "auto", "evidence": "走近"},
                {"p": 1, "op": "back", "who": "a", "to": "玩家", "side": "auto", "evidence": "退回"}
            ]),
        ),
        (
            "conflicting enter and enter_toward",
            "enter",
            json!([]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            json!({"playerNear": null, "nearPlayer": ["a"], "facing": null, "pan": 0, "leaning": []}),
            json!([
                {"p": 1, "op": "enter", "who": "a", "to": null, "side": "auto", "evidence": "进门"},
                {"p": 1, "op": "enter_toward", "who": "a", "to": "玩家", "side": "auto", "evidence": "走近"}
            ]),
        ),
        (
            "conflicting enter_toward and toward",
            "enter",
            json!([]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            json!({"playerNear": null, "nearPlayer": ["a"], "facing": null, "pan": 0, "leaning": []}),
            json!([
                {"p": 1, "op": "enter_toward", "who": "a", "to": "玩家", "side": "auto", "evidence": "进门"},
                {"p": 1, "op": "toward", "who": "a", "to": "玩家", "side": "auto", "evidence": "再靠近"}
            ]),
        ),
        (
            "conflicting enter_toward and back",
            "enter",
            json!([]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            empty_direction_state(),
            json!([
                {"p": 1, "op": "enter_toward", "who": "a", "to": "玩家", "side": "auto", "evidence": "进门"},
                {"p": 1, "op": "back", "who": "a", "to": "玩家", "side": "auto", "evidence": "后退"}
            ]),
        ),
        (
            "conflicting multi-gesture same who",
            "hold",
            json!(["a"]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            empty_direction_state(),
            json!([
                {"p": 1, "op": "lean", "who": "a", "to": "物件", "side": "auto", "evidence": "探身"},
                {"p": 1, "op": "bow", "who": "a", "to": "玩家", "side": "auto", "evidence": "鞠躬"}
            ]),
        ),
        (
            "overlapping swap",
            "hold",
            json!(["a", "b", "c"]),
            json!([
                direction_actor("c", 25),
                direction_actor("a", 50),
                direction_actor("b", 75)
            ]),
            empty_direction_state(),
            empty_direction_state(),
            json!([
                {"p": 1, "op": "swap", "who": "a", "to": "b", "side": "auto", "evidence": "甲乙换位"},
                {"p": 1, "op": "swap", "who": "b", "to": "c", "side": "auto", "evidence": "乙丙换位"}
            ]),
        ),
        (
            "overlapping travel evidence same who",
            "enter",
            json!([]),
            json!([direction_actor("a", 50)]),
            empty_direction_state(),
            json!({"playerNear": null, "nearPlayer": ["a"], "facing": null, "pan": 0, "leaning": []}),
            json!([
                {"p": 1, "op": "enter", "who": "a", "to": null, "side": "auto", "evidence": "走近"},
                {"p": 1, "op": "toward", "who": "a", "to": "玩家", "side": "auto", "evidence": "走近我"}
            ]),
        ),
    ] {
        let f = base_frame(
            cue,
            actors.clone(),
            valid_staging(
                before,
                start,
                state,
                actors.as_array().unwrap().len() as u64,
                moves,
            ),
        );
        assert!(
            inspect_direction_v6(&wrap(json!([f]))).is_err(),
            "expected failure for case: {label}"
        );
    }
}
