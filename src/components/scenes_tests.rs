use super::SceneFile;
use nekos_contracts::state::Unchecked;

#[test]
fn invariant_scene_has_valid_initial_time_and_nonempty_context() {
    let valid = SceneFile::<Unchecked> {
        state: Unchecked,
        version: 2,
        id: "bakery".into(),
        title: "Bakery".into(),
        initial_time: "2026-09-03T12:00:00+09:00".into(),
        context: "### 时间：2026-09-03T12:00:00+09:00\n\n世界：店内很安静。".into(),
    };
    valid.clone().check().unwrap();

    let mut old_version = valid.clone();
    old_version.version = 1;
    assert!(old_version.check().is_err());

    let mut invalid = valid.clone();
    invalid.initial_time = "noon".into();
    assert!(invalid.check().is_err());

    let mut padded_time = valid.clone();
    padded_time.initial_time = " 2026-09-03T12:00:00+09:00 ".into();
    assert!(padded_time.check().is_err());

    let mut mismatched_header = valid.clone();
    mismatched_header.context =
        "### 时间：2026-09-03T13:00:00+09:00\n\n世界：店内很安静。".into();
    assert!(mismatched_header.check().is_err());

    let mut blank_line_before_mismatched_header = valid.clone();
    blank_line_before_mismatched_header.context =
        "\n  \n### 时间：2026-09-03T13:00:00+09:00\n\n世界：店内很安静。".into();
    assert!(blank_line_before_mismatched_header.check().is_err());

    let mut invalid = valid;
    invalid.context.clear();
    assert!(invalid.check().is_err());
}

#[test]
fn scene_wire_roundtrips_and_rejects_removed_and_unknown_fields() {
    let wire = serde_json::json!({
        "version": 2, "id": "scene", "title": "Scene",
        "initial_time": "2026-10-01T12:00:00Z", "context": "room"
    });
    let checked = serde_json::from_value::<SceneFile<Unchecked>>(wire.clone())
        .unwrap()
        .check()
        .unwrap();
    assert_eq!(serde_json::to_value(&checked).unwrap(), wire);
    assert_eq!(checked.into_parts().id, "scene");
    let mut legacy_time = wire.clone();
    legacy_time.as_object_mut().unwrap().remove("initial_time");
    legacy_time["current_time"] = serde_json::json!("2026-10-01T12:00:00Z");
    assert!(serde_json::from_value::<SceneFile<Unchecked>>(legacy_time).is_err());
    let mut removed = wire.clone();
    removed["character_canon"] = serde_json::json!("old facts");
    assert!(serde_json::from_value::<SceneFile<Unchecked>>(removed).is_err());
    let mut unknown = wire;
    unknown["unexpected"] = serde_json::json!(true);
    assert!(serde_json::from_value::<SceneFile<Unchecked>>(unknown).is_err());
}

#[test]
fn scene_file_load_checks_time_after_toml_decoding() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("story.toml");
    let mut scene = toml::toml! {
        version = 2
        id = "room"
        title = "Room"
        initial_time = "2026-10-01T12:00:00Z"
        context = "### 时间：2026-10-01T12:00:00Z"
    };
    std::fs::write(&path, toml::to_string(&scene).unwrap()).unwrap();
    assert_eq!(SceneFile::load(&path).unwrap().id(), "room");

    scene["initial_time"] = "2026-10-01T13:00:00Z".into();
    std::fs::write(&path, toml::to_string(&scene).unwrap()).unwrap();
    assert!(SceneFile::load(&path).is_err());
}
