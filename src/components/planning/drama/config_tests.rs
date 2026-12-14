use super::super::tests::intervention_fixture;

#[test]
fn runtime_configuration_is_an_immutable_snapshot_with_stable_seed_serialization() {
    let (raw, _, actors) = intervention_fixture();
    let expected = serde_json::to_value(&raw).unwrap();
    let checked = raw.check(&actors).unwrap();
    let clone = checked.clone();
    let mut edited = clone.into_unchecked();
    *edited.turn_pressure_mut() += 10.0;
    assert_eq!(serde_json::to_value(&checked).unwrap(), expected);
    assert_eq!(checked.characters(), actors);
    let rechecked = edited.clone().check(&actors).unwrap();
    assert_eq!(*rechecked.turn_pressure(), *checked.turn_pressure() + 10.0);
    assert_eq!(rechecked.characters(), checked.characters());
    assert!(edited.clone().check(&[]).is_err());
    let mut duplicate = actors.clone();
    duplicate.push(actors[0].clone());
    assert!(edited.clone().check(&duplicate).is_err());
    *edited.probability_divisor_mut() = 0.0;
    assert!(edited.check(&actors).is_err());
}
