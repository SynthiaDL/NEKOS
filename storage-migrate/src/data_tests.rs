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
    for data in [
        json!({"status":"unavailable"}),
        json!({"status":"selected","start":"living-dawn","pages":3,"input_pages":1,"changes":[{"page":2,"background":"unlisted"}]}),
    ] {
        let raw = data.to_string();
        assert_eq!(inspect(1, &raw).unwrap(), (1, raw.clone(), false));
        assert!(
            inspect(2, &raw)
                .unwrap_err()
                .to_string()
                .contains("version")
        );
    }
    let bad = json!({"status":"selected","start":"unlisted","pages":2,"input_pages":1,"changes":[{"page":3,"background":"shop-day"}]});
    assert!(
        inspect(1, &bad.to_string())
            .unwrap_err()
            .to_string()
            .contains("page order")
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
    assert_eq!(inspect(3, &old).unwrap(), (5, current.to_string(), false));
    assert_eq!(inspect(4, &v4).unwrap(), (5, current.to_string(), false));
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
        assert_eq!(migrated, previous);
    }
    assert!(inspect(4, &old).is_err());
    assert!(inspect(3, &v4).is_err());
    assert!(inspect(4, &current).is_err());
    assert!(inspect(5, &v4).is_err());
    assert_eq!(
        inspect(2, &legacy).unwrap(),
        (5, current.to_string(), false)
    );
    assert_eq!(
        inspect(5, &current).unwrap(),
        (5, current.to_string(), false)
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
        inspect(6, &current)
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
        inspect(5, &current).unwrap(),
        (5, current.to_string(), false)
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
        let err = inspect(5, &current).unwrap_err();
        assert!(err.to_string().contains(cause), "{err}");
    }
    let slot = current["frames"][0]["actors"][1].as_object_mut().unwrap();
    assert!(slot.remove("expression").is_some());
    assert!(
        inspect(5, &current)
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
    assert_eq!(ver, 5);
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
                 "changes":[{"page":1,"background":"local-park"}]},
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
    assert_eq!(inspect(2, &scene).unwrap(), (2, scene.to_string(), false));
    assert!(
        inspect(1, &scene)
            .unwrap_err()
            .to_string()
            .contains("legacy ADV")
    );
    assert!(
        inspect(3, &scene)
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
