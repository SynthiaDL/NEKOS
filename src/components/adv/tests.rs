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

#[test]
fn discovery_enforces_privacy_prediction_and_identity_before_commit() {
    let raw: toml::Value =
        toml::from_str(include_str!("../../../tests/fixtures/config/runtime.toml")).unwrap();
    let policy: Policy = raw["adv"]["images"]["policy"].clone().try_into().unwrap();
    let painting = Painting::new(
        "model".into(),
        "low".into(),
        "art".into(),
        policy.check().unwrap(),
    )
    .check()
    .unwrap();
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
    let valid = json!({"id":"local-park","title":"公园","space":"树下的石板路","condition":"清晨"});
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
        assert!(accept(json!({"changes":[{"page":1,"background":"local-park"}],"predictions":[],"additions":[place]})).is_err());
    }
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
