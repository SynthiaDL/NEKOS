use super::*;
use serde_json::json;

#[test]
fn payoff_export_and_validation_share_the_configured_upper_bound() {
    let input: DesignerInput = serde_json::from_value(json!({
        "player_character":"嘉祥", "foreground":["香草"],
        "committed_turns":[{"turn":1,"narrative":"桌上留着一盒红茶糖。"}],
        "task":{
            "id":"tea-hook", "detail":"桌上的红茶糖", "earliest_time":null,
            "created_turn":1, "created_at":"2026-10-19T10:00:00Z",
            "status":"ready", "evidence":[{"turn":1}], "ready_since":1,
            "payoff_backoff_until_turn":null, "payoff_miss_count":0
        }
    }))
    .unwrap();
    let checked = input.check(DesignerPhase::Payoff).unwrap();
    let config = nekos::components::planning::config::file::load_drama_config(
        std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/config/planning.toml")),
    )
    .unwrap()
    .unwrap();
    let count = config.event_designer().payoff.candidate_count;
    let request = designer_request(config.event_designer(), &checked).unwrap();
    let opening = json!({
        "cue":"香草拿起红茶糖准备品尝",
        "actors":["香草"], "selection_actors":["香草"]
    });
    let raw = request
        .check_output(json!({"candidates":[opening.clone()]}))
        .unwrap();
    assert_eq!(
        validate_designer_output(&checked, count, raw).unwrap()["valid_indices"],
        json!([0])
    );
    assert!(request.check_output(json!({"candidates":[]})).is_ok());
    assert!(
        request
            .check_output(json!({"candidates":vec![opening; count + 1]}))
            .is_err()
    );
}

#[test]
fn checked_input_preserves_reference_fields_and_removes_envelope_metadata() {
    let mut wire: Value =
        serde_json::from_str(include_str!("../../tests/fixtures/drama-comedy-input.json"))
            .unwrap();
    wire["phase"] = json!("opaque metadata");
    wire["candidate_count"] = json!(99);
    wire["extra_reference"] = json!({"facts": ["one"]});
    let input: DesignerInput = serde_json::from_value(wire.clone()).unwrap();
    let checked = input.check(DesignerPhase::Comedy).unwrap();
    let encoded = serde_json::to_value(&checked).unwrap();
    assert_eq!(
        encoded["player_character"],
        json!(checked.player_character())
    );
    wire.as_object_mut().unwrap().remove("phase");
    wire.as_object_mut().unwrap().remove("candidate_count");
    assert_eq!(encoded, wire);
    assert!(checked.opening_constraints().is_ok());
}
