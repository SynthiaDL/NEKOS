use nekos::components::planning::drama::MetricEvidence;
use nekos::components::planning::drama::Metrics;

#[test]
fn metrics_are_per_actor_and_obsolete_global_schema_is_rejected() {
    let schema = serde_json::to_string(&schemars::schema_for!(Metrics)).unwrap();
    assert!(!schema.contains("scene_focus"));
    assert!(!schema.contains("expression"));
    assert!(!schema.contains("interaction_topology"));
    assert!(schema.contains("ActorMetrics"));
    assert!(!schema.contains("quote"));
    assert!(
        serde_json::from_value::<MetricEvidence>(
            serde_json::json!({"turn":19,"quote":"legacy excerpt"})
        )
        .is_err()
    );
    assert!(serde_json::from_value::<Metrics>(serde_json::json!({"expression":"mostly_changing","persona_facets":"mostly_changing","interaction_topology":"mostly_changing","scene_focus":"mostly_repeating"})).is_err());
}

#[test]
fn compact_topology_schema_rejects_removed_analysis_fields() {
    let schema = serde_json::to_string(&schemars::schema_for!(
        nekos::components::planning::drama::topology::Structure
    ))
    .unwrap();
    for field in ["roles", "edges", "stimulus", "evidence"] {
        assert!(!schema.contains(field));
    }
    assert!(schema.contains("matter"));
    assert!(!schema.contains("quote"));
    assert!(
        serde_json::from_value::<nekos::components::planning::drama::topology::Structure>(
            serde_json::json!({
        "kind":"dyadic","participants":["a","b"],"matter":"original","roles":[]})
        )
        .is_err()
    );
}
