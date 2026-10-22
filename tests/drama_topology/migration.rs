use super::support::{advance, fixture};
use nekos::components::planning::drama::DramaState;
use nekos::components::planning::drama::topology::Estimate;
use nekos::components::planning::drama::topology::Kind;
use nekos::components::planning::drama::topology::Span;
use nekos::components::planning::drama::topology::Structure;

#[test]
fn historical_quote_snapshots_load_but_serialize_as_matter() {
    let old = serde_json::json!({"kind":"dyadic","participants":["a","b"],"initiators":["a"],"quote":"递茶关照"});
    assert!(serde_json::from_value::<Structure>(old.clone()).is_err());
    let mut world =
        serde_json::to_value(nekos::components::planning::state::PlanningState::default()).unwrap();
    world["drama"]["topology"]["turns"] =
        serde_json::json!([{"turn":1,"structures":[old],"scenes":[]}]);
    let record = nekos::components::planning::state::PlanningState::decode(&world.to_string())
        .unwrap()
        .drama
        .unwrap()
        .topology
        .turns
        .remove(0)
        .structures
        .remove(0);
    assert_eq!(record.matter, "递茶关照");
    assert_eq!(record.estimate(), None);
    assert!(matches!(
        record.interaction,
        nekos::components::planning::drama::topology::StructureKind::Dyadic {
            duration: nekos::components::planning::drama::topology::ActivityDuration::Unknown,
            ..
        }
    ));
    // Stored historical unknown timing is readable, but current model recognition
    // cannot introduce a new dyad without a complete estimate.
    assert!(
        nekos::components::planning::drama::topology::State::default()
            .refresh(
                &[nekos::components::planning::drama::topology::Turn {
                    turn: 1,
                    structures: vec![record.clone()],
                    scenes: vec![]
                }],
                &[(1, "committed")],
                &["a".into(), "b".into()]
            )
            .is_err()
    );
    let saved = serde_json::to_value(record).unwrap();
    assert_eq!(saved["matter"], "递茶关照");
    assert!(saved.get("quote").is_none());
    let reloaded: Structure = serde_json::from_value(saved).unwrap();
    assert_eq!(reloaded.estimate(), None);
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
    assert!(serde_json::from_value::<DramaState>(legacy.clone()).is_err());
    let mut world =
        serde_json::to_value(nekos::components::planning::state::PlanningState::default()).unwrap();
    world["drama"] = legacy;
    let loaded = nekos::components::planning::state::PlanningState::decode(&world.to_string())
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
    let mut world =
        serde_json::to_value(nekos::components::planning::state::PlanningState::default()).unwrap();
    world["drama"]["topology"]["turns"] =
        serde_json::json!([{"turn":1,"structures":[old],"scenes":[]}]);
    let record = nekos::components::planning::state::PlanningState::decode(&world.to_string())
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
        record.since().unwrap().estimate,
        Some(Estimate {
            shortest: Span::FewMinutes,
            longest: Span::FewMinutes
        })
    );
    let saved = serde_json::to_value(&record).unwrap();
    assert!(saved.get("duration").is_none());
    assert_eq!(saved["since"]["estimate"]["longest"], "few_minutes");
    let reloaded: Structure = serde_json::from_value(saved).unwrap();
    assert_eq!(reloaded.since(), record.since());
}

#[test]
fn realization_wire_preserves_complete_relations_and_rejects_partial_ones() {
    use nekos::components::planning::drama::realization::Counterpart;
    use nekos::components::planning::drama::realization::Realization;
    use nekos::components::planning::drama::realization::Relationship;
    for required in [false, true] {
        for player_dependent in [false, true] {
            let wire = serde_json::json!({"scale":"multi_beat", "required":required,
                "relation":"interaction", "counterpart":"player", "player_dependent":player_dependent});
            let decoded: Realization = serde_json::from_value(wire.clone()).unwrap();
            assert_eq!(decoded.required(), required);
            assert_eq!(decoded.player_dependent(), player_dependent);
            assert_eq!(serde_json::to_value(decoded).unwrap(), wire);
        }
    }
    let solo = serde_json::json!({"scale":"single_beat", "required":false,
        "relation":null, "counterpart":null, "player_dependent":false});
    let decoded: Realization = serde_json::from_value(solo.clone()).unwrap();
    assert_eq!(decoded.relationship, Relationship::Solo);
    assert_eq!(serde_json::to_value(decoded).unwrap(), solo);
    for (field, value) in [
        ("required", serde_json::json!(true)),
        ("player_dependent", serde_json::json!(true)),
        ("counterpart", serde_json::json!("npc")),
        ("relation", serde_json::json!("participation")),
    ] {
        let mut invalid = solo.clone();
        invalid[field] = value;
        assert!(serde_json::from_value::<Realization>(invalid).is_err());
    }
    let named = Realization {
        scale: nekos::components::planning::drama::realization::Scale::SingleBeat,
        relationship: Relationship::Required {
            relation: nekos::components::planning::drama::realization::Relation::Interaction,
            counterpart: Counterpart::Npc("npc".into()),
        },
    };
    assert_eq!(named.counterpart().map(String::as_str), Some("npc"));
}

#[test]
fn adjustment_wire_keeps_branch_payloads_and_rejects_partial_actions() {
    use nekos::components::planning::drama::topology::Adjustment;
    let base = serde_json::json!({"structure":{"kind":"dyadic","participants":["a","b"],"initiators":["a"]},
        "actor":null,"action":null,"counterpart":null,"target_initiators":[],"reason":"test"});
    for (action, actor, counterpart, initiators, matter) in [
        (
            serde_json::Value::Null,
            serde_json::Value::Null,
            serde_json::Value::Null,
            serde_json::json!([]),
            None,
        ),
        (
            serde_json::json!("omit"),
            serde_json::json!("a"),
            serde_json::Value::Null,
            serde_json::json!([]),
            None,
        ),
        (
            serde_json::json!("rewire"),
            serde_json::json!("a"),
            serde_json::json!("c"),
            serde_json::json!(["a"]),
            None,
        ),
        (
            serde_json::json!("pair"),
            serde_json::json!("a"),
            serde_json::json!("c"),
            serde_json::json!([]),
            Some("tea"),
        ),
    ] {
        let mut wire = base.clone();
        wire["action"] = action;
        wire["actor"] = actor;
        wire["counterpart"] = counterpart;
        wire["target_initiators"] = initiators;
        if let Some(matter) = matter {
            wire["matter"] = serde_json::json!(matter);
        }
        let decoded: Adjustment = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), wire);
    }
    for action in ["omit", "rewire", "pair"] {
        let mut wire = base.clone();
        wire["action"] = serde_json::json!(action);
        assert!(serde_json::from_value::<Adjustment>(wire).is_err());
    }
}
