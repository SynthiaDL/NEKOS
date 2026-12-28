use super::*;
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use std::{fs, io::Write};

const TEST_DRIVER: &[u8] = b"/* synthetic test driver */\nexport const ok = true;\n";

fn sha384_hex(bytes: &[u8]) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA384, bytes);
    let mut out = String::with_capacity(96);
    for byte in digest.as_ref() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn valid_psb_gzip(header: [u8; 8], extra_bytes: usize) -> Vec<u8> {
    let mut gzip = GzEncoder::new(vec![], Compression::fast());
    gzip.write_all(&header).unwrap();
    gzip.write_all(&vec![0u8; extra_bytes]).unwrap();
    gzip.finish().unwrap()
}

fn build_valid_library(root: &Path, catalog: &super::super::Catalog) -> (String, Value, Vec<u8>) {
    let psb_bytes = valid_psb_gzip(*b"PSB\0\x04\0\0\0", 32);
    fs::create_dir_all(root.join("driver")).unwrap();
    fs::write(root.join("driver/FreeMoteDriver.js"), TEST_DRIVER).unwrap();
    let characters = root.join("characters");
    fs::create_dir_all(&characters).unwrap();

    let mut idle = serde_json::Map::new();
    let mut models = serde_json::Map::new();
    for actor in &catalog.cast.actors {
        let model = format!("{}-test", actor.id);
        idle.insert(
            actor.id.clone(),
            json!({"model": model, "eyeX": 600.0, "eyeY": 400.0, "scale": 1.2}),
        );
        models.insert(
            model.clone(),
            json!({"character": actor.id, "size": 40, "costume": "maid", "variants": []}),
        );
        let actor_dir = characters.join(&actor.id);
        fs::create_dir_all(&actor_dir).unwrap();
        fs::write(actor_dir.join(format!("{model}.psb.gz")), &psb_bytes).unwrap();
    }
    let manifest = json!({
        "version": 1,
        "pack": catalog.id(),
        "bottom": 1400,
        "timelines": {
            "main": "通常_待機",
            "waiting": "目パチ🐱"
        },
        "idle": idle,
        "models": models,
    });
    fs::write(root.join("manifest.json"), manifest.to_string()).unwrap();
    (sha384_hex(TEST_DRIVER), manifest, psb_bytes)
}

fn write_manifest(root: &Path, manifest: &Value) {
    fs::write(root.join("manifest.json"), manifest.to_string()).unwrap();
}

#[test]
fn full_snapshot_success_and_ascii_header_json() {
    let catalog = crate::catalog_fixture::catalog();
    assert_eq!(catalog.cast.max_anchor_y(), 100);

    let root = tempfile::tempdir().unwrap();
    let (driver_sha, _, psb_bytes) = build_valid_library(root.path(), &catalog);

    let lib =
        Library::snapshot_with_driver_sha384(root.path(), catalog.id(), &catalog.cast, &driver_sha)
            .unwrap();
    assert_eq!(lib.bottom, 1400);
    assert_eq!(lib.driver.as_ref(), TEST_DRIVER);
    assert_eq!(lib.actors.len(), catalog.cast.actors.len());

    let chocola = &lib.actors["chocola"];
    assert_eq!(chocola.gzip.as_ref(), psb_bytes.as_slice());
    assert_eq!(chocola.frame.eye_x().to_bits(), 600.0_f64.to_bits());
    assert_eq!(chocola.frame.eye_y().to_bits(), 400.0_f64.to_bits());
    assert_eq!(chocola.frame.scale().to_bits(), 1.2_f64.to_bits());
    assert_eq!(chocola.frame.timelines().main(), "通常_待機");
    assert_eq!(chocola.frame.timelines().waiting(), "目パチ🐱");

    let header = chocola.frame.header_json();
    assert!(
        header.bytes().all(|b| (0x20..=0x7e).contains(&b)),
        "header must be printable ASCII: {header}"
    );
    assert!(header.contains(r"\u901a\u5e38"), "{header}");
    assert!(header.contains(r"\ud83d\udc31"), "{header}");
    assert!(axum::http::HeaderValue::from_str(&header).is_ok());

    let decoded: Value = serde_json::from_str(&header).unwrap();
    assert_eq!(
        decoded["eyeX"].as_f64().unwrap().to_bits(),
        600.0_f64.to_bits()
    );
    assert_eq!(
        decoded["eyeY"].as_f64().unwrap().to_bits(),
        400.0_f64.to_bits()
    );
    assert_eq!(
        decoded["scale"].as_f64().unwrap().to_bits(),
        1.2_f64.to_bits()
    );
    assert_eq!(decoded["timelines"]["main"], "通常_待機");
    assert_eq!(decoded["timelines"]["waiting"], "目パチ🐱");
    assert_eq!(
        decoded["timelines"]["lift"],
        json!({
            "timeline":"跳ぶ", "fallbackHeight":6, "fallbackFrames":30
        })
    );
    let layout = serde_json::to_value(catalog.portrait_layout()).unwrap();
    assert!(layout.get("expressionTracks").is_none());
    assert_eq!(layout["expressions"]["neutral"], "neutral");
    assert_eq!(layout["expressions"]["labels"]["smile"], "微笑");
    assert_eq!(layout["expressions"]["overrides"], json!({}));
    assert_eq!(
        decoded["expressions"],
        json!({
            "neutral":"通常_待機","smile":"笑み","surprise":"びっくり","sad":"悲しみ"
        })
    );
    assert_eq!(
        decoded["eyes"],
        json!({"circle_eyes": 30, "star_eyes": 34})
    );
    assert!(!header.contains("chocola-test"));
    let azuki_decoded: Value = serde_json::from_str(&lib.actors["azuki"].frame.header_json()).unwrap();
    assert_eq!(azuki_decoded["eyes"], json!({}));

    // Verify max_anchor_y considers actor nearFrame and pairFrame in addition to lenses.
    let cast_dir = tempfile::tempdir().unwrap();
    let mut cast_json: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/config/assets/characters/v1-internal/manifest.json"
    ))
    .unwrap();
    cast_json["lenses"]["lens1"]["anchorY"] = json!(200);
    cast_json["actors"][0]["pairFrame"] = json!({"anchorY": 150, "crop": 900});
    cast_json["actors"][1]["nearFrame"] = json!({"anchorY": 522, "crop": 900});
    let cast_path = cast_dir.path().join("cast.json");
    fs::write(&cast_path, cast_json.to_string()).unwrap();
    let checked_cast = Cast::<Unchecked>::read(&cast_path).unwrap();
    assert_eq!(checked_cast.max_anchor_y(), 522);
}

#[test]
fn lift_groups_cover_the_cast_once_and_project_only_the_selected_motion() {
    let catalog = crate::catalog_fixture::catalog();
    let root = tempfile::tempdir().unwrap();
    let (digest, base_manifest, _) = build_valid_library(root.path(), &catalog);
    let path = root.path().join("cast.json");
    let mut layout: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/config/assets/characters/v1-internal/manifest.json"
    ))
    .unwrap();
    let groups = layout
        .pointer_mut("/expressionTracks/lifts")
        .unwrap()
        .as_array_mut()
        .unwrap();
    let id = groups[0]["actors"].as_array_mut().unwrap().remove(0);
    assert_eq!(id, "chocola");
    let motion = json!({"heightsMilli": [0, 500, 2000, 750, 0, 0]});
    groups.push(json!({"actors": [id], "motion": motion}));
    fs::write(&path, layout.to_string()).unwrap();
    let cast = Cast::<Unchecked>::read(&path).unwrap();
    let lib =
        Library::snapshot_with_driver_sha384(root.path(), catalog.id(), &cast, &digest).unwrap();
    let lift = |id: &str| {
        let frame: Value = serde_json::from_str(&lib.actors[id].frame.header_json()).unwrap();
        frame["timelines"]["lift"].clone()
    };
    assert_eq!(lift("chocola"), motion);
    assert_eq!(
        lift("vanilla"),
        layout["expressionTracks"]["lifts"][0]["motion"]
    );

    let mut waiting_clash = base_manifest;
    waiting_clash["timelines"]["waiting"] = json!("跳ぶ");
    write_manifest(root.path(), &waiting_clash);
    let err = Library::snapshot_with_driver_sha384(root.path(), catalog.id(), &cast, &digest)
        .err()
        .unwrap();
    assert!(err.to_string().contains("timelines 与表情映射"), "{err}");

    let mut max_curve = vec![0u16; 256];
    max_curve[1] = 30_000;
    let mut at_limit = layout.clone();
    *at_limit
        .pointer_mut("/expressionTracks/lifts/1/motion/heightsMilli")
        .unwrap() = json!(max_curve);
    fs::write(&path, at_limit.to_string()).unwrap();
    assert!(Cast::<Unchecked>::read(&path).is_ok());

    let mut too_long_curve = vec![0u16; 257];
    too_long_curve[1] = 1;
    for (field, value) in [
        ("actors", json!([])),
        ("actors", json!(["unknown"])),
        ("actors", json!(["chocola", "vanilla"])),
        ("actors", json!(["chocola", "chocola"])),
        ("motion/heightsMilli", json!([0, 0])),
        ("motion/heightsMilli", json!([0, 0, 0])),
        ("motion/heightsMilli", json!([1, 2, 0])),
        ("motion/heightsMilli", json!([0, 30001, 0])),
        ("motion/heightsMilli", json!([0, 2, 1, 3, 0])),
        ("motion/heightsMilli", json!([0, 2, 2, 0])),
        ("motion/heightsMilli", json!([0, 3, 2, 2, 0])),
        ("motion/heightsMilli", json!([0, 3, 1])),
        ("motion/heightsMilli", json!([0, 3, 0, 2, 0])),
        ("motion/heightsMilli", json!(too_long_curve)),
    ] {
        let mut bad = layout.clone();
        *bad.pointer_mut(&format!("/expressionTracks/lifts/1/{field}"))
            .unwrap() = value;
        fs::write(&path, bad.to_string()).unwrap();
        let err = Cast::<Unchecked>::read(&path).err().unwrap();
        assert!(
            err.to_string().contains("expressionTracks.lifts"),
            "{field}: {err}"
        );
    }

    let mut missing_actor = layout.clone();
    missing_actor["expressionTracks"]["lifts"]
        .as_array_mut()
        .unwrap()
        .pop();
    fs::write(&path, missing_actor.to_string()).unwrap();
    let err = Cast::<Unchecked>::read(&path).err().unwrap();
    assert!(err.to_string().contains("expressionTracks.lifts"), "{err}");

    let mut empty_lifts = layout.clone();
    empty_lifts["expressionTracks"]["lifts"] = json!([]);
    fs::write(&path, empty_lifts.to_string()).unwrap();
    let err = Cast::<Unchecked>::read(&path).err().unwrap();
    assert!(err.to_string().contains("expressionTracks.lifts"), "{err}");

    for (label, pointer, value) in [
        (
            "curve_extra_field",
            "/expressionTracks/lifts/1/motion",
            json!({"heightsMilli": [0, 500, 0], "extra": 1}),
        ),
        (
            "mixed_lift_variants",
            "/expressionTracks/lifts/1/motion",
            json!({"heightsMilli": [0, 500, 0], "timeline": "跳ぶ", "fallbackHeight": 6, "fallbackFrames": 30}),
        ),
        (
            "native_extra_field",
            "/expressionTracks/lifts/0/motion",
            json!({"timeline": "跳ぶ", "fallbackHeight": 6, "fallbackFrames": 30, "extra": 1}),
        ),
        (
            "native_fallback_frames_u8_overflow",
            "/expressionTracks/lifts/0/motion/fallbackFrames",
            json!(256),
        ),
        (
            "lift_group_extra_field",
            "/expressionTracks/lifts/1",
            json!({"actors": ["chocola"], "motion": {"heightsMilli": [0, 500, 0]}, "extra": 1}),
        ),
    ] {
        let mut bad = layout.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        fs::write(&path, bad.to_string()).unwrap();
        let err = Cast::<Unchecked>::read(&path).err().unwrap();
        assert!(
            matches!(err, Error::InvalidConfiguration(_)),
            "{label}: {err}"
        );
    }

    // Missing or extra models must blame models/tracks/eyes rather than lifts.
    let mut missing_model = layout.clone();
    assert!(
        missing_model["expressionTracks"]["models"]
            .as_object_mut()
            .unwrap()
            .remove("chocola")
            .is_some()
    );
    fs::write(&path, missing_model.to_string()).unwrap();
    let err = Cast::<Unchecked>::read(&path).err().unwrap();
    assert!(
        err.to_string().contains("型号、主轨或特殊眼型映射无效"),
        "{err}"
    );
}

#[test]
fn expression_directory_rejects_unknown_bindings_and_incomplete_mappings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cast.json");
    let original: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/config/assets/characters/v1-internal/manifest.json"
    ))
    .unwrap();
    for (pointer, replacement, field) in [
        ("/expressions/neutral", json!("lost"), "expressions"),
        ("/expressions/labels/smile", json!("  "), "expressions"),
        ("/expressions/labels/smile", json!("\u{feff}微笑"), "expressions"),
        ("/expressions/labels/smile", json!("微笑\u{feff}"), "expressions"),
        ("/expressions/labels/smile", json!("微笑\u{2028}开心"), "expressions"),
        ("/expressions/labels/smile", json!("微笑\u{2029}开心"), "expressions"),
        ("/actors/0/name", json!("\u{feff}巧克力"), "actors.chocola"),
        ("/actors/0/name", json!("\u{0085}巧克力"), "actors.chocola"),
        ("/actors/0/name", json!("巧\0克力"), "actors.chocola"),
        ("/actors/0/name", json!("巧\u{2028}克力"), "actors.chocola"),
        ("/actors/4/aliases/0", json!("水无月时雨\u{feff}"), "actors.shigure"),
        ("/actors/4/aliases/0", json!("水无月\u{2029}时雨"), "actors.shigure"),
        (
            "/expressions/labels/smile",
            json!("𠮷".repeat(129)),
            "expressions",
        ),
        (
            "/expressionTracks/lifts/0/motion/timeline",
            json!("笑み"),
            "expressionTracks",
        ),
        (
            "/expressionTracks/lifts/0/motion/timeline",
            json!(""),
            "expressionTracks",
        ),
        (
            "/expressionTracks/lifts/0/motion/timeline",
            json!(" 跳ぶ"),
            "expressionTracks",
        ),
        (
            "/expressionTracks/lifts/0/motion/timeline",
            json!("\u{feff}跳ぶ"),
            "expressionTracks",
        ),
        (
            "/expressionTracks/lifts/0/motion/timeline",
            json!("a".repeat(129)),
            "expressionTracks",
        ),
        (
            "/expressionTracks/lifts/0/motion/fallbackHeight",
            json!(0),
            "expressionTracks",
        ),
        (
            "/expressionTracks/lifts/0/motion/fallbackHeight",
            json!(31),
            "expressionTracks",
        ),
        (
            "/expressionTracks/lifts/0/motion/fallbackFrames",
            json!(1),
            "expressionTracks",
        ),
        (
            "/expressionTracks/models/chocola",
            json!("vanilla-test"),
            "expressionTracks",
        ),
        (
            "/expressionTracks/models/chocola",
            json!("chocola-../test"),
            "expressionTracks",
        ),
        (
            "/expressionTracks/tracks/smile",
            json!("通常_待機"),
            "expressionTracks",
        ),
        (
            "/expressionTracks/tracks/sad",
            json!("\n"),
            "expressionTracks",
        ),
        (
            "/expressionTracks/tracks/sad",
            json!("\u{feff}悲しみ"),
            "expressionTracks",
        ),
        (
            "/expressionTracks/tracks/sad",
            json!("悲しみ\u{feff}"),
            "expressionTracks",
        ),
        (
            "/expressionTracks/tracks/sad",
            json!("a".repeat(129)),
            "expressionTracks",
        ),
    ] {
        let mut bad = original.clone();
        *bad.pointer_mut(pointer).unwrap() = replacement;
        fs::write(&path, bad.to_string()).unwrap();
        let err = Cast::<Unchecked>::read(&path).err().unwrap();
        assert!(err.to_string().contains(field), "{pointer}: {err}");
    }

    // Exact expression count (64) and description length (128 astral chars) pass; 65 fails.
    let mut exact = original.clone();
    exact["expressions"]["labels"]["smile"] = json!("𠮷".repeat(128));
    exact["expressions"]["overrides"]["chocola"] = json!({"smile": "😀".repeat(128)});
    for i in 4..64 {
        let key = format!("expr_{i}");
        exact["expressions"]["labels"][&key] = json!(format!("说明{i}"));
        exact["expressionTracks"]["tracks"][&key] = json!(format!("track_{i}"));
    }
    fs::write(&path, exact.to_string()).unwrap();
    assert!(Cast::<Unchecked>::read(&path).is_ok());

    exact["expressions"]["labels"]["expr_64"] = json!("超限");
    exact["expressionTracks"]["tracks"]["expr_64"] = json!("track_64");
    fs::write(&path, exact.to_string()).unwrap();
    let err = Cast::<Unchecked>::read(&path).err().unwrap();
    assert!(err.to_string().contains("expressions"), "{err}");

    for (label, overrides) in [
        ("unknown_actor", json!({"ghost": {"smile": "别样微笑"}})),
        ("empty_actor_map", json!({"chocola": {}})),
        ("unknown_expr", json!({"chocola": {"missing": "未知表情"}})),
        ("redundant_copy", json!({"chocola": {"smile": "微笑"}})),
        ("blank", json!({"chocola": {"smile": "  "}})),
        ("leading_bom", json!({"chocola": {"smile": "\u{feff}轻笑"}})),
        ("trailing_bom", json!({"chocola": {"smile": "轻笑\u{feff}"}})),
        ("line_sep", json!({"chocola": {"smile": "轻\u{2028}笑"}})),
        ("para_sep", json!({"chocola": {"smile": "轻\u{2029}笑"}})),
        ("too_long", json!({"chocola": {"smile": "𠮷".repeat(129)}})),
    ] {
        let mut bad = original.clone();
        bad["expressions"]["overrides"] = overrides;
        fs::write(&path, bad.to_string()).unwrap();
        let err = Cast::<Unchecked>::read(&path).err().unwrap();
        assert!(err.to_string().contains("expressions"), "{label}: {err}");
    }

    let mut missing_overrides = original.clone();
    assert!(
        missing_overrides["expressions"]
            .as_object_mut()
            .unwrap()
            .remove("overrides")
            .is_some()
    );
    fs::write(&path, missing_overrides.to_string()).unwrap();
    let err = Cast::<Unchecked>::read(&path).err().unwrap();
    assert!(err.to_string().contains("overrides"), "{err}");

    let mut bad = original.clone();
    assert!(
        bad["expressionTracks"]["tracks"]
            .as_object_mut()
            .unwrap()
            .remove("sad")
            .is_some()
    );
    fs::write(&path, bad.to_string()).unwrap();
    let err = Cast::<Unchecked>::read(&path).err().unwrap();
    assert!(err.to_string().contains("expressionTracks"), "{err}");

    for (label, mutate, field) in [
        (
            "missing_expressions_eyes",
            Box::new(|v: &mut Value| {
                assert!(
                    v.pointer_mut("/expressions")
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                        .remove("eyes")
                        .is_some()
                );
            }) as Box<dyn Fn(&mut Value)>,
            "eyes",
        ),
        (
            "unused_eye_label",
            Box::new(|v: &mut Value| {
                assert!(
                    v.pointer_mut("/expressions/eyes/labels")
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                        .insert("unused_eye".into(), json!("未绑定眼型"))
                        .is_none()
                );
            }),
            "expressions.eyes",
        ),
        (
            "unknown_eye_actor",
            Box::new(|v: &mut Value| {
                assert!(
                    v.pointer_mut("/expressions/eyes/actors")
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                        .insert("ghost".into(), json!(["circle_eyes"]))
                        .is_none()
                );
            }),
            "expressions.eyes",
        ),
        (
            "duplicate_actor_eye",
            Box::new(|v: &mut Value| {
                *v.pointer_mut("/expressions/eyes/actors/chocola").unwrap() =
                    json!(["circle_eyes", "circle_eyes"]);
            }),
            "expressions.eyes",
        ),
        (
            "override_unowned_eye",
            Box::new(|v: &mut Value| {
                assert!(
                    v.pointer_mut("/expressions/eyes/overrides/vanilla")
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                        .insert("star_eyes".into(), json!("越权星眼"))
                        .is_none()
                );
            }),
            "expressions.eyes",
        ),
        (
            "override_redundant_eye",
            Box::new(|v: &mut Value| {
                *v.pointer_mut("/expressions/eyes/overrides/vanilla/circle_eyes")
                    .unwrap() = json!("空心圆眼");
            }),
            "expressions.eyes",
        ),
        (
            "missing_track_eyes",
            Box::new(|v: &mut Value| {
                assert!(
                    v.pointer_mut("/expressionTracks")
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                        .remove("eyes")
                        .is_some()
                );
            }),
            "eyes",
        ),
        (
            "duplicate_eye_slot",
            Box::new(|v: &mut Value| {
                *v.pointer_mut("/expressionTracks/eyes/chocola/star_eyes")
                    .unwrap() = json!(30);
            }),
            "expressionTracks",
        ),
        (
            "hidden_eye_slot_38",
            Box::new(|v: &mut Value| {
                *v.pointer_mut("/expressionTracks/eyes/chocola/star_eyes")
                    .unwrap() = json!(38);
            }),
            "expressionTracks",
        ),
        (
            "missing_eye_track",
            Box::new(|v: &mut Value| {
                assert!(
                    v.pointer_mut("/expressionTracks/eyes/chocola")
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                        .remove("star_eyes")
                        .is_some()
                );
            }),
            "expressionTracks",
        ),
        (
            "extra_eye_track_actor",
            Box::new(|v: &mut Value| {
                assert!(
                    v.pointer_mut("/expressionTracks/eyes")
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                        .insert("azuki".into(), json!({"circle_eyes": 30}))
                        .is_none()
                );
            }),
            "expressionTracks",
        ),
    ] {
        let mut invalid = original.clone();
        mutate(&mut invalid);
        fs::write(&path, invalid.to_string()).unwrap();
        let err = Cast::<Unchecked>::read(&path).err().unwrap();
        assert!(err.to_string().contains(field), "{label}: {err}");
    }
}

#[test]
fn idle_frame_header_size_limit_and_early_track_validation() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = crate::catalog_fixture::catalog();
    let path = dir.path().join("cast.json");

    // 1. Over-sized x-nekos-idle-frame header (> 8 KiB escaped ASCII) is rejected at load time.
    let mut big_cast: Value = serde_json::from_str(include_str!(
        "../../../../../tests/fixtures/config/assets/characters/v1-internal/manifest.json"
    ))
    .unwrap();
    for i in 4..14 {
        let key = format!("expr_{i}");
        big_cast["expressions"]["labels"][&key] = json!(format!("表情{i}"));
        big_cast["expressionTracks"]["tracks"][&key] = json!(format!("{}{i}", "𠮷".repeat(120)));
    }
    fs::write(&path, big_cast.to_string()).unwrap();
    let checked = Cast::<Unchecked>::read(&path).unwrap();
    let lib_dir = tempfile::tempdir().unwrap();
    let (digest, _, _) = build_valid_library(lib_dir.path(), &catalog);
    let err = Library::snapshot_with_driver_sha384(lib_dir.path(), catalog.id(), &checked, &digest)
        .err()
        .unwrap();
    assert!(err.to_string().contains("定位响应头超出大小上限"), "{err}");

    // Exact 8192-byte escaped header passes; 8193 bytes fails.
    let timelines = IdleTimelines {
        main: "通常_待機".into(),
        waiting: "loop".into(),
        lift: Lift::Native {
            timeline: "hop".into(),
            fallback_height: 6,
            fallback_frames: 30,
        },
    };
    let mut tracks = BTreeMap::from([("neutral".into(), "通常_待機".into())]);
    for i in 0..60 {
        tracks.insert(format!("e{i:02}"), format!("t{i:02}_{}", "a".repeat(119)));
    }
    let empty_eyes = BTreeMap::new();
    let geometry = IdleGeometry {
        eye_x: 600.0,
        eye_y: 400.0,
        scale: 1.2,
    };
    let base_len = encode_header_json(geometry, &timelines, &tracks, &empty_eyes).len();
    assert!(base_len < MAX_FRAME_HEADER_BYTES);
    let pad = MAX_FRAME_HEADER_BYTES - base_len;
    assert!(pad > 12 && pad <= 128);
    let manifest_path = lib_dir.path().join("manifest.json");
    tracks.insert("pad".into(), "p".repeat(pad - r#","pad":"""#.len()));
    let exact = IdleFrame::new(
        geometry,
        timelines.clone(),
        &tracks,
        &empty_eyes,
        &manifest_path,
        "chocola",
    )
    .unwrap();
    assert_eq!(exact.header_json().len(), MAX_FRAME_HEADER_BYTES);
    tracks.get_mut("pad").unwrap().push('p');
    let err = IdleFrame::new(
        geometry,
        timelines,
        &tracks,
        &empty_eyes,
        &manifest_path,
        "chocola",
    )
    .err()
    .unwrap();
    assert!(err.to_string().contains("8193 > 8192"), "{err}");

    // 2. Static-only cast and mismatched timelines fail BEFORE reading/verifying driver file.
    let no_driver = tempfile::tempdir().unwrap();
    let (_, base_manifest, _) = build_valid_library(no_driver.path(), &catalog);
    fs::remove_file(no_driver.path().join("driver/FreeMoteDriver.js")).unwrap();

    let mut static_layout = serde_json::to_value(catalog.portrait_layout()).unwrap();
    static_layout["expressionTracks"] = Value::Null;
    fs::write(&path, static_layout.to_string()).unwrap();
    let static_cast = Cast::<Unchecked>::read(&path).unwrap();
    let err = Library::snapshot_with_driver_sha384(
        no_driver.path(),
        catalog.id(),
        &static_cast,
        &"0".repeat(96),
    )
    .err()
    .unwrap();
    assert!(err.to_string().contains("仅支持静态立绘"), "{err}");

    let mut wrong_timeline = base_manifest;
    wrong_timeline["timelines"]["main"] = json!("wrong");
    write_manifest(no_driver.path(), &wrong_timeline);
    let err = Library::snapshot_with_driver_sha384(
        no_driver.path(),
        catalog.id(),
        &catalog.cast,
        &"0".repeat(96),
    )
    .err()
    .unwrap();
    assert!(err.to_string().contains("timelines 与表情映射"), "{err}");
}

#[test]
fn png_only_cast_must_declare_null_and_cannot_use_a_local_library() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = crate::catalog_fixture::catalog();
    let path = dir.path().join("cast.json");
    let mut layout = serde_json::to_value(catalog.portrait_layout()).unwrap();
    fs::write(&path, layout.to_string()).unwrap();
    let err = Cast::<Unchecked>::read(&path).err().unwrap();
    assert!(err.to_string().contains("expressionTracks"), "{err}");
    layout["expressionTracks"] = Value::Null;
    fs::write(&path, layout.to_string()).unwrap();
    let cast = Cast::<Unchecked>::read(&path).unwrap();
    let (digest, _, _) = build_valid_library(dir.path(), &catalog);
    let err = Library::snapshot_with_driver_sha384(dir.path(), catalog.id(), &cast, &digest)
        .err()
        .unwrap();
    assert!(err.to_string().contains("仅支持静态立绘"), "{err}");
}

#[test]
fn installation_modes_and_root_filesystem_checks() {
    let catalog = crate::catalog_fixture::catalog();
    let root = tempfile::tempdir().unwrap();
    let missing = root.path().join("absent");

    assert!(
        Library::read(
            &missing,
            catalog.id(),
            &catalog.cast,
            Installation::Disabled
        )
        .unwrap()
        .is_none()
    );
    assert!(
        Library::read(
            &missing,
            catalog.id(),
            &catalog.cast,
            Installation::IfInstalled
        )
        .unwrap()
        .is_none()
    );
    let required_err = Library::read(
        &missing,
        catalog.id(),
        &catalog.cast,
        Installation::Required,
    )
    .err()
    .unwrap();
    assert!(
        required_err.to_string().contains("absent"),
        "{required_err}"
    );

    let regular_file = root.path().join("not-a-dir");
    fs::write(&regular_file, b"oops").unwrap();
    assert!(
        Library::read(
            &regular_file,
            catalog.id(),
            &catalog.cast,
            Installation::Disabled
        )
        .unwrap()
        .is_none()
    );
    for mode in [Installation::IfInstalled, Installation::Required] {
        let err = Library::read(&regular_file, catalog.id(), &catalog.cast, mode)
            .err()
            .unwrap();
        assert!(err.to_string().contains("not-a-dir"), "{err}");
    }

    #[cfg(unix)]
    {
        let broken_link = root.path().join("broken-link");
        std::os::unix::fs::symlink(root.path().join("nowhere"), &broken_link).unwrap();
        for mode in [Installation::IfInstalled, Installation::Required] {
            let err = Library::read(&broken_link, catalog.id(), &catalog.cast, mode)
                .err()
                .unwrap();
            assert!(err.to_string().contains("broken-link"), "{err}");
        }
    }

    // Once root directory exists, corrupt contents or wrong driver SHA-384 always error
    // under IfInstalled/Required, while Disabled skips them entirely.
    let broken_dir = root.path().join("broken-lib");
    build_valid_library(&broken_dir, &catalog);
    assert!(
        Library::read(
            &broken_dir,
            catalog.id(),
            &catalog.cast,
            Installation::Disabled
        )
        .unwrap()
        .is_none()
    );
    for mode in [Installation::IfInstalled, Installation::Required] {
        let err = Library::read(&broken_dir, catalog.id(), &catalog.cast, mode)
            .err()
            .unwrap();
        assert!(err.to_string().contains("FreeMoteDriver.js"), "{err}");
    }
}

#[test]
fn manifest_header_timelines_bottom_and_actor_set_are_strictly_checked() {
    let catalog = crate::catalog_fixture::catalog();
    let root = tempfile::tempdir().unwrap();
    let (driver_sha, base_manifest, _) = build_valid_library(root.path(), &catalog);
    let load = || {
        Library::snapshot_with_driver_sha384(root.path(), catalog.id(), &catalog.cast, &driver_sha)
    };

    // Exact 7% edge boundary: canvas.height = 1800, 7% = 126, max_anchor_y = 100.
    // 127 succeeds; 126 (7% edge), 100 (<= max_anchor_y), and 1801 (> height) fail.
    let mut edge_ok = base_manifest.clone();
    edge_ok["bottom"] = json!(127);
    write_manifest(root.path(), &edge_ok);
    assert_eq!(load().unwrap().bottom, 127);

    for bad_bottom in [0, 100, 126, 1801] {
        let mut bad = base_manifest.clone();
        bad["bottom"] = json!(bad_bottom);
        write_manifest(root.path(), &bad);
        let err = load().err().unwrap();
        assert!(
            err.to_string().contains("manifest.json"),
            "bottom={bad_bottom}: {err}"
        );
    }

    // Wrong version, wrong pack, and unknown top-level field.
    for (field, val) in [
        ("version", json!(2)),
        ("pack", json!("wrong-pack")),
        ("extra", json!(true)),
    ] {
        let mut bad = base_manifest.clone();
        bad[field] = val;
        write_manifest(root.path(), &bad);
        let err = load().err().unwrap();
        assert!(err.to_string().contains("manifest.json"), "{field}: {err}");
    }

    // Exact 128-char timeline succeeds; invalid timelines fail.
    let mut max_len = base_manifest.clone();
    max_len["timelines"]["waiting"] = json!("a".repeat(128));
    write_manifest(root.path(), &max_len);
    assert!(load().is_ok());

    for (pointer, value, reason) in [
        ("/timelines/main", "unknown", "timelines 与表情映射"),
        ("/timelines/waiting", "笑み", "timelines 与表情映射"),
        ("/timelines/waiting", "跳ぶ", "timelines 与表情映射"),
        ("/idle/chocola/model", "chocola-other", "型号与表情映射"),
    ] {
        let mut bad = base_manifest.clone();
        *bad.pointer_mut(pointer).unwrap() = json!(value);
        write_manifest(root.path(), &bad);
        let err = load().err().unwrap();
        assert!(err.to_string().contains(reason), "{pointer}: {err}");
    }

    for field in ["main", "waiting"] {
        for bad_val in [
            String::new(),
            "   ".into(),
            " lead".into(),
            "trail ".into(),
            "\u{feff}bom".into(),
            "bom\u{feff}".into(),
            "a".repeat(129),
            "bad\nline".into(),
            "bad\0null".into(),
            "bad\x7fdel".into(),
        ] {
            let mut bad = base_manifest.clone();
            bad["timelines"][field] = json!(bad_val);
            write_manifest(root.path(), &bad);
            let err = load().err().unwrap();
            assert!(
                err.to_string().contains("manifest.json"),
                "timelines.{field}={bad_val:?}: {err}"
            );
        }
    }

    let mut extra_timeline = base_manifest.clone();
    extra_timeline["timelines"]["other"] = json!("nope");
    write_manifest(root.path(), &extra_timeline);
    assert!(load().is_err());

    // Missing actor and extra unknown actor in manifest.idle.
    let mut missing_actor = base_manifest.clone();
    missing_actor["idle"]
        .as_object_mut()
        .unwrap()
        .remove("chocola");
    write_manifest(root.path(), &missing_actor);
    let err = load().err().unwrap();
    assert!(err.to_string().contains("chocola"), "{err}");

    let mut extra_actor = base_manifest.clone();
    extra_actor["idle"].as_object_mut().unwrap().insert(
        "ghost".into(),
        json!({"model": "ghost-test", "eyeX": 600.0, "eyeY": 400.0, "scale": 1.2}),
    );
    write_manifest(root.path(), &extra_actor);
    let err = load().err().unwrap();
    assert!(err.to_string().contains("ghost"), "{err}");

    // Wrong driver digest rejected with exact driver path.
    write_manifest(root.path(), &base_manifest);
    let err = Library::snapshot_with_driver_sha384(
        root.path(),
        catalog.id(),
        &catalog.cast,
        &"0".repeat(96),
    )
    .err()
    .unwrap();
    assert!(err.to_string().contains("FreeMoteDriver.js"), "{err}");
}

#[test]
fn selection_model_id_bounds_entry_and_psb_gzip_are_strictly_checked() {
    let catalog = crate::catalog_fixture::catalog();
    let root = tempfile::tempdir().unwrap();
    let (driver_sha, base_manifest, psb_bytes) = build_valid_library(root.path(), &catalog);
    let load = || {
        Library::snapshot_with_driver_sha384(root.path(), catalog.id(), &catalog.cast, &driver_sha)
    };

    let too_long_model = format!("chocola-{}", "a".repeat(93));
    assert_eq!(too_long_model.len(), 101);
    for (key, value) in [
        ("model", json!("chocola-")),
        ("model", json!("chocola--")),
        ("model", json!("chocola-a-")),
        ("model", json!("chocola-a--b")),
        ("model", json!("chocola--a")),
        ("model", json!("vanilla-test")),
        ("model", json!("chocola-../other")),
        ("model", json!("chocola-Upper")),
        ("model", json!(too_long_model)),
        ("eyeX", json!(0.0)),
        ("eyeX", json!(-1.0)),
        ("eyeX", json!(1200.1)),
        ("eyeX", json!(null)),
        ("eyeY", json!(0.0)),
        ("eyeY", json!(-1.0)),
        ("eyeY", json!(1800.1)),
        ("scale", json!(0.0)),
        ("scale", json!(0.009)),
        ("scale", json!(-1.0)),
        ("scale", json!(20.01)),
    ] {
        let mut bad = base_manifest.clone();
        bad["idle"]["chocola"][key] = value.clone();
        write_manifest(root.path(), &bad);
        assert!(load().is_err(), "{key}={value} must fail");
    }

    // Direct non-finite f64 checks on Selection<Unchecked>::check.
    let manifest_path = root.path().join("manifest.json");
    for (eye_x, eye_y, scale) in [
        (f64::NAN, 400.0, 1.2),
        (f64::INFINITY, 400.0, 1.2),
        (600.0, f64::NAN, 1.2),
        (600.0, f64::NEG_INFINITY, 1.2),
        (600.0, 400.0, f64::NAN),
        (600.0, 400.0, f64::INFINITY),
    ] {
        let raw = Selection {
            model: "chocola-test".into(),
            eye_x,
            eye_y,
            scale,
            _state: Unchecked,
        };
        assert!(raw.check("chocola", &catalog.cast, &manifest_path).is_err());
    }

    // Entry validation: wrong character, invalid sizes, missing entry.
    for invalid_entry in [
        json!({"character": "vanilla", "size": 40}),
        json!({"character": "chocola", "size": 39}),
        json!({"character": "chocola", "size": 41}),
        json!({"character": "chocola", "size": 96 * MIB + 1}),
    ] {
        let mut bad = base_manifest.clone();
        bad["models"]["chocola-test"] = invalid_entry.clone();
        write_manifest(root.path(), &bad);
        assert!(load().is_err(), "entry={invalid_entry} must fail");
    }
    let mut missing_entry = base_manifest.clone();
    missing_entry["models"]
        .as_object_mut()
        .unwrap()
        .remove("chocola-test");
    write_manifest(root.path(), &missing_entry);
    assert!(load().is_err());

    // Restore valid manifest, test corrupt / concatenated / truncated / bad-header / missing .psb.gz.
    write_manifest(root.path(), &base_manifest);
    let psb_path = root.path().join("characters/chocola/chocola-test.psb.gz");
    let mut corrupt_crc = psb_bytes.clone();
    let crc_pos = corrupt_crc.len() - 8;
    corrupt_crc[crc_pos] ^= 1;
    let concatenated = [psb_bytes.clone(), psb_bytes.clone()].concat();
    let truncated = psb_bytes[..psb_bytes.len() - 4].to_vec();
    let bad_magic = valid_psb_gzip(*b"NOTP\0\x04\0\0", 32);
    let bad_version = valid_psb_gzip(*b"PSB\0\x02\0\0\0", 32);
    for (label, invalid_bytes) in [
        ("corrupt_crc", corrupt_crc),
        ("concatenated", concatenated),
        ("truncated", truncated),
        ("empty", vec![]),
        ("bad_magic", bad_magic),
        ("bad_version", bad_version),
    ] {
        fs::write(&psb_path, invalid_bytes).unwrap();
        let err = load().err().unwrap();
        assert!(
            err.to_string().contains("chocola-test.psb.gz"),
            "{label}: {err}"
        );
    }

    fs::remove_file(&psb_path).unwrap();
    let err = load().err().unwrap();
    assert!(err.to_string().contains("chocola-test.psb.gz"), "{err}");
}
