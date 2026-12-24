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
