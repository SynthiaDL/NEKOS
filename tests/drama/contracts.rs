#[test]
fn activity_schema_rejects_removed_topology_fields() {
    let schema = serde_json::to_string(&schemars::schema_for!(
        nekos::components::planning::drama::activity::Activity
    ))
    .unwrap();
    for field in [
        "roles",
        "edges",
        "stimulus",
        "evidence",
        "kind",
        "initiators",
    ] {
        assert!(!schema.contains(field));
    }
    assert!(schema.contains("matter"));
    assert!(!schema.contains("quote"));
    assert!(
        serde_json::from_value::<nekos::components::planning::drama::activity::Activity>(
            serde_json::json!({
        "kind":"dyadic","participants":["a","b"],"matter":"original","roles":[]})
        )
        .is_err()
    );
}
