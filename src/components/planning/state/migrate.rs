//! Historical v16/v17 payloads migrate only at the stored-document boundary.
//! Model outputs and live domain transitions must already use the current shape.
use serde_json::{Value, json};

/// Begin relationship scheduling at the loaded commit, without replaying pre-feature history.
pub(super) fn relationships_to_current(
    mut world: Value,
    committed_turn: Option<usize>,
) -> crate::components::error::Result<Value> {
    let inferred = world["drama"]["window_turns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .max()
        .unwrap_or(0)
        .max(world["drama"]["appearances_through"].as_u64().unwrap_or(0));
    let inferred = usize::try_from(inferred)
        .map_err(|_| crate::components::error::Error::IncompatiblePlanningState)?;
    let boundary = committed_turn.unwrap_or(inferred);
    let state = crate::components::planning::relationship::State {
        through: boundary,
        last_advanced_turn: boundary,
        ..Default::default()
    };
    world["relationships"] = serde_json::to_value(state)?;
    world["version"] = json!(18);
    Ok(world)
}

fn remove_protection(value: &mut Value) {
    match value {
        Value::Object(row) => {
            row.remove("planner_interruptible");
            if row.contains_key("at") && row.contains_key("turn") && row.contains_key("estimate") {
                row.entry("observed_at").or_insert(Value::Null);
            }
            for child in row.values_mut() {
                remove_protection(child);
            }
        }
        Value::Array(items) => {
            for child in items {
                remove_protection(child);
            }
        }
        _ => {}
    }
}

/// Archive old deployed directions without treating unfulfilled evidence as success.
pub(super) fn activity_protection_to_current(
    mut world: Value,
    committed_turn: Option<usize>,
) -> crate::components::error::Result<Value> {
    let inferred = world["drama"]["window_turns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .max()
        .unwrap_or(0)
        .max(world["drama"]["appearances_through"].as_u64().unwrap_or(0));
    let turn = committed_turn.unwrap_or(
        usize::try_from(inferred)
            .map_err(|_| crate::components::error::Error::IncompatiblePlanningState)?,
    );
    if let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) {
        drama.remove("protected_actors");
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
        let mut pending = Vec::new();
        let mut archived = Vec::new();
        for direction in std::mem::take(directions) {
            let status = direction["episode"]["status"]
                .as_str()
                .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
            let expressed = direction["episode"]["evidence"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|e| e["realized"] == true && e["turn"].is_u64());
            if status == "pending" && !expressed {
                pending.push(direction);
            } else {
                let exit = match status {
                    "pending" | "active" | "waiting" | "completed" => "completed",
                    "paused" => "paused",
                    "interrupted" => "interrupted",
                    _ => return Err(crate::components::error::Error::IncompatiblePlanningState),
                };
                archived.push(json!({"direction": direction, "exit": exit, "turn": turn,
                    "reason": "Legacy direction retained as historical bookkeeping; evidence and unmet selections remain unchanged."}));
            }
        }
        *directions = pending;
        drama
            .get_mut("ended")
            .and_then(Value::as_array_mut)
            .ok_or(crate::components::error::Error::IncompatiblePlanningState)?
            .extend(archived);
        let activities = drama
            .get_mut("activities")
            .and_then(Value::as_object_mut)
            .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
        let needs_recheck = activities.get("through").and_then(Value::as_u64) != Some(0)
            || activities
                .get("turns")
                .and_then(Value::as_array)
                .is_some_and(|t| !t.is_empty());
        activities.insert("recheck_required".into(), json!(needs_recheck));
    }
    // Facets occur in live, pending, retired and diagnostic projections. Remove only
    // the explicitly retired protection key, never derive facts from their text.
    remove_protection(&mut world);
    world["version"] = json!(19);
    Ok(world)
}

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
        row.remove("topology_allocation");
    }
    if let Some(episode) = direction.get_mut("episode") {
        remove(episode, "established_interaction");
        for evidence in items(episode.get_mut("evidence")) {
            remove(evidence, "observation");
        }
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

/// Upgrade the supported historical payload without mutating its stored document.
pub(super) fn to_current(
    world: Value,
    committed_turn: Option<usize>,
) -> crate::components::error::Result<Value> {
    let mut world = normalize(world);
    world["version"] = json!(17);
    let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) else {
        return Ok(world);
    };
    let inferred = drama
        .get("window_turns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .max()
        .unwrap_or(0)
        .max(
            drama
                .get("appearances_through")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        );
    let inferred = usize::try_from(inferred)
        .map_err(|_| crate::components::error::Error::IncompatiblePlanningState)?;
    let boundary = committed_turn.unwrap_or(inferred);
    // The runtime has the exact commit boundary; standalone decode can also be used for
    // historical fixtures whose latest evidence boundary is recorded in gameplay state.
    drama.insert("persona_evidence_floor".into(), json!(boundary));
    drama.insert("persona_evidence_watermarks".into(), json!({}));
    for field in ["history", "facet_history", "missed_facets"] {
        drama.remove(field);
    }
    let topology = drama
        .remove("topology")
        .unwrap_or_else(|| json!({"turns":[],"through":0}));
    let mut batches = Vec::new();
    for turn in topology
        .get("turns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let mut activities = Vec::new();
        for structure in turn
            .get("structures")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if !matches!(
                structure.get("kind").and_then(Value::as_str),
                Some("dyadic" | "group")
            ) {
                continue;
            }
            // Untimed legacy records cannot safely create a duration estimate.
            if ["shortest", "longest", "duration_basis"]
                .iter()
                .any(|key| structure.get(key).is_none_or(Value::is_null))
            {
                continue;
            }
            let mut activity = structure.clone();
            if let Some(row) = activity.as_object_mut() {
                for key in [
                    "kind",
                    "initiators",
                    "roles",
                    "edges",
                    "stimulus",
                    "evidence",
                ] {
                    row.remove(key);
                }
                row.insert("continues".into(), Value::Null);
            }
            // Deserialize to reject corrupted supported timing instead of silently losing it.
            let activity: crate::components::planning::drama::activity::Activity =
                serde_json::from_value(activity)?;
            activities.push(serde_json::to_value(activity)?);
        }
        batches.push(json!({"turn":turn["turn"],"activities":activities,"scenes":turn.get("scenes").cloned().unwrap_or_else(||json!([]))}));
    }
    drama.insert(
        "activities".into(),
        json!({"turns":batches,"through":topology.get("through").cloned().unwrap_or(json!(0))}),
    );
    Ok(world)
}

/// Drop retired repetition scheduling at the stored-document boundary.
pub(super) fn remove_metrics(mut world: Value) -> Value {
    if let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) {
        for key in [
            "metrics",
            "window_turns",
            "persona_evidence_floor",
            "persona_evidence_watermarks",
        ] {
            drama.remove(key);
        }
        // Legacy pressure mixes base and repetition contributions; start a fresh cycle.
        drama.insert("pressure".into(), json!(0.0));
        drama.insert("last_trace".into(), Value::Null);
    }
    world["version"] = json!(20);
    world
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::state::PlanningState;

    fn historical() -> Value {
        let mut world = serde_json::to_value(PlanningState::default()).unwrap();
        world["version"] = json!(16);
        let drama = world["drama"].as_object_mut().unwrap();
        drama.remove("activities");
        drama.remove("persona_evidence_floor");
        drama.remove("persona_evidence_watermarks");
        drama.insert(
            "topology".into(),
            json!({"turns":[],"through":0,"adjustments":[]}),
        );
        drama.insert("history".into(), json!([["a"]]));
        drama.insert("facet_history".into(), json!({"a":["f"]}));
        drama.insert("missed_facets".into(), json!({"a":{"f":4}}));
        world
    }

    #[test]
    fn v17_and_v18_archive_deployed_directions_without_fabricating_evidence() {
        for version in [17, 18] {
            let mut old = serde_json::to_value(PlanningState::default()).unwrap();
            old["version"] = json!(version);
            let direction = |id, status| {
                json!({"episode":{"id":id,"selections":[],"created_turn":1,
                "created_at":"2026-10-01T12:00:00Z","status":status,"reason":"source",
                "evidence":[{"actor":"a","facet_id":"f","realized":false,"turn":3}]},"opening":null})
            };
            old["drama"]["directions"] = json!([
                direction("pending", "pending"),
                direction("mixed", "waiting"),
                direction("active", "active")
            ]);
            old["drama"]["protected_actors"] = json!(["a"]);
            old["drama"]["activities"] = json!({"through":3,"turns":[{"turn":3,"activities":[{
                "matter":"an invitation is not proof of execution", "participants":["a","player"],
                "shortest":"few_minutes","longest":"hour","duration_basis":"common_sense","continues":null,
                "since":{"turn":2,"at":"2026-10-01T12:00:00Z","estimate":{"shortest":"few_minutes","longest":"hour"}}
            }],"scenes":[]}]});
            let creative = old["drama"]["creative"].clone();
            let decoded = PlanningState::decode_at(&old.to_string(), Some(4)).unwrap();
            let drama = decoded.drama.as_ref().unwrap();
            assert_eq!(drama.directions.len(), 1);
            assert_eq!(drama.directions[0].core.id, "pending");
            assert_eq!(drama.ended.len(), 2);
            assert!(!drama.ended[0].direction.core.evidence[0].realized);
            assert_eq!(drama.ended[0].direction.core.evidence[0].turn, Some(3));
            assert!(drama.activities.recheck_required);
            assert_eq!(
                drama.activities.turns[0].activities[0]
                    .since
                    .as_ref()
                    .unwrap()
                    .turn,
                Some(2)
            );
            let saved = serde_json::to_value(&decoded).unwrap();
            assert_eq!(saved["drama"]["creative"], creative);
            assert!(saved["drama"].get("protected_actors").is_none());
            assert_eq!(
                saved["drama"]["activities"]["turns"][0]["activities"][0]["since"]["observed_at"],
                Value::Null
            );
            assert_eq!(PlanningState::decode(&saved.to_string()).unwrap(), decoded);
        }
    }
    #[test]
    fn migration_removes_legacy_pressure_and_diagnostics() {
        let mut old = historical();
        old["drama"]["pressure"] = json!(8.5);
        old["drama"]["last_trace"] =
            json!({"turn":9000,"topology_adjustments":["diagnostic only"]});
        let decoded = PlanningState::decode_at(&old.to_string(), Some(20)).unwrap();
        assert_eq!(decoded.version, 20);
        let drama = decoded.drama.as_ref().unwrap();
        assert_eq!(json!(drama.pressure), json!(0.0));
        let saved = serde_json::to_value(&decoded).unwrap();
        for key in ["history", "facet_history", "missed_facets", "topology"] {
            assert!(saved["drama"].get(key).is_none());
        }
        assert!(saved["drama"]["last_trace"].is_null());
        assert_eq!(PlanningState::decode(&saved.to_string()).unwrap(), decoded);
        assert!(serde_json::from_value::<PlanningState>(old).is_err());
    }

    #[test]
    fn live_opening_and_sources_survive_topology_removal() {
        let mut old = historical();
        old["drama"]["main"] = json!({"episode":{"id":"topology-old","selections":[],"created_turn":1,
            "created_at":"2026-10-01T12:00:00Z","status":"active","reason":"cast","established_interaction":"old summary",
            "evidence":[{"actor":"a","facet_id":"f","realized":true,"turn":1,"observation":"old text"}]},
            "topology_allocation":true,"opening":{"beginning":"a asks b","new_details":[],"actors":["a","b"],"selection_actors":["a"],"unresolved":"waiting"}});
        old["drama"].as_object_mut().unwrap().remove("directions");
        let state = PlanningState::decode_at(&old.to_string(), Some(2)).unwrap();
        let direction = &state.drama.as_ref().unwrap().ended[0].direction;
        assert_eq!(direction.core.id, "topology-old");
        assert_eq!(direction.core.evidence[0].turn, Some(1));
        assert_eq!(direction.opening.as_ref().unwrap().beginning, "a asks b");
        let saved = serde_json::to_value(&state).unwrap();
        assert!(saved["drama"].get("main").is_none());
        assert!(
            saved["drama"]["ended"][0]["direction"]
                .get("topology_allocation")
                .is_none()
        );
    }

    #[test]
    fn reliable_activity_timing_projects_without_combination_identity() {
        let mut old = historical();
        old["drama"]["topology"] = json!({"through":3,"adjustments":[],"turns":[{"turn":3,"scenes":[],"structures":[
            {"kind":"dyadic","participants":["a","b"],"initiators":["a"],"matter":"making tea","duration":"few_minutes","duration_basis":"common_sense","since":{"turn":2,"at":"2026-10-01T12:00:00Z","estimate":"few_minutes"}},
            {"kind":"observer_comment","participants":["c"],"initiators":["c"],"matter":"comments","duration":null},
            {"kind":"group","participants":["a","b","c"],"initiators":["a"],"matter":"unknown timing"}
        ]}]});
        let state = PlanningState::decode_at(&old.to_string(), Some(4)).unwrap();
        let activities = &state.drama.as_ref().unwrap().activities;
        assert_eq!(activities.recognized_through_turn, 3);
        assert_eq!(activities.turns[0].activities.len(), 1);
        let activity = &activities.turns[0].activities[0];
        assert!(activity.continues.is_none());
        assert_eq!(activity.since.as_ref().unwrap().turn, Some(2));
        assert_eq!(activity.matter, "making tea");
    }

    #[test]
    fn current_payloads_do_not_receive_legacy_normalization() {
        let mut current = serde_json::to_value(PlanningState::default()).unwrap();
        current["drama"]["history"] = json!([]);
        assert!(PlanningState::decode(&current.to_string()).is_err());
        current["version"] = json!(15);
        assert!(matches!(
            PlanningState::decode(&current.to_string()),
            Err(crate::components::error::Error::IncompatiblePlanningState)
        ));
        let mut old = historical();
        old["drama"]["directions"] = json!("corrupt");
        assert!(PlanningState::decode(&old.to_string()).is_err());
    }
}
