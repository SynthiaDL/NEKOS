use super::*;
use serde_json::json;

#[test]
fn sparse_changes_require_increasing_in_range_pages_and_real_transitions() {
    let timeline = Timeline::new(crate::catalog_fixture::catalog());
    let selection = || Selection {
        timeline: &timeline,
        painting: None,
        viewpoint: "甲",
        start: "living-dawn",
        input_pages: 1,
        page_count: 3,
    };
    let schema = boundary::schema().unwrap();
    for changes in [
        json!([{"page":0,"narrative":"continuous","background":"shop-day"}]),
        json!([{"page":4,"narrative":"continuous","background":"shop-day"}]),
        json!([{"page":1,"narrative":"continuous","background":"../secret"}]),
        json!([{"page":1,"narrative":"continuous","background":"living-dawn"}]),
        json!([{"page":2,"narrative":"continuous","background":"shop-day"},{"page":2,"narrative":"continuous","background":"unlisted"}]),
        json!([{"page":2,"narrative":"continuous","background":"shop-day"},{"page":1,"narrative":"continuous","background":"unlisted"}]),
        json!([{"page":2,"narrative":"continuous","background":"shop-day","url":"extra"}]),
    ] {
        assert!(
            selection()
                .accept(json!({"changes":changes}), &schema)
                .is_err()
        );
    }
    let answer = json!({"changes":[
        {"page":1,"narrative":"continuous","background":"shop-day"},
        {"page":2,"narrative":"continuous","background":"unlisted"},
        {"page":3,"narrative":"continuous","background":"living-dawn"}
    ]});
    let (track, warning) = selection().accept(answer, &schema).unwrap();
    assert!(warning.is_none());
    assert_eq!(
        track.transitions().unwrap(),
        [Some(Transition::Cut), None, None]
    );
    assert_eq!(
        track.backgrounds().unwrap(),
        [
            Some("/adv/shop-day.png"),
            None,
            Some("/adv/living-dawn.png")
        ]
    );
}

#[test]
fn narrative_and_camera_jointly_determine_the_arrival_page_on_both_protocols() {
    use Transition::*;
    let timeline = Timeline::new(crate::catalog_fixture::catalog());
    let paint = test_painting(false);
    for (painting, schema) in [
        (None, boundary::schema().unwrap()),
        (Some(&paint), boundary::expanded_schema().unwrap()),
    ] {
        let accept = |start, changes| {
            let mut response = json!({"changes":changes});
            if painting.is_some() {
                response["additions"] = json!([]);
                response["predictions"] = json!([]);
            }
            Selection {
                timeline: &timeline,
                painting,
                viewpoint: "甲",
                start,
                input_pages: 1,
                page_count: 7,
            }
            .accept(response, &schema)
        };
        let changes = json!([
            {"page":1,"background":"living-morning","narrative":"continuous"},
            {"page":2,"background":"living-dawn","narrative":"light"},
            {"page":3,"background":"living-morning","narrative":"skip"},
            {"page":4,"background":"living-morning","narrative":"skip"},
            {"page":6,"background":"shop-day","narrative":"door"},
            {"page":7,"background":"living-morning","narrative":"travel"}
        ]);
        let (track, warning) = accept("living-dawn", changes).unwrap();
        assert!(warning.is_none());
        assert!(track.frames().is_none());
        assert_eq!(
            track.transitions().unwrap(),
            [
                Some(Gradual),
                Some(Light),
                Some(Skip),
                Some(Skip),
                None,
                Some(Door),
                Some(Travel)
            ]
        );
        let frames = track.backgrounds().unwrap();
        assert_eq!(frames[2..5], [Some("/adv/living-morning.png"); 3]);
        assert_eq!(
            track.details()["transitions"],
            json!(["gradual", "light", "skip", "skip", null, "door", "travel"])
        );
        assert!(
            track
                .summary()
                .contains("第 4 页 → living-morning（跳时慢淡黑）")
        );
        assert!(json!(track).get("transitions").is_none());

        for (start, target, narrative, reason) in [
            ("living-dawn", "living-morning", "door", "不同地点"),
            ("living-dawn", "living-morning", "travel", "不同地点"),
            ("living-dawn", "shop-day", "light", "同机位"),
            ("living-dawn", "living-dawn", "light", "重复"),
            ("living-dawn", "unlisted", "skip", "unlisted"),
            ("unlisted", "unlisted", "skip", "unlisted"),
            ("unlisted", "shop-day", "travel", "unlisted"),
            ("living-dawn", "unknown", "skip", "未知目标背景"),
            ("living-dawn", "shop-day", "cut", "schema"),
        ] {
            let error = accept(
                start,
                json!([{"page":1,"background":target,"narrative":narrative}]),
            )
            .unwrap_err();
            assert!(error.to_string().contains(reason), "{error}");
        }
        let old = accept(
            "living-dawn",
            json!([{"page":1,"background":"living-morning"}]),
        )
        .unwrap_err();
        assert!(old.to_string().contains("schema"), "{old}");
        let conflict = accept(
            "living-dawn",
            json!([
                {"page":1,"background":"living-dawn","narrative":"skip"},
                {"page":1,"background":"shop-day","narrative":"door"}
            ]),
        )
        .unwrap_err();
        assert!(conflict.to_string().contains("换景页码"), "{conflict}");
    }
}

#[test]
fn a_predicted_variation_is_classified_by_the_previous_picture_only_when_shown() {
    let mut timeline = Timeline::new(crate::catalog_fixture::catalog());
    let paint = test_painting(true);
    let schema = boundary::expanded_schema().unwrap();
    let select = |timeline: &Timeline, start, answer| {
        Selection {
            timeline,
            painting: Some(&paint),
            viewpoint: "甲",
            start,
            input_pages: 0,
            page_count: 1,
        }
        .accept(answer, &schema)
    };
    let forecast = json!({
        "changes":[],"predictions":["local-reverse","local-night"],
        "additions":[
            {"id":"local-reverse","mode":"new_angle","title":"反打","condition":"白天",
             "reference":"living-dawn","space":"朝门"},
            {"id":"local-night","mode":"variation","title":"夜色","condition":"夜晚",
             "reference":"living-dawn","space":null}
        ]
    });
    let (first, _) = select(&timeline, "living-morning", forecast).unwrap();
    assert_eq!(first.transitions().unwrap(), [None]);
    let night = first.jobs().find(|j| j.title() == "夜色").unwrap().id();
    timeline.insert("a".into(), first);
    assert!(!timeline.arrived(night));
    let arrive = |background: &str, narrative: &str| {
        json!({
            "changes":[{"page":1,"background":background,"narrative":narrative}],
            "predictions":[],"additions":[]
        })
    };
    for (start, narrative, expected) in [
        ("living-dawn", "continuous", Transition::Gradual),
        ("local-reverse", "continuous", Transition::Cut),
        ("shop-day", "door", Transition::Door),
        ("shop-day", "travel", Transition::Travel),
        ("shop-day", "skip", Transition::Skip),
        ("local-night", "skip", Transition::Skip),
    ] {
        let mut branch = timeline.clone();
        let (source, _) = select(&branch, "living-morning", arrive(start, "continuous")).unwrap();
        branch.insert("b".into(), source);
        let (track, warning) = select(&branch, start, arrive("local-night", narrative)).unwrap();
        assert!(warning.is_none());
        assert_eq!(track.transitions().unwrap(), [Some(expected)]);
        assert_eq!(track.jobs().count(), 1);
        assert_eq!(track.jobs().next().unwrap().id(), night);
        branch.insert("c".into(), track);
        assert!(branch.arrived(night));
        assert!(!timeline.arrived(night));
    }
    let mut invalid = arrive("local-night", "light");
    invalid["predictions"] = json!(["local-missing"]);
    let error = select(&timeline, "local-reverse", invalid).unwrap_err();
    assert!(error.to_string().contains("同机位"), "{error}");
    let error = select(&timeline, "local-reverse", arrive("local-night", "travel")).unwrap_err();
    assert!(error.to_string().contains("不同地点"), "{error}");
}

#[test]
fn background_ids_match_the_packaging_and_preview_contract() {
    let cases: Vec<(String, bool)> = serde_json::from_str(include_str!(
        "../../../tests/fixtures/adv-background-ids.json"
    ))
    .unwrap();
    let assets = std::path::Path::new("tests/fixtures/config/assets");
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("manifest.json");
    for (id, accepted) in cases {
        let data = json!({
            "spaces":{"test":"window"},
            "scenes":{"opening":id},
            "backgrounds":[{"id":id,"place":"test","title":"room","condition":"day"}]
        });
        std::fs::write(&manifest, data.to_string()).unwrap();
        if accepted {
            std::fs::copy(
                assets.join("backgrounds/shop-day.png"),
                dir.path().join(format!("{id}.png")),
            )
            .unwrap();
        }
        let result = Catalog::load(
            &manifest,
            &assets.join("characters/v1-internal/manifest.json"),
            "fixture",
            "Offline fixture",
        );
        if accepted {
            let url = format!("/adv/{id}.png");
            assert!(result.unwrap().background(&url).is_some());
        } else {
            let error = result.unwrap_err();
            assert!(
                error.to_string().contains("背景条目无效"),
                "{id:?}: {error}"
            );
        }
    }
}

#[test]
fn page_boundaries_match_web_reader() {
    let samples: Vec<(String, Vec<String>)> =
        serde_json::from_str(include_str!("../../../tests/fixtures/adv-pages.json")).unwrap();
    for (raw, pages) in samples {
        assert_eq!(paragraphs(&raw), pages);
    }
}

fn test_painting(predict: bool) -> Painting<Checked> {
    let mut raw: toml::Value =
        toml::from_str(include_str!("../../../tests/fixtures/config/runtime.toml")).unwrap();
    *raw["adv"]["images"]["policy"].get_mut("predict").unwrap() = predict.into();
    let policy: Policy = raw["adv"]["images"]["policy"].clone().try_into().unwrap();
    Painting::new(
        "model".into(),
        "low".into(),
        "art".into(),
        policy.check().unwrap(),
    )
    .check()
    .unwrap()
}

#[test]
fn discovery_enforces_privacy_prediction_and_identity_before_commit() {
    let painting = test_painting(false);
    let timeline = Timeline::new(crate::catalog_fixture::catalog());
    let accept = |answer| {
        Selection {
            timeline: &timeline,
            painting: Some(&painting),
            viewpoint: "主控",
            start: "living-dawn",
            input_pages: 0,
            page_count: 1,
        }
        .accept(answer, &boundary::expanded_schema().unwrap())
    };
    let valid = json!({"id":"local-park","title":"公园","mode":"new_place","reference":null,"space":"树下的石板路","condition":"清晨"});
    let visit = |place| json!({"changes":[{"page":1,"narrative":"continuous","background":"local-park"}],"predictions":[],"additions":[place]});
    assert!(accept(visit(valid.clone())).is_ok());
    let mut angle = valid.clone();
    angle["mode"] = json!("new_angle");
    angle["reference"] = json!("living-dawn");
    let (track, _) = accept(visit(angle.clone())).unwrap();
    let job = track.jobs().next().unwrap();
    assert_eq!(job.reference_id(), Some("living-morning"));
    assert!(!job.permits_player("facing"));
    angle["reference"] = json!("shop-day");
    let (no_view, _) = accept(visit(angle)).unwrap();
    let prompt = painting.prompt(no_view.jobs().next().unwrap());
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(prompt.lines().last().unwrap()).unwrap(),
        json!({"mode":"new_angle","space":"树下的石板路","condition":"清晨"})
    );
    for field in ["reference", "space", "mode"] {
        let mut missing = valid.clone();
        missing.as_object_mut().unwrap().remove(field).unwrap();
        assert!(accept(visit(missing)).is_err(), "{field}");
    }
    for (mode, reference, space) in [
        ("new_place", None, None),
        ("new_place", Some("shop-day"), Some("石板路")),
        ("new_angle", None, Some("石板路")),
        ("new_angle", Some("shop-day"), None),
        ("variation", None, None),
        ("variation", Some("shop-day"), Some("石板路")),
        ("variation", Some("local-park"), None),
        ("variation", Some("unlisted"), None),
        ("variation", Some("../shop-day.png"), None),
    ] {
        let mut bad = valid.clone();
        bad["mode"] = json!(mode);
        bad["reference"] = json!(reference);
        bad["space"] = json!(space);
        assert!(
            accept(visit(bad)).is_err(),
            "{mode}, {reference:?}, {space:?}"
        );
    }
    let (track, warning) =
        accept(json!({"changes":[],"predictions":["local-park"],"additions":[valid]})).unwrap();
    assert!(warning.unwrap().contains("预算"));
    assert!(track.jobs().next().is_none());
    assert_eq!(track.details()["locations"]["additions"], json!([]));
    for bad in [
        json!({"changes":[],"predictions":[],"additions":[valid]}),
        json!({"changes":[{"page":1,"narrative":"continuous","background":"local-other"}],"predictions":[],"additions":[]}),
        json!({"changes":[{"page":1,"narrative":"continuous","background":"local-park"}],"predictions":[],"additions":[valid,valid]}),
    ] {
        assert!(accept(bad).is_err());
    }
    for text in [
        "https://example.com",
        "主控在车站",
        "甲：对话",
        "花园\n旁白",
    ] {
        let mut place = valid.clone();
        place["space"] = json!(text);
        assert!(accept(visit(place)).is_err());
    }
}

#[test]
fn builtin_forecasts_need_no_job_and_cannot_erase_the_selected_route() {
    let schema = boundary::expanded_schema().unwrap();
    let mut timeline = Timeline::new(crate::catalog_fixture::catalog());
    let accept = |timeline: &Timeline, start: &str, predict: bool, answer| {
        let painting = test_painting(predict);
        Selection {
            timeline,
            painting: Some(&painting),
            viewpoint: "甲",
            start,
            input_pages: 1,
            page_count: 2,
        }
        .accept(answer, &schema)
    };
    let place = |id: &str| {
        json!({
            "id":id,"title":"花园","mode":"new_place","reference":null,
            "space":"石桥","condition":"晴天"
        })
    };
    let mixed = json!({
        "changes":[{"page":2,"narrative":"continuous","background":"local-garden"}],
        "additions":[place("local-garden"),place("local-park")],
        "predictions":["shop-day","local-park"]
    });
    let (first, warning) = accept(&timeline, "living-morning", true, mixed).unwrap();
    assert!(warning.is_none());
    assert_eq!(
        first.details()["locations"]["predictions"],
        json!(["local-park"])
    );
    assert_eq!(first.jobs().count(), 2);
    assert_eq!(first.jobs().filter(|j| j.predicted()).count(), 1);
    let url = first.backgrounds().unwrap()[1].unwrap().to_owned();
    timeline.insert("a".into(), first);

    let stay = |ids| json!({"changes":[],"additions":[],"predictions":ids});
    let builtin = stay(json!(["living-dawn"]));
    let (next, warning) = accept(&timeline, "local-garden", true, builtin.clone()).unwrap();
    assert!(warning.is_none());
    assert_eq!(next.backgrounds().unwrap(), [Some(url.as_str()); 2]);
    assert_eq!(next.details()["locations"]["predictions"], json!([]));
    assert_eq!(next.jobs().count(), 1);
    assert!(!next.jobs().next().unwrap().predicted());

    for (predict, answer, reason) in [
        (false, builtin, "预算"),
        (true, stay(json!(vec!["shop-day"; 4])), "预算"),
        (true, stay(json!(["shop-day", "unknown"])), "未登记"),
        (true, stay(json!(["local-missing"])), "未登记"),
        (true, stay(json!(["unlisted"])), "未登记"),
        (true, stay(json!(["local-park", "local-park"])), "重复"),
        (true, stay(json!(["local-garden"])), "已实际到达"),
        (true, stay(json!(["local-park", 1])), "schema"),
        (true, stay(json!({"id":"local-park"})), "schema"),
    ] {
        let (track, warning) = accept(&timeline, "local-garden", predict, answer).unwrap();
        let warning = warning.unwrap();
        assert!(warning.contains(reason), "{warning}");
        assert_eq!(track.details(), next.details());
        assert_eq!(track.jobs().count(), 1);
        assert!(!track.jobs().next().unwrap().predicted());
    }
}

#[test]
fn rejected_forecasts_grant_no_access_and_cannot_hide_broken_arrivals() {
    let painting = test_painting(true);
    let mut timeline = Timeline::new(crate::catalog_fixture::catalog());
    let schema = boundary::expanded_schema().unwrap();
    let accept = |timeline: &Timeline, answer| {
        Selection {
            timeline,
            painting: Some(&painting),
            viewpoint: "青空",
            start: "living-morning",
            input_pages: 0,
            page_count: 4,
        }
        .accept(answer, &schema)
    };
    let place = |id: &str| {
        json!({
            "id":id,"title":"花园","mode":"new_place","reference":null,
            "space":"石桥","condition":"晴天"
        })
    };
    let answer = json!({
        "changes":[{"page":2,"narrative":"continuous","background":"local-park"},{"page":3,"narrative":"continuous","background":"shop-day"}],
        "additions":[place("local-park"),place("local-pier")],
        "predictions":["local-pier"]
    });
    for (field, bad, reason) in [
        ("space", json!("青空在花园"), "空景包含主控名"),
        ("reference", json!("local-unknown"), "未登记的参考背景"),
        ("mode", json!("variation"), "出图类型"),
        ("condition", json!(false), "schema"),
    ] {
        let mut forecast = answer.clone();
        forecast["additions"][1][field] = bad.clone();
        let (track, warning) = accept(&timeline, forecast).unwrap();
        assert!(warning.unwrap().contains(reason));
        let frames = track.backgrounds().unwrap();
        assert_eq!(frames[0], Some("/adv/living-morning.png"));
        assert!(frames[1].unwrap().starts_with("/api/adv/"));
        assert_eq!(frames[2..], [Some("/adv/shop-day.png"); 2]);
        assert_eq!(track.jobs().count(), 1);
        assert!(!track.jobs().next().unwrap().predicted());

        let mut arrival = answer.clone();
        arrival["additions"][0][field] = bad;
        arrival["predictions"] = json!(["local-pier", "local-missing"]);
        let error = accept(&timeline, arrival).unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
    }
    // Rejection covers the whole optional batch. No orphan additions, future
    // references, or authority to read any of the discarded forecasts survive.
    let mut rejected = answer.clone();
    rejected["predictions"] = json!(["local-pier", "local-missing"]);
    let (track, warning) = accept(&timeline, rejected).unwrap();
    assert!(warning.unwrap().contains("未登记"));
    assert_eq!(track.details()["locations"]["predictions"], json!([]));
    let only_arrival = track.jobs().next().unwrap().id();
    timeline.insert("a".into(), track);
    assert_eq!(timeline.registry_len(), 1);
    assert_eq!(timeline.image_ids(true).collect::<Vec<_>>(), [only_arrival]);
    let missing = json!({
        "changes":[{"page":1,"narrative":"continuous","background":"local-pier"}],
        "additions":[],"predictions":["local-unknown"]
    });
    assert!(
        accept(&timeline, missing)
            .unwrap_err()
            .to_string()
            .contains("画面引用了未登记的地点")
    );
    assert!(
        accept(&timeline, answer)
            .unwrap_err()
            .to_string()
            .contains("地点或图片标识重复")
    );
}

#[test]
fn only_predictions_can_be_shed_to_meet_the_arrival_budget() {
    let painting = test_painting(true);
    let timeline = Timeline::new(crate::catalog_fixture::catalog());
    let count = painting.policy().max_new().get() + 1;
    let schema = boundary::expanded_schema().unwrap();
    let selection = Selection {
        timeline: &timeline,
        painting: Some(&painting),
        viewpoint: "甲",
        start: "living-morning",
        input_pages: 0,
        page_count: count,
    };
    let places = (1..=count)
        .map(|i| {
            json!({
                "id": format!("local-{i}"), "title":"花园","mode":"new_place","reference":null,
                "space":"石桥","condition":"晴天"
            })
        })
        .collect::<Vec<_>>();
    let mut changes = (1..count)
        .map(|i| {
            json!({
                "page":i,"narrative":"continuous","background":format!("local-{i}")
            })
        })
        .collect::<Vec<_>>();
    let last = format!("local-{count}");
    let forecast = json!({"changes":changes,"additions":places,"predictions":[last]});
    let (track, warning) = selection.accept(forecast, &schema).unwrap();
    assert!(warning.unwrap().contains("预算"));
    assert_eq!(track.jobs().count(), count - 1);
    assert!(track.jobs().all(|job| !job.predicted()));
    changes.push(json!({"page":count,"narrative":"continuous","background":last}));
    let arrival = json!({"changes":changes,"additions":places,"predictions":[last]});
    assert!(
        selection
            .accept(arrival, &schema)
            .unwrap_err()
            .to_string()
            .contains("预算")
    );
}

#[test]
fn reference_chain_respects_current_player_and_keeps_local_camera_identity() {
    let painting = test_painting(false);
    let schema = boundary::expanded_schema().unwrap();
    let required = schema["$defs"]["Visual"]["required"].as_array().unwrap();
    for name in ["mode", "reference", "space"] {
        assert!(required.contains(&json!(name)));
    }
    let mut timeline = Timeline::new(crate::catalog_fixture::catalog());
    let select = |timeline: &Timeline, start: &str, viewpoint: &str, place: serde_json::Value| {
        Selection {
            timeline,
            painting: Some(&painting),
            viewpoint,
            start,
            input_pages: 0,
            page_count: 1,
        }
        .accept(
            json!({"changes":[{"page":1, "narrative":"continuous","background":place["id"]}],
            "predictions":[],"additions":[place]}),
            &schema,
        )
        .map(|(track, _)| track)
    };
    let first = json!({"id":"local-hall","title":"大厅","mode":"new_place","reference":null,"space":"青空广场的门厅","condition":"白天"});
    let angle = json!({"id":"local-angle","title":"门内","mode":"new_angle","reference":"local-hall","space":"从电梯面向正门","condition":"白天"});
    let dark = json!({"id":"local-dark","title":"门内","mode":"variation","reference":"local-angle","space":null,"condition":"夜晚"});
    let morning = json!({"id":"local-dawn","title":"门内","mode":"variation","reference":"local-dark","space":null,"condition":"清晨"});
    let first = select(&timeline, "shop-day", "甲", first).unwrap();
    let data = |track: &CheckedTrack| {
        let prompt = painting.prompt(track.jobs().next().unwrap());
        serde_json::from_str::<serde_json::Value>(prompt.lines().last().unwrap()).unwrap()
    };
    assert_eq!(
        data(&first),
        json!({"mode":"new_place","space":"青空广场的门厅","condition":"白天"})
    );
    timeline.insert("a".into(), first);
    let angle = select(&timeline, "local-hall", "甲", angle).unwrap();
    assert_eq!(
        data(&angle),
        json!({"mode":"new_angle","reference_view":"青空广场的门厅","space":"从电梯面向正门","condition":"白天"})
    );
    let asset = angle.jobs().next().unwrap().id();
    timeline.insert("b".into(), angle);
    let dark = select(&timeline, "local-angle", "甲", dark).unwrap();
    timeline.insert("c".into(), dark);
    let side = json!({"id":"local-side","title":"侧面","mode":"new_angle","reference":"local-dark","space":"从前台望向电梯","condition":"雨天"});
    let side = select(&timeline, "local-dark", "甲", side).unwrap();
    assert_eq!(
        data(&side),
        json!({"mode":"new_angle","reference_view":"从电梯面向正门","original_view":"青空广场的门厅","space":"从前台望向电梯","condition":"雨天"})
    );
    assert!(!side.jobs().next().unwrap().permits_player("青空"));
    let error = select(&timeline, "local-dark", "青空", morning.clone()).unwrap_err();
    assert!(error.to_string().contains("空景包含主控名"));
    let next = select(&timeline, "local-dark", "甲", morning).unwrap();
    let job = next.jobs().next().unwrap();
    assert!(!job.permits_player("青空"));
    assert!(matches!(job.reference(), Some(ImageReference::Local(id)) if *id == asset));
    assert_eq!(job.reference_id(), Some("local-angle"));
    assert!(
        next.summary()
            .contains("环境差分 local-dawn（底图 local-angle）")
    );
    let prompt = painting.prompt(job);
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(prompt.lines().last().unwrap()).unwrap(),
        json!({"mode":"variation","space":null,"condition":"清晨"})
    );
    let catalog = json!(timeline.catalog());
    let picture = catalog
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "local-dark")
        .unwrap();
    assert_eq!(picture["site"], "local-hall");
    assert_eq!(picture["base"], "local-angle");
    assert_eq!(picture["space"], "从电梯面向正门");
}

#[test]
fn catalog_references_must_target_a_root_in_the_same_site() {
    let root = std::path::Path::new("tests/fixtures/config/assets");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manifest.json");
    let catalog = |entries| {
        std::fs::write(
            &path,
            json!({"spaces":{"x":"室内","y":"室外"},
            "backgrounds":entries, "scenes":{}})
            .to_string(),
        )
        .unwrap();
        Catalog::load(
            &path,
            &root.join("characters/v1-internal/manifest.json"),
            "fixture",
            "test",
        )
    };
    for id in ["day", "night", "rain"] {
        std::fs::copy(
            root.join("backgrounds/shop-day.png"),
            dir.path().join(format!("{id}.png")),
        )
        .unwrap();
    }
    let entries = json!([
        {"id":"night","title":"店","condition":"夜晚","place":"x","reference":"day"},
        {"id":"day","title":"店","condition":"白天","place":"x","view":"朝向客席"},
        {"id":"rain","title":"店","condition":"雨天","place":"x","reference":"day"}
    ]);
    let valid = catalog(entries.clone()).unwrap();
    let projected = json!(valid.selection(true));
    assert_eq!(projected[0]["base"], "day");
    assert_eq!(projected[0]["view"], "朝向客席");
    for (field, value) in [
        ("reference", "night"),
        ("reference", "unknown"),
        ("reference", "rain"),
        ("place", "y"),
        ("view", "冲突取景"),
    ] {
        let mut invalid = entries.clone();
        invalid[0][field] = json!(value);
        let error = catalog(invalid).unwrap_err();
        assert!(
            error.to_string().contains("背景"),
            "{field}={value}: {error}"
        );
    }
    let mut cycle = entries;
    cycle[0]["reference"] = json!("rain");
    cycle[2]["reference"] = json!("night");
    assert!(catalog(cycle).is_err());
}

#[test]
fn restored_sidecar_keeps_published_images_and_ambiguous_submissions() {
    let dir = tempfile::tempdir().unwrap();
    let source = Cache::for_database(&dir.path().join("first.sqlite3")).unwrap();
    let ready = uuid::Uuid::now_v7();
    let pending = uuid::Uuid::now_v7();
    for id in [ready, pending] {
        source.claim(id).unwrap().unwrap().mark_submitted().unwrap();
    }
    let mut image = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut image, 1024, 576);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![0; 1024 * 576 * 3]).unwrap();
    }
    source.install(ready, &image).unwrap();

    // Follow the player guide: rename the directory along with the database.
    let restored = Cache::for_database(&dir.path().join("restored.sqlite3")).unwrap();
    assert!(restored.read(ready).unwrap().is_none());
    let to = dir.path().join("restored.sqlite3.adv");
    std::fs::create_dir(&to).unwrap();
    for entry in std::fs::read_dir(dir.path().join("first.sqlite3.adv")).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
    assert_eq!(restored.read(ready).unwrap(), source.read(ready).unwrap());
    assert!(restored.read(pending).unwrap().is_none());
    let lease = restored.claim(pending).unwrap().unwrap();
    assert!(lease.submitted().unwrap());
}

#[test]
fn cache_rejects_corrupt_and_tiny_output_without_publication() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::for_database(&dir.path().join("test.db")).unwrap();
    let id = uuid::Uuid::now_v7();
    let _lease = cache.claim(id).unwrap();
    assert!(cache.claim(id).unwrap().is_none());
    let mut tiny = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut tiny, 16, 9);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[0; 16 * 9 * 3]).unwrap();
    }
    for data in [tiny.as_slice(), b"not a PNG"] {
        assert!(cache.install(id, data).is_err());
        assert!(cache.read(id).unwrap().is_none());
    }
}

#[test]
fn cache_snapshot_checks_only_allowed_files_and_live_leases() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Cache::for_database(&dir.path().join("world.sqlite3")).unwrap();
    let ok = uuid::Uuid::now_v7();
    let missing = uuid::Uuid::now_v7();
    let bad_entry = uuid::Uuid::now_v7();
    let root = dir.path().join("world.sqlite3.adv");
    let empty = cache.snapshot([ok, missing]).unwrap();
    assert!(empty.ready.is_empty() && empty.busy.is_empty());
    assert!(!root.exists());

    let mut image = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut image, 1024, 576);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&vec![0; 1024 * 576 * 3]).unwrap();
    }
    let _lease = cache.claim(ok).unwrap().unwrap();
    let _other = cache.claim(uuid::Uuid::now_v7()).unwrap().unwrap();
    let active = cache.snapshot([ok, missing]).unwrap();
    assert_eq!(active.busy, std::collections::BTreeSet::from([ok]));
    assert!(active.ready.is_empty());
    assert!(!root.join(format!("{missing}.lock")).exists());
    cache.install(ok, &image).unwrap();
    std::fs::create_dir(root.join(format!("{bad_entry}.png"))).unwrap();

    let stale = cache.claim(missing).unwrap().unwrap();
    stale.mark_submitted().unwrap();
    drop(stale);
    let published = cache.snapshot([ok, missing, bad_entry]).unwrap();
    assert_eq!(published.ready, std::collections::BTreeSet::from([ok]));
    assert!(published.busy.is_empty());
    assert!(cache.claim(missing).unwrap().unwrap().submitted().unwrap());
    assert!(cache.read(bad_entry).is_err());

    let file_root = dir.path().join("broken.sqlite3");
    std::fs::write(dir.path().join("broken.sqlite3.adv"), b"not a dir").unwrap();
    let broken = Cache::for_database(&file_root).unwrap();
    assert!(broken.snapshot([ok]).is_err());
    assert!(broken.read(ok).is_err());
}

#[test]
fn repair_check_validates_budget_and_instruction() {
    use std::num::NonZeroUsize;

    for attempts in [1, 2, 3] {
        let checked = Repair::new(NonZeroUsize::new(attempts).unwrap(), "修正非法字段".into())
            .check()
            .unwrap();
        assert_eq!(checked.attempts(), attempts);
        assert_eq!(checked.instruction(), "修正非法字段");
    }

    let over_budget = Repair::new(NonZeroUsize::new(4).unwrap(), "修正非法字段".into())
        .check()
        .err()
        .unwrap();
    assert!(
        over_budget
            .to_string()
            .contains("protocol_repair_attempts must be in 1..=3"),
        "{over_budget}"
    );

    for blank in ["", "   \n\t  "] {
        let err = Repair::new(NonZeroUsize::MIN, blank.into())
            .check()
            .err()
            .unwrap();
        assert!(
            err.to_string()
                .contains("protocol_correction_file must not be blank"),
            "{err}"
        );
    }
}

#[test]
fn arrivals_only_preserves_missing_predictions_orphans_and_malformed_additions() {
    let painting = test_painting(true);
    let timeline = Timeline::new(crate::catalog_fixture::catalog());
    let schema = boundary::expanded_schema().unwrap();
    let accept = |answer| {
        Selection {
            timeline: &timeline,
            painting: Some(&painting),
            viewpoint: "甲",
            start: "living-morning",
            input_pages: 0,
            page_count: 1,
        }
        .accept(answer, &schema)
    };
    let orphan = json!({
        "id": "local-orphan",
        "title": "孤立地点",
        "mode": "new_place",
        "reference": null,
        "space": "石桥",
        "condition": "晴天"
    });

    let missing_predictions = accept(json!({"changes": [], "additions": []})).unwrap_err();
    assert!(
        missing_predictions.to_string().contains("schema"),
        "{missing_predictions}"
    );

    let orphan_with_prediction = accept(json!({
        "changes": [],
        "additions": [orphan.clone()],
        "predictions": ["shop-day"]
    }))
    .unwrap_err();
    assert!(
        orphan_with_prediction
            .to_string()
            .contains("新增地点未引用"),
        "{orphan_with_prediction}"
    );

    let malformed_addition = accept(json!({
        "changes": [],
        "additions": [{"bad": 1}],
        "predictions": ["shop-day"]
    }))
    .unwrap_err();
    assert!(
        malformed_addition.to_string().contains("schema"),
        "{malformed_addition}"
    );

    let non_array_with_orphan = accept(json!({
        "changes": [],
        "additions": [orphan],
        "predictions": {"unexpected": true}
    }))
    .unwrap_err();
    assert!(
        non_array_with_orphan.to_string().contains("新增地点未引用"),
        "{non_array_with_orphan}"
    );

    let (track, warning) = accept(json!({
        "changes": [],
        "additions": [],
        "predictions": {"unexpected": true}
    }))
    .unwrap();
    let warning = warning.unwrap();
    assert!(warning.contains("schema"), "{warning}");
    assert!(track.jobs().next().is_none());
    assert_eq!(track.details()["locations"]["predictions"], json!([]));
}
