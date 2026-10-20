use super::support::{advance, fixture};
use nekos::domain::drama::{
    InterventionState,
    topology::{Estimate, Kind, Span, Structure},
};

#[test]
fn historical_quote_snapshots_load_but_serialize_as_matter() {
    let old = serde_json::json!({"kind":"dyadic","participants":["a","b"],"initiators":["a"],"quote":"递茶关照"});
    assert!(serde_json::from_value::<Structure>(old.clone()).is_err());
    let mut world = serde_json::to_value(nekos::domain::world::WorldState::default()).unwrap();
    world["drama"]["topology"]["turns"] =
        serde_json::json!([{"turn":1,"structures":[old],"scenes":[]}]);
    let record = nekos::domain::world::WorldState::decode(&world.to_string())
        .unwrap()
        .drama
        .unwrap()
        .topology
        .turns
        .remove(0)
        .structures
        .remove(0);
    assert_eq!(record.matter, "递茶关照");
    let saved = serde_json::to_value(record).unwrap();
    assert_eq!(saved["matter"], "递茶关照");
    assert!(saved.get("quote").is_none());
}

#[test]
fn two_slot_snapshots_load_into_the_direction_list() {
    let (config, assessment, state, actors) = fixture(Kind::IndependentEnvironment, &["a"]);
    let mut direction_state = state.clone();
    direction_state.pressure = 100.0;
    direction_state.cooldown_remaining = 0;
    let drawn = (0..50)
        .find_map(|seed| {
            let mut next = direction_state.clone();
            advance(&config, &assessment, &mut next, &actors, seed);
            next.directions.first().cloned()
        })
        .unwrap();
    let mut legacy = serde_json::to_value(&state).unwrap();
    legacy["main"] = serde_json::to_value(&drawn).unwrap();
    legacy.as_object_mut().unwrap().remove("directions");
    assert!(serde_json::from_value::<InterventionState>(legacy.clone()).is_err());
    let mut world = serde_json::to_value(nekos::domain::world::WorldState::default()).unwrap();
    world["drama"] = legacy;
    let loaded = nekos::domain::world::WorldState::decode(&world.to_string())
        .unwrap()
        .drama
        .unwrap();
    assert_eq!(loaded.directions, vec![drawn]);
    let saved = serde_json::to_value(&loaded).unwrap();
    assert!(saved.get("main").is_none());
    assert_eq!(saved["directions"].as_array().unwrap().len(), 1);
}

#[test]
fn single_bucket_snapshots_load_as_ranges() {
    let old = serde_json::json!({"kind":"dyadic","participants":["a","b"],"initiators":["a"],
        "matter":"queue","duration":"until_condition","duration_basis":"common_sense",
        "since":{"turn":1,"at":null,"estimate":"few_minutes"}});
    assert!(serde_json::from_value::<Structure>(old.clone()).is_err());
    let mut world = serde_json::to_value(nekos::domain::world::WorldState::default()).unwrap();
    world["drama"]["topology"]["turns"] =
        serde_json::json!([{"turn":1,"structures":[old],"scenes":[]}]);
    let record = nekos::domain::world::WorldState::decode(&world.to_string())
        .unwrap()
        .drama
        .unwrap()
        .topology
        .turns
        .remove(0)
        .structures
        .remove(0);
    assert_eq!(
        record.estimate(),
        Some(Estimate {
            shortest: Span::QuarterHour,
            longest: Span::Hour
        })
    );
    assert_eq!(
        record.since.as_ref().unwrap().estimate,
        Some(Estimate {
            shortest: Span::FewMinutes,
            longest: Span::FewMinutes
        })
    );
    let saved = serde_json::to_value(&record).unwrap();
    assert!(saved.get("duration").is_none());
    assert_eq!(saved["since"]["estimate"]["longest"], "few_minutes");
    let reloaded: Structure = serde_json::from_value(saved).unwrap();
    assert_eq!(reloaded.since, record.since);
}
