use super::*;
use serde_json::json;

#[test]
fn retired_payoff_is_not_a_comedy_task() {
    let wire = json!({"player_character":"嘉祥","foreground":["香草"],"task":{"id":"tea-hook","detail":"桌上的红茶糖"}});
    assert!(serde_json::from_value::<DesignerInput>(wire).is_err());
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
    let checked = input.check().unwrap();
    let encoded = serde_json::to_value(&checked).unwrap();
    assert_eq!(
        encoded["player_character"],
        json!(checked.player_character())
    );
    wire.as_object_mut().unwrap().remove("phase");
    wire.as_object_mut().unwrap().remove("candidate_count");
    assert_eq!(encoded, wire);
    assert!(!checked.opening_constraints().foreground.is_empty());
}
