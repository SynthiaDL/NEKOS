//! Historical v16 payload shapes are normalized only at the stored-world decode boundary.
//! Model outputs and live domain transitions must already use the current shape.
use serde_json::{Value, json};

pub(super) fn normalize(mut world: Value) -> Value {
    let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) else {
        return world;
    };
    let old = [drama.remove("main"), drama.remove("parallel")]
        .into_iter()
        .flatten()
        .filter(|v| !v.is_null())
        .collect::<Vec<_>>();
    let directions = drama.entry("directions").or_insert_with(|| json!([]));
    if let Some(current) = directions.as_array_mut() {
        current.splice(0..0, old);
    }
    for key in ["appearances", "replaced", "protected_actors"] {
        drama.entry(key).or_insert_with(|| json!([]));
    }
    drama.entry("appearances_through").or_insert(json!(0));
    drama.entry("missed_facets").or_insert_with(|| json!({}));
    for direction in items(drama.get_mut("directions")) {
        normalize_direction(direction);
    }
    if let Some(pending) = drama.get_mut("pending_allocation") {
        if let Some(direction) = pending.get_mut("direction") {
            normalize_direction(direction);
        }
        for actor in items(pending.get_mut("eligibility")) {
            for facet in items(actor.get_mut("active_facets")) {
                for citation in items(facet.get_mut("evidence")) {
                    remove(citation, "quote");
                }
            }
        }
    }
    for retired in items(drama.get_mut("ended")) {
        if let Some(direction) = retired.get_mut("direction") {
            normalize_direction(direction);
        }
    }
    for batch in items(drama.get_mut("appearances")) {
        for facet in items(batch.get_mut("facets")) {
            remove(facet, "quote");
        }
    }
    if let Some(metrics) = drama.get_mut("metrics") {
        for actor in items(metrics.get_mut("actors")) {
            for evidence in items(actor.get_mut("evidence")) {
                remove(evidence, "quote");
            }
        }
    }
    if let Some(topology) = drama.get_mut("topology") {
        for adjustment in items(topology.get_mut("adjustments")) {
            normalize_adjustment(adjustment);
        }
        for turn in items(topology.get_mut("turns")) {
            if let Some(row) = turn.as_object_mut() {
                row.entry("scenes").or_insert_with(|| json!([]));
            }
            for structure in items(turn.get_mut("structures")) {
                normalize_structure(structure);
            }
            for scene in items(turn.get_mut("scenes")) {
                normalize_since(scene);
            }
        }
    }
    if let Some(creative) = drama.get_mut("creative") {
        if let Some(row) = creative.as_object_mut() {
            row.entry("proposal_rejections")
                .or_insert_with(|| json!([]));
        }
        for record in items(creative.get_mut("proposal_rejections")) {
            if let Some(row) = record.as_object_mut()
                && let Some(source) = row.remove("source")
                && !row.contains_key("sources")
            {
                // Historical records used comma-separated labels; current records preserve each label.
                if let Some(source) = source.as_str() {
                    row.insert(
                        "sources".into(),
                        json!(source.split(',').collect::<Vec<_>>()),
                    );
                }
            }
        }
        for key in ["events", "hooks"] {
            for record in items(creative.get_mut(key)) {
                for citation in items(record.get_mut("evidence")) {
                    remove(citation, "quote");
                }
                if let Some(citation) = record
                    .get_mut("proposal")
                    .and_then(|p| p.get_mut("existing_evidence"))
                {
                    remove(citation, "quote");
                }
            }
        }
    }
    world
}

fn items(value: Option<&mut Value>) -> impl Iterator<Item = &mut Value> {
    value.and_then(Value::as_array_mut).into_iter().flatten()
}
fn remove(value: &mut Value, key: &str) {
    if let Some(row) = value.as_object_mut() {
        row.remove(key);
    }
}
fn normalize_direction(direction: &mut Value) {
    if let Some(row) = direction.as_object_mut() {
        row.entry("topology_allocation").or_insert(json!(false));
    }
    if let Some(episode) = direction.get_mut("episode") {
        remove(episode, "established_interaction");
        for evidence in items(episode.get_mut("evidence")) {
            remove(evidence, "observation");
        }
    }
}
/// Before tagged actions, rejecting a rewire opening changed it to omit but left its
/// original initiating actor list behind. Only that known stored shape is normalized.
fn normalize_adjustment(adjustment: &mut Value) {
    if adjustment.get("action").and_then(Value::as_str) == Some("omit")
        && adjustment
            .get("actor")
            .and_then(Value::as_str)
            .is_some_and(|a| !a.is_empty())
        && adjustment.get("counterpart").is_some_and(Value::is_null)
        && adjustment.get("matter").is_none_or(Value::is_null)
        && adjustment
            .get("target_initiators")
            .and_then(Value::as_array)
            .is_some_and(|names| {
                names.len() == 1 && names[0].as_str().is_some_and(|name| !name.is_empty())
            })
    {
        adjustment["target_initiators"] = json!([]);
    }
}
fn normalize_structure(structure: &mut Value) {
    if let Some(row) = structure.as_object_mut() {
        // Solo/bystander structures never used activity timing. Historical DTOs
        // could nevertheless store it; discard only these inapplicable fields.
        if matches!(
            row.get("kind").and_then(Value::as_str),
            Some("independent_environment" | "observer_comment" | "co_observe")
        ) {
            for field in ["shortest", "longest", "duration_basis"] {
                row.insert(field.into(), Value::Null);
            }
            row.remove("duration");
            row.remove("since");
        }
        if let Some(quote) = row.remove("quote") {
            row.entry("matter").or_insert(quote);
        }
        if row
            .get("duration")
            .is_some_and(|v| v.is_string() || v.is_null())
        {
            let duration = row.remove("duration").unwrap();
            if duration.is_string()
                && (row.get("shortest").is_none_or(Value::is_null)
                    || row.get("longest").is_none_or(Value::is_null))
            {
                let (short, long) = range(&duration);
                row.insert("shortest".into(), short);
                row.insert("longest".into(), long);
            }
        }
    }
    normalize_since(structure);
}
fn normalize_since(record: &mut Value) {
    if let Some(estimate) = record
        .get_mut("since")
        .and_then(|v| v.get_mut("estimate"))
        .filter(|v| v.is_string())
    {
        let (shortest, longest) = range(estimate);
        *estimate = json!({"shortest":shortest,"longest":longest});
    }
}
fn range(duration: &Value) -> (Value, Value) {
    if duration == "until_condition" {
        (json!("quarter_hour"), json!("hour"))
    } else {
        (duration.clone(), duration.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::state::PlanningState;

    #[test]
    fn historical_evidence_is_normalized_without_touching_diagnostic_payloads() {
        let mut world = serde_json::to_value(PlanningState::default()).unwrap();
        world["drama"]["appearances"] =
            json!([{"turn":1,"facets":[{"actor":"a","facet_id":"f","quote":"old"}]}]);
        world["drama"]["metrics"] = json!({"actors":[{"actor":"a","persona_facets":"mostly_repeating","evidence":[{"turn":1,"quote":"old"}]}]});
        let trace = json!({"turn":1,"quote":"keep diagnostic","duration":"unknown","main":"raw"});
        world["drama"]["last_trace"] = trace.clone();
        let decoded = PlanningState::decode(&world.to_string()).unwrap();
        let current = serde_json::to_value(&decoded).unwrap();
        assert!(
            current["drama"]["appearances"][0]["facets"][0]
                .get("quote")
                .is_none()
        );
        assert!(
            current["drama"]["metrics"]["actors"][0]["evidence"][0]
                .get("quote")
                .is_none()
        );
        assert_eq!(current["drama"]["last_trace"], trace);
        assert_eq!(
            PlanningState::decode(&current.to_string()).unwrap(),
            decoded
        );
        assert!(serde_json::from_value::<PlanningState>(world).is_err());
    }

    #[test]
    fn directions_and_nested_citations_are_migrated_before_domain_decode() {
        let mut world = serde_json::to_value(PlanningState::default()).unwrap();
        let direction = json!({"episode":{"id":"d","selections":[],"created_turn":1,
            "created_at":"2026-10-01T12:00:00Z","status":"active","reason":"cast",
            "established_interaction":"old summary",
            "evidence":[{"actor":"a","facet_id":"f","realized":true,"turn":1,"observation":"old text"}]},"opening":null});
        world["drama"]["main"] = direction.clone();
        world["drama"].as_object_mut().unwrap().remove("directions");
        world["drama"]["pending_allocation"] = json!({"direction":direction,"eligibility":[{
            "actor":"a","available":true,"exclusions":[],"active_facets":[{"facet_id":"f","evidence":[{"turn":1,"quote":"old"}]}]
        }]});
        world["drama"]["creative"]["hooks"] = json!([{"id":"h","event_id":"e","status":"established","created_turn":1,"reason":"fact","ready_since":null,
            "proposal":{"detail":"fact","existing_evidence":{"turn":1,"quote":"old"},"future_direction":"possible","earliest_time":null,"required_conditions":[],"invalidating_conditions":[]},
            "evidence":[{"turn":1,"quote":"old"}]}]);
        let decoded = PlanningState::decode(&world.to_string()).unwrap();
        let state = decoded.drama.as_ref().unwrap();
        assert_eq!(state.directions.len(), 1);
        assert!(!state.directions[0].topology_allocation);
        assert_eq!(state.directions[0].core.evidence[0].turn, Some(1));
        assert_eq!(
            state.pending_allocation.as_ref().unwrap().eligibility[0].active_facets[0].evidence[0]
                .turn,
            1
        );
        assert_eq!(
            state.creative.hooks[0]
                .proposal
                .existing_evidence
                .as_ref()
                .unwrap()
                .turn,
            1
        );
        let current = serde_json::to_value(&decoded).unwrap();
        assert!(current["drama"].get("main").is_none());
        assert!(!current.to_string().contains("old summary"));
        assert!(!current.to_string().contains("quote"));
        assert_eq!(
            PlanningState::decode(&current.to_string()).unwrap(),
            decoded
        );
    }

    #[test]
    fn rejected_rewire_omit_payload_is_normalized_only_for_stored_worlds() {
        let adjustment = json!({"structure":{"kind":"dyadic","participants":["a","b"],"initiators":["a"]},
            "actor":"a","action":"omit","counterpart":null,"target_initiators":["a"],
            "reason":"no eligible event opening; omit instead"});
        assert!(
            serde_json::from_value::<crate::components::planning::drama::topology::Adjustment>(
                adjustment.clone()
            )
            .is_err()
        );
        let mut world = serde_json::to_value(PlanningState::default()).unwrap();
        world["drama"]["topology"]["adjustments"] = json!([adjustment]);
        let decoded = PlanningState::decode(&world.to_string()).unwrap();
        assert_eq!(
            decoded.drama.as_ref().unwrap().topology.omitted(),
            std::collections::BTreeSet::from(["a".into()])
        );
        let saved = serde_json::to_value(&decoded).unwrap();
        assert_eq!(
            saved["drama"]["topology"]["adjustments"][0]["target_initiators"],
            json!([])
        );
        assert_eq!(PlanningState::decode(&saved.to_string()).unwrap(), decoded);
        // Mirrored rewires retained the original initiating actor, which can differ
        // from the actor now being omitted.
        world["drama"]["topology"]["adjustments"][0]["target_initiators"] = json!(["b"]);
        assert!(PlanningState::decode(&world.to_string()).is_ok());
        world["drama"]["topology"]["adjustments"][0]["target_initiators"] = json!(["a", "b"]);
        assert!(PlanningState::decode(&world.to_string()).is_err());
    }

    #[test]
    fn stored_solo_timing_is_discarded_without_accepting_it_from_models() {
        let structure = json!({"kind":"observer_comment", "participants":["a"], "initiators":["a"],
            "matter":"tea", "shortest":"few_minutes", "longest":"quarter_hour", "duration_basis":"common_sense",
            "since":{"turn":1,"at":null,"estimate":null}});
        assert!(
            serde_json::from_value::<crate::components::planning::drama::topology::Structure>(
                structure.clone()
            )
            .is_err()
        );
        let mut since_only = structure.clone();
        for field in ["shortest", "longest", "duration_basis"] {
            since_only[field] = Value::Null;
        }
        assert!(
            serde_json::from_value::<crate::components::planning::drama::topology::Structure>(
                since_only
            )
            .is_err()
        );
        let mut world = serde_json::to_value(PlanningState::default()).unwrap();
        world["drama"]["topology"]["turns"] =
            json!([{"turn":1,"structures":[structure],"scenes":[]}]);
        let decoded = PlanningState::decode(&world.to_string()).unwrap();
        let structure = &decoded.drama.as_ref().unwrap().topology.turns[0].structures[0];
        assert_eq!(structure.estimate(), None);
        assert_eq!(structure.duration_basis(), None);
        assert_eq!(structure.since(), None);
        let saved = serde_json::to_value(&decoded).unwrap();
        assert!(saved["drama"]["topology"]["turns"][0]["structures"][0]["shortest"].is_null());
        assert_eq!(PlanningState::decode(&saved.to_string()).unwrap(), decoded);
    }

    #[test]
    fn old_shape_conversion_does_not_accept_unsupported_versions_or_bad_ranges() {
        let mut world = serde_json::to_value(PlanningState::default()).unwrap();
        world["version"] = json!(15);
        assert!(matches!(
            PlanningState::decode(&world.to_string()),
            Err(crate::components::error::Error::IncompatiblePlanningState)
        ));
        world["version"] = json!(16);
        world["drama"]["topology"]["turns"] = json!([{"turn":1,"structures":[{
            "kind":"dyadic","participants":["a","b"],"initiators":["a"],"quote":"old matter",
            "duration":"not_a_duration","since":null
        }],"scenes":[]}]);
        assert!(PlanningState::decode(&world.to_string()).is_err());
        world["drama"]["directions"] = json!("corrupt");
        assert!(PlanningState::decode(&world.to_string()).is_err());
    }
}
