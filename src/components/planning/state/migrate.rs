//! Historical v16/v17/v18/v19/v20 payloads migrate only at the stored-document boundary.
//! Model outputs and live domain transitions must already use the current shape.
use serde_json::{Value, json};

fn resolve_committed_turn(
    drama: Option<&serde_json::Map<String, Value>>,
    committed_turn: Option<usize>,
) -> crate::components::error::Result<usize> {
    let inferred = drama
        .and_then(|drama| drama.get("window_turns"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .max()
        .unwrap_or(0)
        .max(
            drama
                .and_then(|drama| drama.get("appearances_through"))
                .and_then(Value::as_u64)
                .unwrap_or(0),
        );
    let inferred = usize::try_from(inferred)
        .map_err(|_| crate::components::error::Error::IncompatiblePlanningState)?;
    Ok(committed_turn.unwrap_or(inferred))
}

/// Begin relationship scheduling at the loaded commit, without replaying pre-feature history.
pub(super) fn migrate_v17_to_v18(
    mut world: Value,
    committed_turn: Option<usize>,
) -> crate::components::error::Result<Value> {
    let boundary = resolve_committed_turn(world["drama"].as_object(), committed_turn)?;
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
pub(super) fn migrate_v18_to_v19(
    mut world: Value,
    committed_turn: Option<usize>,
) -> crate::components::error::Result<Value> {
    let turn = resolve_committed_turn(world["drama"].as_object(), committed_turn)?;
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

/// Upgrade historical v16 payload to v17 without mutating its stored document.
pub(super) fn migrate_v16_to_v17(
    mut world: Value,
    committed_turn: Option<usize>,
) -> crate::components::error::Result<Value> {
    world["version"] = json!(17);
    let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) else {
        return Ok(world);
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
    let boundary = resolve_committed_turn(Some(&*drama), committed_turn)?;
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
pub(super) fn migrate_v19_to_v20(mut world: Value) -> Value {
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

fn canonical_candidate_id(id: &str) -> Option<&'static str> {
    match id {
        "azuki_coconut:reciprocal_banter:azuki" => Some("azuki_coconut:reciprocal_banter"),
        "azuki_coconut:shared_enjoyment:azuki" => Some("azuki_coconut:shared_enjoyment"),
        "azuki_coconut:shared_enjoyment:coconut" => Some("coconut_azuki:shared_enjoyment"),
        "azuki_coconut:invite_and_accept:azuki" => Some("azuki_coconut:invite_and_accept"),
        "azuki_coconut:invite_and_accept:coconut" => Some("coconut_azuki:invite_and_accept"),
        "azuki_coconut:different_wants:azuki" => Some("azuki_coconut:different_wants"),
        "azuki_coconut:different_wants:coconut" => Some("coconut_azuki:different_wants"),
        "azuki_coconut:friendly_dare:azuki" => Some("azuki_coconut:friendly_dare"),
        "azuki_coconut:friendly_dare:coconut" => Some("coconut_azuki:friendly_dare"),
        "maple_cinnamon:shared_music:maple" => Some("maple_cinnamon:shared_music"),
        "maple_cinnamon:shared_music:cinnamon" => Some("cinnamon_maple:shared_music"),
        "maple_cinnamon:admiring_fondness:maple" => Some("maple_cinnamon:admiring_fondness"),
        "maple_cinnamon:admiring_fondness:cinnamon" => Some("cinnamon_maple:admiring_fondness"),
        "maple_cinnamon:playful_exposure:maple" => Some("maple_cinnamon:playful_exposure"),
        "maple_cinnamon:playful_exposure:cinnamon" => Some("cinnamon_maple:playful_exposure"),
        "maple_cinnamon:different_preferences:maple" => {
            Some("maple_cinnamon:different_preferences")
        }
        "maple_cinnamon:different_preferences:cinnamon" => {
            Some("cinnamon_maple:different_preferences")
        }
        "maple_cinnamon:mutual_company:maple" => Some("maple_cinnamon:mutual_company"),
        "maple_cinnamon:mutual_company:cinnamon" => Some("cinnamon_maple:mutual_company"),
        "maple_cinnamon:weakspot_tease:maple" => Some("maple_cinnamon:weakspot_tease"),
        "maple_cinnamon:weakspot_tease:cinnamon" => Some("cinnamon_maple:weakspot_tease"),
        "maple_cinnamon:concrete_innuendo:maple" => Some("maple_cinnamon:concrete_innuendo"),
        "maple_cinnamon:concrete_innuendo:cinnamon" => Some("cinnamon_maple:concrete_innuendo"),
        "four_facets:s1_playful_domestic" => Some("shigure_kashou:playful_domestic"),
        "four_facets:s1_sincere_living" => Some("shigure_kashou:sincere_living"),
        "four_facets:s2_direct_request" => Some("shigure_kashou:direct_request"),
        "four_facets:s2_playful_pretext" => Some("shigure_kashou:playful_pretext"),
        "four_facets:s2_shared_invitation" => Some("shigure_kashou:shared_invitation"),
        "four_facets:h_proud_show" => Some("chocola_kashou:proud_show"),
        "four_facets:h_useful_help" => Some("chocola_kashou:useful_help"),
        "four_facets:h_reward_closeness" => Some("chocola_kashou:reward_closeness"),
        "four_facets:c_capability_display" => Some("coconut_azuki:capability_display"),
        "four_facets:c_capable_and_cute" => Some("coconut_azuki:capable_and_cute"),
        "next_five:s_tease" => Some("shigure_coconut:tease"),
        "next_five:s_join" => Some("shigure_vanilla:join"),
        "next_five:s_record" => Some("shigure_azuki:record"),
        "next_five:m_taste" => Some("maple_kashou:taste"),
        "next_five:m_invite" => Some("maple_kashou:invite"),
        "next_five:v_choose" => Some("vanilla_kashou:choose"),
        "next_five:v_share" => Some("vanilla_kashou:share"),
        "chocola:share_own_interest" => Some("chocola_vanilla:share_own_interest"),
        "chocola:notice_family_interest" => Some("chocola_vanilla:notice_family_interest"),
        "chocola:curious_engagement" => Some("chocola_vanilla:curious_engagement"),
        _ => None,
    }
}

fn remap_candidate_value(value: Option<&mut Value>) {
    if let Some(slot) = value
        && let Some(mapped) = slot.as_str().and_then(canonical_candidate_id)
    {
        *slot = Value::String(mapped.into());
    }
}

fn migrate_selection_v20_to_v21(selection: &mut Value) {
    if let Some(facet) = selection.get_mut("facet") {
        remove(facet, "profiles");
    }
    if let Some(chosen) = selection.get_mut("characterization") {
        remap_candidate_value(chosen.get_mut("id"));
    }
}

fn migrate_direction_v20_to_v21(direction: &mut Value) -> crate::components::error::Result<()> {
    let row = direction
        .as_object_mut()
        .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
    if row.contains_key("direction") {
        return Err(crate::components::error::Error::IncompatiblePlanningState);
    }
    let mut core = row
        .remove("episode")
        .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
    for selection in items(core.get_mut("selections")) {
        migrate_selection_v20_to_v21(selection);
    }
    row.insert("direction".into(), core);
    Ok(())
}

/// Rename persisted `episode`/`episode_id` keys to `direction`/`direction_id`, strip embedded
/// facet sampling `profiles` from saved selections, and remap legacy characterization IDs.
pub(super) fn migrate_v20_to_v21(mut world: Value) -> crate::components::error::Result<Value> {
    if let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) {
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
        for direction in directions {
            migrate_direction_v20_to_v21(direction)?;
        }
        if let Some(pending) = drama.get_mut("pending_allocation")
            && !pending.is_null()
        {
            let direction = pending
                .as_object_mut()
                .and_then(|row| row.get_mut("direction"))
                .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
            migrate_direction_v20_to_v21(direction)?;
        }
        let ended = drama
            .get_mut("ended")
            .and_then(Value::as_array_mut)
            .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
        for retired in ended {
            let direction = retired
                .as_object_mut()
                .and_then(|row| row.get_mut("direction"))
                .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
            migrate_direction_v20_to_v21(direction)?;
        }
        let replaced = drama
            .get_mut("replaced")
            .and_then(Value::as_array_mut)
            .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
        for item in replaced {
            let row = item
                .as_object_mut()
                .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
            if row.contains_key("direction_id") {
                return Err(crate::components::error::Error::IncompatiblePlanningState);
            }
            let id = row
                .remove("episode_id")
                .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
            row.insert("direction_id".into(), id);
        }
        if let Some(trace) = drama.get_mut("last_trace").and_then(Value::as_object_mut) {
            if let Some(assessment) = trace.get_mut("assessment").and_then(Value::as_object_mut) {
                for review in items(assessment.get_mut("reviews")) {
                    let row = review
                        .as_object_mut()
                        .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
                    if row.contains_key("direction_id") {
                        return Err(crate::components::error::Error::IncompatiblePlanningState);
                    }
                    let id = row
                        .remove("episode_id")
                        .ok_or(crate::components::error::Error::IncompatiblePlanningState)?;
                    row.insert("direction_id".into(), id);
                }
                for candidate in items(assessment.get_mut("characterizations")) {
                    remap_candidate_value(Some(candidate));
                }
            }
            for selection in items(trace.get_mut("realizations")) {
                migrate_selection_v20_to_v21(selection);
            }
            for draw in items(trace.get_mut("characterizations")) {
                remap_candidate_value(draw.get_mut("chosen"));
                for candidate in items(draw.get_mut("candidates")) {
                    remap_candidate_value(Some(candidate));
                }
            }
        }
    }
    if let Some(relationships) = world
        .get_mut("relationships")
        .and_then(Value::as_object_mut)
    {
        if let Some(choice) = relationships.get_mut("choice") {
            remap_candidate_value(choice.get_mut("candidate_id"));
        }
        if let Some(trace) = relationships
            .get_mut("trace")
            .and_then(Value::as_object_mut)
        {
            remap_candidate_value(trace.get_mut("chosen_candidate"));
            for group in items(trace.get_mut("groups")) {
                for id in items(group.get_mut("candidate_ids")) {
                    remap_candidate_value(Some(id));
                }
            }
        }
    }
    world["version"] = json!(21);
    Ok(world)
}

pub(super) fn migrate_v21_to_v22(mut world: Value) -> crate::components::error::Result<Value> {
    use crate::components::error::Error;
    use crate::components::planning::drama::{Direction, Eligibility};
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct LegacyPendingAllocation {
        direction: Direction,
        eligibility: Vec<Eligibility>,
    }
    if let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) {
        let pending = drama.remove("pending_allocation").filter(|v| !v.is_null());
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or(Error::IncompatiblePlanningState)?;
        for direction in directions.iter_mut() {
            direction
                .as_object_mut()
                .ok_or(Error::IncompatiblePlanningState)?
                .insert("opening".into(), Value::Null);
        }
        if let Some(mut pending) = pending {
            if let Some(dir) = pending.get_mut("direction").and_then(Value::as_object_mut) {
                dir.insert("opening".into(), Value::Null);
            }
            let LegacyPendingAllocation {
                mut direction,
                eligibility,
            } = serde_json::from_value(pending)?;
            let _ = eligibility;
            direction.opening = None;
            let actors: std::collections::BTreeSet<_> =
                direction.core.selections.iter().map(|s| &s.actor).collect();
            if direction.core.id.trim().is_empty()
                || actors.is_empty()
                || actors.len() != direction.core.selections.len()
                || actors.iter().any(|a| a.trim().is_empty())
            {
                return Err(Error::IncompatiblePlanningState);
            }
            crate::components::turns::time::timestamp(&direction.core.created_at)?;
            let mut occupied = std::collections::BTreeSet::new();
            for existing in directions.iter() {
                let existing: Direction = serde_json::from_value(existing.clone())?;
                occupied.extend(existing.core.selections.iter().map(|s| s.actor.clone()));
                occupied.extend(
                    existing
                        .core
                        .selections
                        .iter()
                        .filter(|s| !s.realization.player_dependent())
                        .filter_map(|s| s.required_counterpart().map(str::to_owned)),
                );
                if existing.core.id == direction.core.id {
                    return Err(Error::IncompatiblePlanningState);
                }
            }
            if direction.core.selections.iter().any(|s| {
                occupied.contains(&s.actor)
                    || (!s.realization.player_dependent()
                        && s.required_counterpart()
                            .is_some_and(|a| occupied.contains(a)))
            }) {
                return Err(Error::IncompatiblePlanningState);
            }
            directions.push(serde_json::to_value(direction)?);
        }
    }
    world["version"] = json!(22);
    Ok(world)
}

pub(super) fn migrate_v22_to_v23(mut world: Value) -> crate::components::error::Result<Value> {
    use crate::components::error::Error;
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(Error::IncompatiblePlanningState)?;
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or(Error::IncompatiblePlanningState)?;
        for direction in directions.iter_mut() {
            direction
                .as_object_mut()
                .ok_or(Error::IncompatiblePlanningState)?
                .insert("opening".into(), Value::Null);
        }
        let ended = drama
            .get_mut("ended")
            .and_then(Value::as_array_mut)
            .ok_or(Error::IncompatiblePlanningState)?;
        for entry in ended.iter_mut() {
            let direction = entry
                .as_object_mut()
                .and_then(|o| o.get_mut("direction"))
                .and_then(Value::as_object_mut)
                .ok_or(Error::IncompatiblePlanningState)?;
            direction.insert("opening".into(), Value::Null);
        }
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or(Error::IncompatiblePlanningState)?;
        let rejections = creative
            .get_mut("proposal_rejections")
            .and_then(Value::as_array_mut)
            .ok_or(Error::IncompatiblePlanningState)?;
        for item in rejections.iter() {
            let kind = item
                .as_object()
                .and_then(|o| o.get("original"))
                .and_then(Value::as_object)
                .and_then(|o| o.get("kind"))
                .and_then(Value::as_str)
                .ok_or(Error::IncompatiblePlanningState)?;
            if !matches!(kind, "opening" | "setup" | "payoff") {
                return Err(Error::IncompatiblePlanningState);
            }
        }
        rejections.retain(|item| item["original"]["kind"] != "opening");
    }
    world["version"] = json!(23);
    Ok(world)
}

pub(super) fn migrate_v23_to_v24(mut world: Value) -> crate::components::error::Result<Value> {
    use crate::components::error::Error;
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(Error::IncompatiblePlanningState)?;
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or(Error::IncompatiblePlanningState)?;
        for direction in directions.iter_mut() {
            if let Some(opening) = direction
                .as_object_mut()
                .ok_or(Error::IncompatiblePlanningState)?
                .get_mut("opening")
                .and_then(Value::as_object_mut)
            {
                opening.insert("gag_premise".into(), Value::Null);
            }
        }
        let ended = drama
            .get_mut("ended")
            .and_then(Value::as_array_mut)
            .ok_or(Error::IncompatiblePlanningState)?;
        for entry in ended.iter_mut() {
            if let Some(opening) = entry
                .as_object_mut()
                .and_then(|o| o.get_mut("direction"))
                .and_then(Value::as_object_mut)
                .and_then(|o| o.get_mut("opening"))
                .and_then(Value::as_object_mut)
            {
                opening.insert("gag_premise".into(), Value::Null);
            }
        }
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or(Error::IncompatiblePlanningState)?;
        if let Some(rejections) = creative
            .get_mut("proposal_rejections")
            .and_then(Value::as_array_mut)
        {
            for item in rejections.iter_mut() {
                if item["original"]["kind"] == "opening"
                    && let Some(content) = item["original"]["content"].as_object_mut()
                {
                    content.insert("gag_premise".into(), Value::Null);
                }
            }
        }
        creative.insert("reactive_cooldown_remaining".into(), json!(0));
        creative.insert("selected_comedy_beat".into(), Value::Null);
        creative.insert("pending_reactive_review".into(), json!(false));
        creative.insert("running_gag".into(), Value::Null);
        creative.insert("ended_running_gags".into(), json!([]));
    }
    world["version"] = json!(24);
    Ok(world)
}

pub(super) fn migrate_v24_to_v25(mut world: Value) -> crate::components::error::Result<Value> {
    use crate::components::error::Error;
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(Error::IncompatiblePlanningState)?;
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or(Error::IncompatiblePlanningState)?;
        creative.insert("environment_pressure".into(), json!(0.0));
        creative.insert("environment_cooldown_remaining".into(), json!(0));
        creative.insert("selected_environment".into(), Value::Null);
        creative.insert("pending_environment_review".into(), Value::Null);
        creative.insert("recent_realized_environments".into(), json!([]));
    }
    world["version"] = json!(25);
    Ok(world)
}

fn migrate_v25_comedy_opening(
    opening: &mut Value,
    forced_mode: Option<&str>,
) -> crate::components::error::Result<()> {
    use crate::components::error::Error;
    let obj = opening
        .as_object_mut()
        .ok_or(Error::IncompatiblePlanningState)?;
    let sample_line = obj
        .remove("sample_line")
        .ok_or(Error::IncompatiblePlanningState)?;
    if !sample_line.is_string() {
        return Err(Error::IncompatiblePlanningState);
    }
    obj.insert("key_line".into(), sample_line);
    let mode = match forced_mode {
        Some(mode) => mode,
        None => match obj.get("gag_premise") {
            Some(Value::String(_)) => "volley",
            Some(Value::Null) | None => "closing",
            _ => return Err(Error::IncompatiblePlanningState),
        },
    };
    obj.insert("mode".into(), json!(mode));
    Ok(())
}

pub(super) fn migrate_v25_to_v26(mut world: Value) -> crate::components::error::Result<Value> {
    use crate::components::error::Error;
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(Error::IncompatiblePlanningState)?;
        if let Some(directions) = drama.get_mut("directions") {
            let directions = directions
                .as_array_mut()
                .ok_or(Error::IncompatiblePlanningState)?;
            for direction in directions {
                let row = direction
                    .as_object_mut()
                    .ok_or(Error::IncompatiblePlanningState)?;
                if let Some(opening) = row.get_mut("opening")
                    && !opening.is_null()
                {
                    migrate_v25_comedy_opening(opening, None)?;
                }
            }
        }
        if let Some(ended) = drama.get_mut("ended") {
            let ended = ended
                .as_array_mut()
                .ok_or(Error::IncompatiblePlanningState)?;
            for retired in ended {
                let row = retired
                    .as_object_mut()
                    .ok_or(Error::IncompatiblePlanningState)?;
                if let Some(direction) = row.get_mut("direction")
                    && !direction.is_null()
                {
                    let dir = direction
                        .as_object_mut()
                        .ok_or(Error::IncompatiblePlanningState)?;
                    if let Some(opening) = dir.get_mut("opening")
                        && !opening.is_null()
                    {
                        migrate_v25_comedy_opening(opening, None)?;
                    }
                }
            }
        }
        if let Some(creative) = drama.get_mut("creative")
            && !creative.is_null()
        {
            let creative = creative
                .as_object_mut()
                .ok_or(Error::IncompatiblePlanningState)?;
            if let Some(cooldown) = creative.remove("reactive_cooldown_remaining")
                && cooldown.as_u64().is_none()
            {
                return Err(Error::IncompatiblePlanningState);
            }
            if let Some(beat) = creative.get_mut("selected_comedy_beat")
                && !beat.is_null()
            {
                let beat = beat
                    .as_object_mut()
                    .ok_or(Error::IncompatiblePlanningState)?;
                let closing_beat = beat
                    .remove("closing_beat")
                    .and_then(|v| v.as_bool())
                    .ok_or(Error::IncompatiblePlanningState)?;
                let opening = beat
                    .get_mut("opening")
                    .ok_or(Error::IncompatiblePlanningState)?;
                migrate_v25_comedy_opening(
                    opening,
                    Some(if closing_beat { "closing" } else { "volley" }),
                )?;
            }
            if let Some(rejections) = creative.get_mut("proposal_rejections") {
                let rejections = rejections
                    .as_array_mut()
                    .ok_or(Error::IncompatiblePlanningState)?;
                for record in rejections {
                    let row = record
                        .as_object_mut()
                        .ok_or(Error::IncompatiblePlanningState)?;
                    if let Some(original) = row.get_mut("original")
                        && !original.is_null()
                    {
                        let orig = original
                            .as_object_mut()
                            .ok_or(Error::IncompatiblePlanningState)?;
                        let is_comedy = matches!(
                            orig.get("kind").and_then(Value::as_str),
                            Some("opening" | "reactive_comedy" | "comedy_escalation")
                        );
                        if is_comedy {
                            let content = orig
                                .get_mut("content")
                                .ok_or(Error::IncompatiblePlanningState)?;
                            migrate_v25_comedy_opening(content, None)?;
                        }
                    }
                }
            }
        }
    }
    world["version"] = json!(26);
    Ok(world)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::planning::state::PlanningState;

    #[test]
    fn v21_removes_live_openings_but_preserves_facts_and_archives() {
        let old = json!({
            "version": 21,
            "drama": {
                "pending_allocation": null,
                "directions": [{"direction": {"id":"d", "evidence":[{"turn":4}]},
                    "opening": {"beginning":"old ordinary opening"}}],
                "ended": [{"opening":"historical evidence"}],
                "creative": {"events":[{"id":"real-event"}]}
            }
        });
        let next = migrate_v21_to_v22(old.clone()).unwrap();
        assert_eq!(next["version"], 22);
        assert!(next["drama"].get("pending_allocation").is_none());
        assert!(next["drama"]["directions"][0]["opening"].is_null());
        assert_eq!(
            next["drama"]["directions"][0]["direction"],
            old["drama"]["directions"][0]["direction"]
        );
        assert_eq!(next["drama"]["ended"], old["drama"]["ended"]);
        assert_eq!(next["drama"]["creative"], old["drama"]["creative"]);
        let mut malformed = old;
        malformed["drama"]["directions"] = json!([42]);
        assert!(migrate_v21_to_v22(malformed).is_err());
    }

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
        assert_eq!(decoded.version, PlanningState::VERSION);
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
        assert!(direction.opening.is_none());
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
        assert_eq!(activity.since().unwrap().turn, Some(2));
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

    fn sample_v20_selection() -> Value {
        json!({
            "actor": "巧克力",
            "facet": {
                "id": "chocola_3",
                "characters": ["巧克力"],
                "description": "展示做好的成果",
                "impact": "single_or_multi_beat",
                "profiles": [{
                    "scale": "single_beat",
                    "scale_weight": 1,
                    "relation_weight": 1,
                    "required": true,
                    "relation": "interaction",
                    "target": "player"
                }]
            },
            "realization": {
                "scale": "single_beat",
                "required": true,
                "relation": "interaction",
                "counterpart": "嘉祥",
                "player_dependent": true
            },
            "characterization": {
                "id": "four_facets:h_proud_show",
                "characterization": "展示刚完成的成果"
            }
        })
    }

    fn sample_v20_world() -> Value {
        let mut old = serde_json::to_value(PlanningState::default()).unwrap();
        old["version"] = json!(20);
        let v20_selection = sample_v20_selection();
        let v20_direction = json!({
            "episode": {
                "id": "d1",
                "selections": [v20_selection.clone()],
                "created_turn": 2,
                "created_at": "2026-10-01T12:00:00Z",
                "status": "pending",
                "evidence": [],
                "reason": "test"
            },
            "opening": null
        });
        old["drama"]["directions"] = json!([v20_direction.clone()]);
        old["drama"]["pending_allocation"] = Value::Null;
        old["drama"]["ended"] = json!([{
            "direction": v20_direction,
            "exit": "completed",
            "turn": 2,
            "reason": "done"
        }]);
        old["drama"]["replaced"] = json!([{
            "actor": "巧克力",
            "episode_id": "d0",
            "role": "holder",
            "by": "d1"
        }]);
        old["drama"]["last_trace"] = json!({
            "turn": 2,
            "assessment": {
                "reviews": [{
                    "episode_id": "d0",
                    "status": "completed",
                    "evidence": [{"actor": "巧克力", "facet_id": "chocola_3", "realized": true, "turn": 2}]
                }],
                "characterizations": ["four_facets:h_proud_show", "next_five:v_share"]
            },
            "realizations": [v20_selection],
            "characterizations": [{
                "actor": "巧克力",
                "facet_id": "chocola_3",
                "counterpart": "嘉祥",
                "candidates": ["four_facets:h_proud_show", "four_facets:h_useful_help"],
                "chosen": "four_facets:h_proud_show"
            }]
        });
        old["relationships"]["choice"] = json!({
            "turn": 2,
            "group_id": "chocola_vanilla_sharing",
            "actor": "巧克力",
            "counterpart": "香草",
            "candidate_id": "chocola:notice_family_interest",
            "characterization": "叫香草来看"
        });
        old["relationships"]["trace"] = json!({
            "turn": 2,
            "groups": [{
                "group_id": "coconut_azuki_company",
                "candidate_ids": ["azuki_coconut:shared_enjoyment:coconut", "four_facets:c_capability_display"],
                "missed_before": 1,
                "missed_after": 2,
                "probability": 0.4
            }],
            "selected_group": "chocola_vanilla_sharing",
            "group_roll": 0,
            "trigger_roll": 0.1,
            "candidate_roll": 0,
            "chosen_candidate": "chocola:notice_family_interest"
        });
        old
    }

    #[test]
    fn v21_installs_pending_without_hook_and_rejects_conflicting_or_empty_allocations() {
        let mut old = migrate_v20_to_v21(sample_v20_world()).unwrap();
        let pending = old["drama"]["directions"][0].clone();
        old["drama"]["pending_allocation"] = json!({"direction": pending, "eligibility": []});
        // Same ID and actor as the installed direction is not silently dropped.
        assert!(PlanningState::decode(&old.to_string()).is_err());
        old["drama"]["pending_allocation"]["direction"]["direction"]["id"] = json!("pending");
        assert!(PlanningState::decode(&old.to_string()).is_err());
        old["drama"]["directions"] = json!([]);
        let migrated = PlanningState::decode(&old.to_string()).unwrap();
        let drama = migrated.drama.unwrap();
        assert_eq!(drama.directions.len(), 1);
        assert_eq!(drama.directions[0].core.id, "pending");
        assert!(drama.directions[0].opening.is_none());
        assert_eq!(drama.directions[0].core.selections.len(), 1);
        assert_eq!(
            serde_json::to_value(drama.creative).unwrap(),
            old["drama"]["creative"]
        );
        old["drama"]["pending_allocation"]["direction"]["direction"]["selections"] = json!([]);
        assert!(PlanningState::decode(&old.to_string()).is_err());
    }

    #[test]
    fn v20_migrates_direction_keys_strips_facet_profiles_and_remaps_candidate_ids() {
        let old = sample_v20_world();
        let state = PlanningState::decode(&old.to_string()).unwrap();
        assert_eq!(state.version, PlanningState::VERSION);
        let drama = state.drama.as_ref().unwrap();
        assert_eq!(
            drama.directions[0].core.selections[0]
                .characterization
                .as_ref()
                .unwrap()
                .id,
            "chocola_kashou:proud_show"
        );
        assert_eq!(drama.replaced[0].direction_id, "d0");
        assert_eq!(
            state.relationships.choice.as_ref().unwrap().candidate_id,
            "chocola_vanilla:notice_family_interest"
        );
        assert_eq!(
            state
                .relationships
                .trace
                .as_ref()
                .unwrap()
                .chosen_candidate
                .as_deref(),
            Some("chocola_vanilla:notice_family_interest")
        );
        assert_eq!(
            state.relationships.trace.as_ref().unwrap().groups[0].candidate_ids,
            vec![
                "coconut_azuki:shared_enjoyment",
                "coconut_azuki:capability_display"
            ]
        );
        let saved = serde_json::to_value(&state).unwrap();
        assert!(saved["drama"]["directions"][0].get("episode").is_none());
        assert_eq!(saved["drama"]["directions"][0]["direction"]["id"], "d1");
        assert!(
            saved["drama"]["directions"][0]["direction"]["selections"][0]["facet"]
                .get("profiles")
                .is_none()
        );
        assert!(
            saved["drama"]["last_trace"]["realizations"][0]["facet"]
                .get("profiles")
                .is_none()
        );
        assert_eq!(
            saved["drama"]["last_trace"]["characterizations"][0]["chosen"],
            "chocola_kashou:proud_show"
        );
        assert!(
            saved["drama"]["last_trace"]["assessment"]["reviews"][0]
                .get("episode_id")
                .is_none()
        );
        assert_eq!(
            saved["drama"]["last_trace"]["assessment"]["reviews"][0]["direction_id"],
            "d0"
        );
        assert_eq!(
            saved["drama"]["last_trace"]["assessment"]["characterizations"],
            json!(["chocola_kashou:proud_show", "vanilla_kashou:share"])
        );
        // Conflicting direction_id inside a v20 trace review must be rejected.
        let mut conflicting_trace = old.clone();
        conflicting_trace["drama"]["last_trace"]["assessment"]["reviews"][0]["direction_id"] =
            json!("d1");
        assert!(PlanningState::decode(&conflicting_trace.to_string()).is_err());
        // Current v21 documents must reject legacy v20 keys directly.
        let mut legacy_marked_v21 = old;
        legacy_marked_v21["version"] = json!(21);
        assert!(PlanningState::decode(&legacy_marked_v21.to_string()).is_err());
    }

    fn v22_legacy_opening_fixture() -> Value {
        let mut old = serde_json::to_value(PlanningState::default()).unwrap();
        old["version"] = json!(22);
        let live_core = json!({
            "id": "live-1",
            "selections": [],
            "created_turn": 2,
            "created_at": "2026-10-01T12:00:00Z",
            "status": "pending",
            "evidence": [{"actor": "a", "facet_id": "f0", "realized": false, "turn": null}],
            "reason": "cast"
        });
        let ended_core = json!({
            "id": "ended-1",
            "selections": [],
            "created_turn": 1,
            "created_at": "2026-10-01T11:00:00Z",
            "status": "completed",
            "evidence": [{"actor": "b", "facet_id": "f1", "realized": true, "turn": 1}],
            "reason": "done"
        });
        let legacy_opening = json!({
            "beginning": "legacy half opening",
            "new_details": [],
            "actors": ["a"],
            "selection_actors": ["a"],
            "unresolved": "wait"
        });
        old["drama"]["directions"] = json!([{"direction": live_core, "opening": legacy_opening}]);
        old["drama"]["ended"] = json!([{
            "direction": {"direction": ended_core, "opening": legacy_opening},
            "exit": "completed",
            "turn": 2,
            "reason": "done"
        }]);
        old["drama"]["creative"]["events"] = json!([{
            "id": "ev-1",
            "source_direction": "ended-1",
            "actors": ["b"],
            "cause": "c",
            "matter": "m",
            "changes": [],
            "unresolved": [],
            "player_dependency": null,
            "status": "active",
            "evidence": [{"turn": 1}]
        }]);
        old["drama"]["creative"]["proposal_rejections"] = json!([
            {
                "turn": 2,
                "sources": ["audit"],
                "rejection": {
                    "proposal_ref": "opening:live-1:turn-2",
                    "scope": "current_proposal",
                    "faulty_premise": "bad opening",
                    "basis": "fact",
                    "future_impact": null
                },
                "original": {
                    "reference": "opening:live-1:turn-2",
                    "kind": "opening",
                    "owner_id": "live-1",
                    "content": legacy_opening
                }
            },
            {
                "turn": 2,
                "sources": ["verification"],
                "rejection": {
                    "proposal_ref": "setup:h1:turn-2",
                    "scope": "current_proposal",
                    "faulty_premise": "bad setup",
                    "basis": "fact",
                    "future_impact": null
                },
                "original": {
                    "reference": "setup:h1:turn-2",
                    "kind": "setup",
                    "owner_id": "h1",
                    "content": {
                        "detail": "d",
                        "existing_evidence": null,
                        "future_direction": "f",
                        "earliest_time": null,
                        "required_conditions": [],
                        "invalidating_conditions": []
                    }
                }
            }
        ]);
        old
    }

    #[test]
    fn v22_to_v23_clears_legacy_openings_and_opening_rejections_only() {
        let old = v22_legacy_opening_fixture();
        let decoded = PlanningState::decode(&old.to_string()).unwrap();
        assert_eq!(decoded.version, PlanningState::VERSION);
        let drama = decoded.drama.as_ref().unwrap();
        assert!(drama.directions[0].opening.is_none());
        assert_eq!(drama.directions[0].core.id, "live-1");
        assert!(drama.ended[0].direction.opening.is_none());
        assert_eq!(drama.ended[0].direction.core.id, "ended-1");
        assert_eq!(drama.creative.events.len(), 1);
        assert_eq!(drama.creative.proposal_rejections.len(), 1);
        assert_eq!(
            drama.creative.proposal_rejections[0].original.reference,
            "setup:h1:turn-2"
        );

        let mut malformed = old.clone();
        malformed["drama"]["ended"] = json!([{"direction": "not-an-object"}]);
        assert!(PlanningState::decode(&malformed.to_string()).is_err());

        let mut bad_rejection = old;
        bad_rejection["drama"]["creative"]["proposal_rejections"] =
            json!([{"original": {"kind": "unknown"}}]);
        assert!(PlanningState::decode(&bad_rejection.to_string()).is_err());
    }

    #[test]
    fn v23_to_v24_migrates_creative_state_and_rejects_invalid_v24() {
        let mut v23 = v22_legacy_opening_fixture();
        v23["version"] = json!(23);
        v23["drama"]["directions"][0]["opening"] = json!({
            "setup": "begin",
            "comic_mechanism": "mech",
            "foil_or_ally": "foil",
            "sample_line": "line",
            "new_details": [],
            "actors": ["a"],
            "selection_actors": ["a"],
            "unresolved": "next"
        });
        v23["drama"]["ended"] = json!([]);
        v23["drama"]["creative"]["proposal_rejections"] = json!([]);

        let decoded = PlanningState::decode(&v23.to_string()).unwrap();
        assert_eq!(decoded.version, PlanningState::VERSION);
        let drama = decoded.drama.as_ref().unwrap();
        assert!(drama.creative.selected_comedy_beat.is_none());
        assert!(!drama.creative.pending_reactive_review);
        assert!(drama.creative.running_gag.is_none());
        assert!(drama.creative.ended_running_gags.is_empty());
        assert_eq!(
            drama.directions[0].pending_opening().unwrap().gag_premise,
            None
        );

        let mut invalid_v24 = serde_json::to_value(&decoded).unwrap();
        invalid_v24["drama"]["creative"]["running_gag"] = json!({
            "id": "g1",
            "origin": "reactive_comedy",
            "premise": "p",
            "actors": [],
            "current_beat": 0,
            "prior_beats": [],
            "pending_beat_review": false,
            "pending_resolution": false,
            "status": "active",
            "end_reason": null,
            "source_turn": 1
        });
        assert!(PlanningState::decode(&invalid_v24.to_string()).is_err());
    }

    #[test]
    fn v24_to_v25_migrates_environment_state_and_rejects_invalid_v25() {
        let mut v23 = v22_legacy_opening_fixture();
        v23["version"] = json!(23);
        v23["drama"]["directions"][0]["opening"] = Value::Null;
        v23["drama"]["ended"] = json!([]);
        v23["drama"]["creative"]["proposal_rejections"] = json!([]);
        let v24 = migrate_v23_to_v24(v23).unwrap();
        assert_eq!(v24["version"], 24);

        let decoded = PlanningState::decode(&v24.to_string()).unwrap();
        assert_eq!(decoded.version, PlanningState::VERSION);
        let drama = decoded.drama.as_ref().unwrap();
        assert!((drama.creative.environment_pressure - 0.0).abs() < f64::EPSILON);
        assert_eq!(drama.creative.environment_cooldown_remaining, 0);
        assert!(drama.creative.selected_environment.is_none());
        assert!(drama.creative.pending_environment_review.is_none());
        assert!(drama.creative.recent_realized_environments.is_empty());

        let mut invalid_v25 = serde_json::to_value(&decoded).unwrap();
        invalid_v25["drama"]["creative"]["environment_pressure"] = json!(-1.0);
        assert!(PlanningState::decode(&invalid_v25.to_string()).is_err());
    }

    #[test]
    fn v25_to_v26_migrates_dual_mode_comedy_openings_beats_and_rejections() {
        use crate::components::planning::drama::events::ComedyBeatMode;
        use crate::components::planning::proposals::ProposalContent;

        let mut v25 = serde_json::to_value(PlanningState::default()).unwrap();
        v25["version"] = json!(25);
        let legacy_opening = |line: &str, premise: Value| {
            json!({
                "setup": "起手",
                "comic_mechanism": "一本正经",
                "foil_or_ally": "香草吐槽",
                "sample_line": line,
                "new_details": [],
                "actors": ["巧克力", "香草"],
                "selection_actors": ["巧克力"],
                "unresolved": "香草接招",
                "gag_premise": premise
            })
        };
        let mut legacy_beat_opening = legacy_opening("香草：历史前缀台词", Value::Null);
        legacy_beat_opening["selection_actors"] = json!([]);
        let drama = v25["drama"].as_object_mut().unwrap();
        drama.insert(
            "directions".into(),
            json!([{
                "direction": {
                    "id": "d1",
                    "selections": [],
                    "created_turn": 1,
                    "created_at": "2026-01-01T00:00:00Z",
                    "status": "pending",
                    "evidence": [],
                    "reason": "r"
                },
                "opening": legacy_opening("单发收束句", Value::Null)
            }]),
        );
        drama.insert(
            "ended".into(),
            json!([{
                "direction": {
                    "direction": {
                        "id": "d0",
                        "selections": [],
                        "created_turn": 0,
                        "created_at": "2026-01-01T00:00:00Z",
                        "status": "completed",
                        "evidence": [],
                        "reason": "r"
                    },
                    "opening": legacy_opening("连续梗起手", json!("传球前提"))
                },
                "exit": "completed",
                "turn": 1,
                "reason": "done"
            }]),
        );
        let creative = drama["creative"].as_object_mut().unwrap();
        creative.insert("reactive_cooldown_remaining".into(), json!(2));
        creative.insert(
            "selected_comedy_beat".into(),
            json!({
                "id": "reactive-turn-5",
                "kind": "reactive",
                "closing_beat": false,
                "opening": legacy_beat_opening
            }),
        );
        let mut esc_rejection_opening = legacy_opening("加码台词", Value::Null);
        esc_rejection_opening["selection_actors"] = json!([]);
        creative.insert(
            "proposal_rejections".into(),
            json!([{
                "turn": 4,
                "sources": ["audit"],
                "rejection": {
                    "proposal_ref": "escalation:g1:turn-4",
                    "scope": "current_proposal",
                    "faulty_premise": "bad",
                    "basis": "obs",
                    "future_impact": null
                },
                "original": {
                    "reference": "escalation:g1:turn-4",
                    "kind": "comedy_escalation",
                    "owner_id": "g1",
                    "content": esc_rejection_opening
                }
            }]),
        );

        let decoded = PlanningState::decode(&v25.to_string()).unwrap();
        assert_eq!(decoded.version, PlanningState::VERSION);
        let drama = decoded.drama.as_ref().unwrap();
        let dir_opening = drama.directions[0].opening.as_ref().unwrap();
        assert_eq!(dir_opening.mode, ComedyBeatMode::Closing);
        assert_eq!(dir_opening.key_line, "单发收束句");
        let ended_opening = drama.ended[0].direction.opening.as_ref().unwrap();
        assert_eq!(ended_opening.mode, ComedyBeatMode::Volley);
        let beat = drama.creative.selected_comedy_beat.as_ref().unwrap();
        assert_eq!(beat.opening.mode, ComedyBeatMode::Volley);
        assert!(!beat.is_closing());
        assert_eq!(beat.opening.key_line, "香草：历史前缀台词");
        match &drama.creative.proposal_rejections[0].original.content {
            ProposalContent::ComedyEscalation { opening, .. } => {
                assert_eq!(opening.mode, ComedyBeatMode::Closing);
                assert_eq!(opening.key_line, "加码台词");
            }
            other => panic!("unexpected rejection content: {other:?}"),
        }

        // Fake v26 carrying legacy fields must be rejected.
        let mut fake_v26 = serde_json::to_value(&decoded).unwrap();
        fake_v26["drama"]["creative"]["reactive_cooldown_remaining"] = json!(1);
        assert!(PlanningState::decode(&fake_v26.to_string()).is_err());

        // Malformed v25 missing closing_beat must be rejected.
        let mut malformed_v25 = v25;
        malformed_v25["drama"]["creative"]["selected_comedy_beat"]
            .as_object_mut()
            .unwrap()
            .remove("closing_beat");
        assert!(PlanningState::decode(&malformed_v25.to_string()).is_err());
    }
}
