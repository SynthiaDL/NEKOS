use super::Usage;

#[test]
fn usage_rejects_incomplete_persistent_records() {
    assert!(
        serde_json::from_str::<Usage>(
            r#"{"input_tokens":10,"cached_input_tokens":5,"output_tokens":4,"total_tokens":14}"#
        )
        .is_err()
    );
    let usage = Usage::ZERO;
    assert_eq!(
        serde_json::from_str::<Usage>(&serde_json::to_string(&usage).unwrap()).unwrap(),
        usage
    );
    for field in [
        "cache_write_input_tokens",
        "visible_output_tokens",
        "reasoning_tokens",
    ] {
        let mut incomplete = serde_json::to_value(&usage).unwrap();
        incomplete.as_object_mut().unwrap().remove(field);
        assert!(
            serde_json::from_value::<Usage>(incomplete).is_err(),
            "{field}"
        );
    }

    let mut with_unknown = serde_json::to_value(&usage).unwrap();
    with_unknown
        .as_object_mut()
        .unwrap()
        .insert("extra_field".into(), serde_json::json!(1));
    assert!(serde_json::from_value::<Usage>(with_unknown).is_err());
}
