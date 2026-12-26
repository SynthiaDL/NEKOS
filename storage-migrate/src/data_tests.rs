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
        )
    };
    let mut current = json!({
        "status":"directed","viewpoint":"player","input_pages":0,
        "frames":[{"camera":"normal","cue":"cut","actors":[
            {"id":"a","x":30,"focus":true,"expression":{"initial":"smile","after":null}},
            {"id":"b","x":70,"focus":true,"expression":{"initial":"neutral","after":{
                "phrase":"给你的","target":"surprise_2"
            }}}
        ]}]
    });
    assert_eq!(
        inspect(2, &current).unwrap(),
        (2, current.to_string(), false)
    );
    assert!(
        inspect(1, &current)
            .unwrap_err()
            .to_string()
            .contains("legacy expression")
    );
    assert!(
        inspect(3, &current)
            .unwrap_err()
            .to_string()
            .contains("version")
    );
    for (expression, cause) in [
        (Value::Null, "mixed idle"),
        (json!({"initial":"smile"}), "initial expression"),
        (
            json!({"initial":"../smile","after":null}),
            "initial expression",
        ),
        (
            json!({"initial":"smile","after":null,"extra":1}),
            "initial expression",
        ),
        (
            json!({"initial":"smile","after":{"phrase":"你","target":"smile"}}),
            "triggered expression",
        ),
        (
            json!({"initial":"smile","after":{"phrase":"你 ","target":"neutral"}}),
            "triggered expression",
        ),
        (
            json!({"initial":"smile","after":{"phrase":"\u{feff}你","target":"neutral"}}),
            "triggered expression",
        ),
        (
            json!({"initial":"smile","after":{"phrase":"你","target":"!"}}),
            "triggered expression",
        ),
    ] {
        current["frames"][0]["actors"][1]["expression"] = expression;
        let err = inspect(2, &current).unwrap_err();
        assert!(err.to_string().contains(cause), "{err}");
    }
    let slot = current["frames"][0]["actors"][1].as_object_mut().unwrap();
    assert!(slot.remove("expression").is_some());
    assert!(
        inspect(2, &current)
            .unwrap_err()
            .to_string()
            .contains("slot")
    );
}

#[test]
fn scenery_checks_version_and_identity_after_parsing() {
    let id = "0193210b-abcd-7001-8000-000000000001";
    let mut scene = json!({
        "route":{"status":"selected","start":"unlisted","pages":1,"input_pages":0,
                 "changes":[{"page":1,"background":"local-park"}]},
        "locations":{"predictions":[],"additions":[{"asset":id,"visual":{
            "id":"local-park","title":"park","space":"trees","condition":"day"}}]}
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
