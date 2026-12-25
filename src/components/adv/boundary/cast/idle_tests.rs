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
    max_len["timelines"]["main"] = json!("a".repeat(128));
    write_manifest(root.path(), &max_len);
    assert!(load().is_ok());

    for field in ["main", "waiting"] {
        for bad_val in [
            String::new(),
            "   ".into(),
            " lead".into(),
            "trail ".into(),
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
