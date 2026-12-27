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
        json!([{"page":0,"background":"shop-day"}]),
        json!([{"page":4,"background":"shop-day"}]),
        json!([{"page":1,"background":"../secret"}]),
        json!([{"page":1,"background":"living-dawn"}]),
        json!([{"page":2,"background":"shop-day"},{"page":2,"background":"unlisted"}]),
        json!([{"page":2,"background":"shop-day"},{"page":1,"background":"unlisted"}]),
        json!([{"page":2,"background":"shop-day","url":"extra"}]),
    ] {
        assert!(
            selection()
                .accept(json!({"changes":changes}), &schema)
                .is_err()
        );
    }
    let answer = json!({"changes":[
        {"page":1,"background":"shop-day"},
        {"page":2,"background":"unlisted"},
        {"page":3,"background":"living-dawn"}
    ]});
    let track = selection().accept(answer, &schema).unwrap();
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
    let visit = |place| json!({"changes":[{"page":1,"background":"local-park"}],"predictions":[],"additions":[place]});
    assert!(accept(visit(valid.clone())).is_ok());
    let mut angle = valid.clone();
    angle["mode"] = json!("new_angle");
    angle["reference"] = json!("living-dawn");
    let track = accept(visit(angle.clone())).unwrap();
    let job = track.jobs().next().unwrap();
    assert_eq!(job.reference_id(), Some("living-morning"));
    assert!(!job.permits_player("facing"));
    angle["reference"] = json!("shop-day");
    let no_view = accept(visit(angle)).unwrap();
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
    for bad in [
        json!({"changes":[],"predictions":["local-park"],"additions":[valid]}),
        json!({"changes":[],"predictions":[],"additions":[valid]}),
        json!({"changes":[{"page":1,"background":"local-other"}],"predictions":[],"additions":[]}),
        json!({"changes":[{"page":1,"background":"local-park"}],"predictions":[],"additions":[valid,valid]}),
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
        "changes":[{"page":2,"background":"local-garden"}],
        "additions":[place("local-garden"),place("local-park")],
        "predictions":["shop-day","local-park"]
    });
    let first = accept(&timeline, "living-morning", true, mixed).unwrap();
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
    let next = accept(&timeline, "local-garden", true, builtin.clone()).unwrap();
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
    ] {
        let err = accept(&timeline, "local-garden", predict, answer).unwrap_err();
        assert!(err.to_string().contains(reason), "{err}");
    }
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
            json!({"changes":[{"page":1, "background":place["id"]}],
            "predictions":[],"additions":[place]}),
            &schema,
        )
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
