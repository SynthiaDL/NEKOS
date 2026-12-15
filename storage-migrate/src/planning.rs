//! Offline historical Planning projections. No runtime or model dependencies.
//! Current business semantics remain owned and validated by the Planning component.
use serde_json::{Value, json};

pub(super) const CURRENT_VERSION: u32 = 42;
pub(super) const SUPPORTED: std::ops::RangeInclusive<u32> = 16..=CURRENT_VERSION;

fn resolve_committed_turn(
    drama: Option<&serde_json::Map<String, Value>>,
    committed_turn: Option<usize>,
) -> anyhow::Result<usize> {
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
        .map_err(|_| anyhow::anyhow!("invalid historical Planning state"))?;
    Ok(committed_turn.unwrap_or(inferred))
}

/// Begin relationship scheduling at the loaded commit, without replaying pre-feature history.
pub(super) fn migrate_v17_to_v18(
    mut world: Value,
    committed_turn: Option<usize>,
) -> anyhow::Result<Value> {
    let boundary = resolve_committed_turn(world["drama"].as_object(), committed_turn)?;
    world["relationships"] = json!({"through":boundary,"last_advanced_turn":boundary,"groups":{},"choice":null,"trace":null});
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
) -> anyhow::Result<Value> {
    let turn = resolve_committed_turn(world["drama"].as_object(), committed_turn)?;
    if let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) {
        drama.remove("protected_actors");
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        let mut pending = Vec::new();
        let mut archived = Vec::new();
        for direction in std::mem::take(directions) {
            let status = direction["episode"]["status"]
                .as_str()
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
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
                    _ => return Err(anyhow::anyhow!("invalid historical Planning state")),
                };
                archived.push(json!({"direction": direction, "exit": exit, "turn": turn,
                    "reason": "Legacy direction retained as historical bookkeeping; evidence and unmet selections remain unchanged."}));
            }
        }
        *directions = pending;
        drama
            .get_mut("ended")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?
            .extend(archived);
        let activities = drama
            .get_mut("activities")
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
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
) -> anyhow::Result<Value> {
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
            validate_activity(&activity)?;
            activities.push(activity);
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

fn migrate_direction_v20_to_v21(direction: &mut Value) -> anyhow::Result<()> {
    let row = direction
        .as_object_mut()
        .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
    if row.contains_key("direction") {
        return Err(anyhow::anyhow!("invalid historical Planning state"));
    }
    let mut core = row
        .remove("episode")
        .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
    for selection in items(core.get_mut("selections")) {
        migrate_selection_v20_to_v21(selection);
    }
    row.insert("direction".into(), core);
    Ok(())
}

/// Rename persisted `episode`/`episode_id` keys to `direction`/`direction_id`, strip embedded
/// facet sampling `profiles` from saved selections, and remap legacy characterization IDs.
pub(super) fn migrate_v20_to_v21(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) {
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        for direction in directions {
            migrate_direction_v20_to_v21(direction)?;
        }
        if let Some(pending) = drama.get_mut("pending_allocation")
            && !pending.is_null()
        {
            let direction = pending
                .as_object_mut()
                .and_then(|row| row.get_mut("direction"))
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
            migrate_direction_v20_to_v21(direction)?;
        }
        let ended = drama
            .get_mut("ended")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        for retired in ended {
            let direction = retired
                .as_object_mut()
                .and_then(|row| row.get_mut("direction"))
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
            migrate_direction_v20_to_v21(direction)?;
        }
        let replaced = drama
            .get_mut("replaced")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        for item in replaced {
            let row = item
                .as_object_mut()
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
            if row.contains_key("direction_id") {
                return Err(anyhow::anyhow!("invalid historical Planning state"));
            }
            let id = row
                .remove("episode_id")
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
            row.insert("direction_id".into(), id);
        }
        if let Some(trace) = drama.get_mut("last_trace").and_then(Value::as_object_mut) {
            if let Some(assessment) = trace.get_mut("assessment").and_then(Value::as_object_mut) {
                for review in items(assessment.get_mut("reviews")) {
                    let row = review
                        .as_object_mut()
                        .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
                    if row.contains_key("direction_id") {
                        return Err(anyhow::anyhow!("invalid historical Planning state"));
                    }
                    let id = row
                        .remove("episode_id")
                        .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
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

pub(super) fn migrate_v21_to_v22(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) {
        let pending = drama.remove("pending_allocation").filter(|v| !v.is_null());
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| anyhow::anyhow!("invalid directions"))?;
        for direction in directions.iter_mut() {
            direction
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("invalid direction"))?
                .insert("opening".into(), Value::Null);
        }
        if let Some(pending) = pending {
            let row = pending
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("invalid pending allocation"))?;
            anyhow::ensure!(
                row.len() == 2
                    && row.contains_key("direction")
                    && row.get("eligibility").is_some_and(Value::is_array),
                "invalid pending allocation fields"
            );
            for eligibility in pending["eligibility"].as_array().unwrap() {
                validate_eligibility(eligibility)?;
            }
            let mut direction = pending["direction"].clone();
            direction
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("invalid pending direction"))?
                .insert("opening".into(), Value::Null);
            validate_direction(&direction)?;
            let core = &direction["direction"];
            let id = core["id"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("invalid direction id"))?;
            let selections = core["selections"]
                .as_array()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("invalid selections"))?;
            let mut actors = std::collections::BTreeSet::new();
            for s in selections {
                let actor = s["actor"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| anyhow::anyhow!("invalid actor"))?;
                anyhow::ensure!(actors.insert(actor), "duplicate actor");
            }
            let created = core["created_at"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("missing created_at"))?;
            time::OffsetDateTime::parse(created, &time::format_description::well_known::Rfc3339)?;
            let mut occupied = std::collections::BTreeSet::new();
            for existing in directions.iter() {
                validate_direction(existing)?;
                anyhow::ensure!(existing["direction"]["id"] != id, "duplicate direction id");
                for s in existing["direction"]["selections"]
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("invalid selections"))?
                {
                    occupied.insert(
                        s["actor"]
                            .as_str()
                            .ok_or_else(|| anyhow::anyhow!("invalid actor"))?,
                    );
                    if s["realization"]["required"] == true
                        && s["realization"]["player_dependent"] != true
                    {
                        occupied.insert(
                            s["realization"]["counterpart"]
                                .as_str()
                                .ok_or_else(|| anyhow::anyhow!("invalid counterpart"))?,
                        );
                    }
                }
            }
            for s in selections {
                anyhow::ensure!(
                    !occupied.contains(s["actor"].as_str().unwrap()),
                    "occupied actor"
                );
                if s["realization"]["required"] == true
                    && s["realization"]["player_dependent"] != true
                {
                    let counterpart = s["realization"]["counterpart"]
                        .as_str()
                        .ok_or_else(|| anyhow::anyhow!("invalid counterpart"))?;
                    anyhow::ensure!(!occupied.contains(counterpart), "occupied counterpart");
                }
            }
            directions.push(direction);
        }
    }
    world["version"] = json!(22);
    Ok(world)
}

pub(super) fn migrate_v22_to_v23(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        for direction in directions.iter_mut() {
            direction
                .as_object_mut()
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?
                .insert("opening".into(), Value::Null);
        }
        let ended = drama
            .get_mut("ended")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        for entry in ended.iter_mut() {
            let direction = entry
                .as_object_mut()
                .and_then(|o| o.get_mut("direction"))
                .and_then(Value::as_object_mut)
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
            direction.insert("opening".into(), Value::Null);
        }
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        let rejections = creative
            .get_mut("proposal_rejections")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        for item in rejections.iter() {
            let kind = item
                .as_object()
                .and_then(|o| o.get("original"))
                .and_then(Value::as_object)
                .and_then(|o| o.get("kind"))
                .and_then(Value::as_str)
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
            if !matches!(kind, "opening" | "setup" | "payoff") {
                return Err(anyhow::anyhow!("invalid historical Planning state"));
            }
        }
        rejections.retain(|item| item["original"]["kind"] != "opening");
    }
    world["version"] = json!(23);
    Ok(world)
}

pub(super) fn migrate_v23_to_v24(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        let directions = drama
            .get_mut("directions")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        for direction in directions.iter_mut() {
            if let Some(opening) = direction
                .as_object_mut()
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?
                .get_mut("opening")
                .and_then(Value::as_object_mut)
            {
                opening.insert("gag_premise".into(), Value::Null);
            }
        }
        let ended = drama
            .get_mut("ended")
            .and_then(Value::as_array_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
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
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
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

pub(super) fn migrate_v24_to_v25(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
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
) -> anyhow::Result<()> {
    let obj = opening
        .as_object_mut()
        .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
    let sample_line = obj
        .remove("sample_line")
        .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
    if !sample_line.is_string() {
        return Err(anyhow::anyhow!("invalid historical Planning state"));
    }
    obj.insert("key_line".into(), sample_line);
    let mode = match forced_mode {
        Some(mode) => mode,
        None => match obj.get("gag_premise") {
            Some(Value::String(_)) => "volley",
            Some(Value::Null) | None => "closing",
            _ => return Err(anyhow::anyhow!("invalid historical Planning state")),
        },
    };
    obj.insert("mode".into(), json!(mode));
    Ok(())
}

pub(super) fn migrate_v25_to_v26(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        if let Some(directions) = drama.get_mut("directions") {
            let directions = directions
                .as_array_mut()
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
            for direction in directions {
                let row = direction
                    .as_object_mut()
                    .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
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
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
            for retired in ended {
                let row = retired
                    .as_object_mut()
                    .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
                if let Some(direction) = row.get_mut("direction")
                    && !direction.is_null()
                {
                    let dir = direction
                        .as_object_mut()
                        .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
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
                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
            if let Some(cooldown) = creative.remove("reactive_cooldown_remaining")
                && cooldown.as_u64().is_none()
            {
                return Err(anyhow::anyhow!("invalid historical Planning state"));
            }
            if let Some(beat) = creative.get_mut("selected_comedy_beat")
                && !beat.is_null()
            {
                let beat = beat
                    .as_object_mut()
                    .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
                let closing_beat = beat
                    .remove("closing_beat")
                    .and_then(|v| v.as_bool())
                    .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
                let opening = beat
                    .get_mut("opening")
                    .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
                migrate_v25_comedy_opening(
                    opening,
                    Some(if closing_beat { "closing" } else { "volley" }),
                )?;
            }
            if let Some(rejections) = creative.get_mut("proposal_rejections") {
                let rejections = rejections
                    .as_array_mut()
                    .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
                for record in rejections {
                    let row = record
                        .as_object_mut()
                        .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
                    if let Some(original) = row.get_mut("original")
                        && !original.is_null()
                    {
                        let orig = original
                            .as_object_mut()
                            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
                        let is_comedy = matches!(
                            orig.get("kind").and_then(Value::as_str),
                            Some("opening" | "reactive_comedy" | "comedy_escalation")
                        );
                        if is_comedy {
                            let content = orig
                                .get_mut("content")
                                .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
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

pub(super) fn migrate_v27_to_v28(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        creative.insert("wishes".into(), json!([]));
        creative.insert("selected_wish".into(), Value::Null);
        creative.insert("wish_pressure".into(), json!(0.0));
        creative.insert("wish_cooldown_remaining".into(), json!(0));
        creative.insert("last_wish_generation_turn".into(), Value::Null);
    }
    world["version"] = json!(28);
    Ok(world)
}

pub(super) fn migrate_v28_to_v29(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        if let Some(hooks) = creative.get_mut("hooks").and_then(Value::as_array_mut) {
            for hook in hooks {
                let obj = hook
                    .as_object_mut()
                    .ok_or(anyhow::anyhow!("invalid historical Planning hook"))?;
                obj.entry("payoff_backoff_until_turn".to_owned())
                    .or_insert(Value::Null);
            }
        }
    }
    world["version"] = json!(29);
    Ok(world)
}

pub(super) fn migrate_v29_to_v30(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        if let Some(hooks) = creative.get_mut("hooks").and_then(Value::as_array_mut) {
            for hook in hooks {
                let obj = hook
                    .as_object_mut()
                    .ok_or(anyhow::anyhow!("invalid historical Planning hook"))?;
                obj.remove("reason");
            }
        }
        if let Some(wishes) = creative.get_mut("wishes").and_then(Value::as_array_mut) {
            for wish in wishes {
                let obj = wish
                    .as_object_mut()
                    .ok_or(anyhow::anyhow!("invalid historical Planning wish"))?;
                obj.remove("why_now");
            }
        }
    }
    world["version"] = json!(30);
    Ok(world)
}

fn strip_v30_comedy_mechanism(opening: &mut Value) -> anyhow::Result<()> {
    let obj = opening
        .as_object_mut()
        .ok_or(anyhow::anyhow!("invalid historical Planning comedy opening"))?;
    obj.remove("comic_mechanism");
    Ok(())
}

pub(super) fn migrate_v30_to_v31(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let drama = drama
            .as_object_mut()
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        if let Some(directions) = drama.get_mut("directions").and_then(Value::as_array_mut) {
            for direction in directions {
                if let Some(opening) = direction
                    .as_object_mut()
                    .and_then(|d| d.get_mut("opening"))
                    .filter(|v| !v.is_null())
                {
                    strip_v30_comedy_mechanism(opening)?;
                }
            }
        }
        if let Some(ended) = drama.get_mut("ended").and_then(Value::as_array_mut) {
            for retired in ended {
                if let Some(opening) = retired
                    .as_object_mut()
                    .and_then(|r| r.get_mut("direction"))
                    .and_then(Value::as_object_mut)
                    .and_then(|d| d.get_mut("opening"))
                    .filter(|v| !v.is_null())
                {
                    strip_v30_comedy_mechanism(opening)?;
                }
            }
        }
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        if let Some(opening) = creative
            .get_mut("selected_comedy_beat")
            .and_then(Value::as_object_mut)
            .and_then(|b| b.get_mut("opening"))
            .filter(|v| !v.is_null())
        {
            strip_v30_comedy_mechanism(opening)?;
        }
        if let Some(rejections) = creative
            .get_mut("proposal_rejections")
            .and_then(Value::as_array_mut)
        {
            for record in rejections {
                if let Some(orig) = record
                    .as_object_mut()
                    .and_then(|r| r.get_mut("original"))
                    .and_then(Value::as_object_mut)
                {
                    let is_comedy = matches!(
                        orig.get("kind").and_then(Value::as_str),
                        Some("opening" | "reactive_comedy" | "comedy_escalation")
                    );
                    if is_comedy
                        && let Some(content) = orig.get_mut("content").filter(|v| !v.is_null())
                    {
                        strip_v30_comedy_mechanism(content)?;
                    }
                }
            }
        }
    }
    world["version"] = json!(31);
    Ok(world)
}

fn migrate_v31_hook_proposal(proposal: &mut Value) -> anyhow::Result<()> {
    let obj = proposal
        .as_object_mut()
        .ok_or(anyhow::anyhow!("invalid historical Planning hook proposal"))?;
    let required: Vec<String> = obj
        .remove("required_conditions")
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| {
            v.as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .collect();
    let future_direction = obj
        .remove("future_direction")
        .and_then(|v| v.as_str().map(str::trim).map(str::to_owned))
        .unwrap_or_default();
    obj.remove("invalidating_conditions");
    let trigger_window = if !required.is_empty() {
        required.join("；")
    } else if !future_direction.is_empty() {
        future_direction
    } else {
        obj.get("trigger_window")
            .and_then(Value::as_str)
            .map_or("", str::trim)
            .to_owned()
    };
    anyhow::ensure!(
        !trigger_window.is_empty(),
        "historical Planning hook proposal missing trigger_window source"
    );
    obj.insert("trigger_window".into(), json!(trigger_window));
    Ok(())
}

pub(super) fn migrate_v31_to_v32(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let creative = drama
            .as_object_mut()
            .and_then(|d| d.get_mut("creative"))
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        if let Some(hooks) = creative.get_mut("hooks").and_then(Value::as_array_mut) {
            for hook in hooks {
                let proposal = hook
                    .as_object_mut()
                    .and_then(|h| h.get_mut("proposal"))
                    .ok_or(anyhow::anyhow!("invalid historical Planning hook"))?;
                migrate_v31_hook_proposal(proposal)?;
            }
        }
        if let Some(rejections) = creative
            .get_mut("proposal_rejections")
            .and_then(Value::as_array_mut)
        {
            for record in rejections {
                if let Some(orig) = record
                    .as_object_mut()
                    .and_then(|r| r.get_mut("original"))
                    .and_then(Value::as_object_mut)
                    && orig.get("kind").and_then(Value::as_str) == Some("setup")
                    && let Some(content) = orig.get_mut("content").filter(|v| !v.is_null())
                {
                    migrate_v31_hook_proposal(content)?;
                }
            }
        }
    }
    world["version"] = json!(32);
    Ok(world)
}

fn valid_rfc3339(s: &str) -> bool {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).is_ok()
}

/// Remove retired `ActualEvent` ledger and `setup_attempted` bookkeeping, move hooks to `created_at`
/// without `event_id`, and initialize `last_setup_turn`.
pub(super) fn migrate_v32_to_v33<'a>(
    mut world: Value,
    committed_turn: Option<usize>,
    turn_time: &dyn Fn(usize) -> Option<&'a str>,
    fallback_time: Option<&str>,
) -> anyhow::Result<Value> {
    let through_time = world
        .get("through_time")
        .and_then(Value::as_str)
        .filter(|s| valid_rfc3339(s))
        .map(str::to_owned);
    let fallback = fallback_time.filter(|s| valid_rfc3339(s));
    if let Some(drama) = world.get_mut("drama")
        && !drama.is_null()
    {
        let creative = drama
            .as_object_mut()
            .and_then(|d| d.get_mut("creative"))
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        creative.remove("events");
        creative.remove("setup_attempted");
        let last_setup_turn = committed_turn.filter(|&t| t > 0);
        creative.insert("last_setup_turn".into(), json!(last_setup_turn));
        if let Some(hooks) = creative.get_mut("hooks").and_then(Value::as_array_mut) {
            for hook in hooks {
                let obj = hook
                    .as_object_mut()
                    .ok_or(anyhow::anyhow!("invalid historical Planning hook"))?;
                obj.remove("event_id");
                let created_turn = obj
                    .get("created_turn")
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok());
                let created_at = created_turn
                    .and_then(|ct| {
                        turn_time(ct).filter(|s| valid_rfc3339(s)).or_else(|| {
                            ct.checked_sub(1)
                                .and_then(turn_time)
                                .filter(|s| valid_rfc3339(s))
                        })
                    })
                    .or(through_time.as_deref())
                    .or(fallback)
                    .unwrap_or("1970-01-01T00:00:00Z")
                    .to_owned();
                obj.insert("created_at".into(), json!(created_at));
            }
        }
    }
    world["version"] = json!(33);
    Ok(world)
}

/// Remove retired `trigger_window` from hook proposals / setup rejections and initialize
/// `payoff_miss_count` on persisted hooks.
pub(super) fn migrate_v33_to_v34(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama").filter(|v| !v.is_null()) {
        let creative = drama
            .as_object_mut()
            .and_then(|d| d.get_mut("creative"))
            .and_then(Value::as_object_mut)
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        if let Some(hooks) = creative.get_mut("hooks").and_then(Value::as_array_mut) {
            for hook in hooks {
                let obj = hook
                    .as_object_mut()
                    .ok_or(anyhow::anyhow!("invalid historical Planning hook"))?;
                obj.entry("payoff_miss_count").or_insert(json!(0));
                if let Some(proposal) = obj.get_mut("proposal").and_then(Value::as_object_mut) {
                    proposal.remove("trigger_window");
                }
            }
        }
        if let Some(rejections) = creative
            .get_mut("proposal_rejections")
            .and_then(Value::as_array_mut)
        {
            for record in rejections {
                if let Some(orig) = record.get_mut("original").and_then(Value::as_object_mut)
                    && orig.get("kind").and_then(Value::as_str) == Some("setup")
                    && let Some(content) = orig.get_mut("content").and_then(Value::as_object_mut)
                {
                    content.remove("trigger_window");
                }
            }
        }
    }
    world["version"] = json!(34);
    Ok(world)
}

fn migrate_v34_comedy_opening(opening: &mut Value) -> anyhow::Result<()> {
    let obj = opening
        .as_object_mut()
        .ok_or(anyhow::anyhow!("invalid historical Planning comedy opening"))?;
    let setup = obj
        .remove("setup")
        .ok_or(anyhow::anyhow!("missing v34 comedy opening setup"))?;
    anyhow::ensure!(
        setup.as_str().is_some_and(|s| !s.trim().is_empty()),
        "invalid v34 comedy opening setup"
    );
    let key_line = obj
        .remove("key_line")
        .ok_or(anyhow::anyhow!("missing v34 comedy opening key_line"))?;
    anyhow::ensure!(
        key_line.as_str().is_some_and(|s| !s.trim().is_empty()),
        "invalid v34 comedy opening key_line"
    );
    let foil_or_ally = obj.remove("foil_or_ally").unwrap_or(Value::Null);
    anyhow::ensure!(
        foil_or_ally.is_null()
            || foil_or_ally.as_str().is_some_and(|s| !s.trim().is_empty()),
        "invalid v34 comedy opening foil_or_ally"
    );
    obj.insert("buildup".into(), setup);
    obj.insert("punch".into(), key_line);
    obj.insert("aftershock".into(), foil_or_ally);
    Ok(())
}

/// Migrate `ComedyOpening` fields from `(setup, foil_or_ally, key_line)` to
/// `(buildup, punch, aftershock)` across live directions, ended directions,
/// selected comedy beat, and comedy proposal rejections.
pub(super) fn migrate_v34_to_v35(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama").filter(|v| !v.is_null()) {
        let drama = drama
            .as_object_mut()
            .ok_or(anyhow::anyhow!("invalid historical Planning state"))?;
        if let Some(directions) = drama.get_mut("directions").and_then(Value::as_array_mut) {
            for direction in directions {
                if let Some(opening) = direction.get_mut("opening").filter(|v| !v.is_null()) {
                    migrate_v34_comedy_opening(opening)?;
                }
            }
        }
        if let Some(ended) = drama.get_mut("ended").and_then(Value::as_array_mut) {
            for retired in ended {
                if let Some(opening) = retired
                    .get_mut("direction")
                    .and_then(|d| d.get_mut("opening"))
                    .filter(|v| !v.is_null())
                {
                    migrate_v34_comedy_opening(opening)?;
                }
            }
        }
        if let Some(creative) = drama.get_mut("creative").and_then(Value::as_object_mut) {
            if let Some(opening) = creative
                .get_mut("selected_comedy_beat")
                .and_then(|b| b.get_mut("opening"))
                .filter(|v| !v.is_null())
            {
                migrate_v34_comedy_opening(opening)?;
            }
            if let Some(rejections) = creative
                .get_mut("proposal_rejections")
                .and_then(Value::as_array_mut)
            {
                for record in rejections {
                    if let Some(orig) = record.get_mut("original").and_then(Value::as_object_mut)
                        && matches!(
                            orig.get("kind").and_then(Value::as_str),
                            Some("opening" | "reactive_comedy" | "comedy_escalation")
                        )
                        && let Some(content) = orig.get_mut("content").filter(|v| !v.is_null())
                    {
                        migrate_v34_comedy_opening(content)?;
                    }
                }
            }
        }
    }
    world["version"] = json!(35);
    Ok(world)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BackfillUpdate {
    pub at: String,
    pub location: String,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BackfillActor {
    pub location: String,
    pub action: String,
    pub offscreen_since: String,
    pub updated_at: String,
    pub prior_updates: Vec<BackfillUpdate>,
}

pub(super) type BackfillActorMap = std::collections::BTreeMap<String, BackfillActor>;

fn parse_rfc3339(value: &str) -> Option<time::OffsetDateTime> {
    time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339).ok()
}

pub(super) fn extract_current_actors(world: &Value) -> anyhow::Result<BackfillActorMap> {
    let actors = world["background"]["actors"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("invalid background actors"))?;
    let mut out = BackfillActorMap::new();
    for (name, actor) in actors {
        let obj = actor
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("invalid background actor entry"))?;
        let location = obj
            .get("location")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("invalid background actor location"))?;
        let action = obj
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("invalid background actor action"))?;
        let offscreen_since = obj
            .get("offscreen_since")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("invalid background actor offscreen_since"))?;
        let updated_at = obj
            .get("updated_at")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("invalid background actor updated_at"))?;
        let prior_raw = obj
            .get("prior_updates")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("invalid background actor prior_updates"))?;
        let mut prior_updates = Vec::with_capacity(prior_raw.len());
        for entry in prior_raw {
            let row = entry
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("invalid prior_updates entry"))?;
            prior_updates.push(BackfillUpdate {
                at: row
                    .get("at")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("invalid prior_updates at"))?
                    .to_owned(),
                location: row
                    .get("location")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("invalid prior_updates location"))?
                    .to_owned(),
                action: row
                    .get("action")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("invalid prior_updates action"))?
                    .to_owned(),
            });
        }
        out.insert(
            name.clone(),
            BackfillActor {
                location: location.to_owned(),
                action: action.to_owned(),
                offscreen_since: offscreen_since.to_owned(),
                updated_at: updated_at.to_owned(),
                prior_updates,
            },
        );
    }
    Ok(out)
}

/// Upgrade `background.actors` from v35 `{actor, location, action}` entries to v36
/// `{location, action, offscreen_since, updated_at, prior_updates}` using ancestor
/// state along the turn DAG (resetting on time jump or fresh offscreen entry).
pub(super) fn migrate_v35_to_v36(
    mut world: Value,
    parent_actors: Option<&BackfillActorMap>,
    parent_time: Option<&str>,
    fallback_time: Option<&str>,
) -> anyhow::Result<Value> {
    let through_time = world
        .get("through_time")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(t) = through_time.as_deref() {
        anyhow::ensure!(valid_rfc3339(t), "invalid through_time");
    }
    let settled_at = through_time
        .as_deref()
        .or_else(|| parent_time.filter(|s| valid_rfc3339(s)))
        .or_else(|| fallback_time.filter(|s| valid_rfc3339(s)))
        .unwrap_or("1970-01-01T00:00:00Z")
        .to_owned();
    let settled_ts = parse_rfc3339(&settled_at)
        .ok_or_else(|| anyhow::anyhow!("invalid settled_at timestamp"))?;
    let is_jump = match (
        through_time.as_deref().and_then(parse_rfc3339),
        parent_time.and_then(parse_rfc3339),
    ) {
        (Some(tt), Some(pt)) => tt > pt,
        _ => false,
    };

    let background = world
        .get_mut("background")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| anyhow::anyhow!("invalid historical Planning background"))?;
    anyhow::ensure!(
        background
            .keys()
            .all(|k| matches!(k.as_str(), "actors" | "foreground")),
        "unknown historical Planning background field"
    );
    let legacy_actors = background
        .get("actors")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("invalid historical Planning background actors"))?;
    let mut upgraded_actors = serde_json::Map::new();
    for (name, raw) in legacy_actors {
        anyhow::ensure!(
            !name.trim().is_empty(),
            "blank historical Planning background actor key"
        );
        let entry = raw
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("invalid historical Planning background actor"))?;
        anyhow::ensure!(
            entry
                .keys()
                .all(|k| matches!(k.as_str(), "actor" | "location" | "action")),
            "unknown field in historical Planning background actor"
        );
        if let Some(actor_field) = entry.get("actor") {
            anyhow::ensure!(
                actor_field.is_string(),
                "invalid actor field in historical Planning background actor"
            );
        }
        let location = entry
            .get("location")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("invalid location in historical Planning background actor"))?;
        let action = entry
            .get("action")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("invalid action in historical Planning background actor"))?;

        let next = if !is_jump
            && let Some(prev) = parent_actors.and_then(|map| map.get(name))
        {
            if prev.location == location && prev.action == action {
                prev.clone()
            } else if parse_rfc3339(&prev.updated_at).is_some_and(|prev_ts| settled_ts >= prev_ts) {
                let mut prior_updates = prev.prior_updates.clone();
                prior_updates.push(BackfillUpdate {
                    at: prev.updated_at.clone(),
                    location: prev.location.clone(),
                    action: prev.action.clone(),
                });
                BackfillActor {
                    location: location.to_owned(),
                    action: action.to_owned(),
                    offscreen_since: prev.offscreen_since.clone(),
                    updated_at: settled_at.clone(),
                    prior_updates,
                }
            } else {
                BackfillActor {
                    location: location.to_owned(),
                    action: action.to_owned(),
                    offscreen_since: settled_at.clone(),
                    updated_at: settled_at.clone(),
                    prior_updates: Vec::new(),
                }
            }
        } else {
            BackfillActor {
                location: location.to_owned(),
                action: action.to_owned(),
                offscreen_since: settled_at.clone(),
                updated_at: settled_at.clone(),
                prior_updates: Vec::new(),
            }
        };

        upgraded_actors.insert(
            name.clone(),
            json!({
                "location": next.location,
                "action": next.action,
                "offscreen_since": next.offscreen_since,
                "updated_at": next.updated_at,
                "prior_updates": next.prior_updates.iter().map(|u| json!({
                    "at": u.at,
                    "location": u.location,
                    "action": u.action,
                })).collect::<Vec<_>>(),
            }),
        );
    }
    background.insert("actors".into(), Value::Object(upgraded_actors));
    world["version"] = json!(36);
    Ok(world)
}

/// Remove retired `unresolved` from payoff `Opening` values in
/// `drama.creative.payoff_opening` and `proposal_rejections` (`kind == "payoff"`).
/// Comedy openings keep `unresolved`.
pub(super) fn migrate_v36_to_v37(mut world: Value) -> anyhow::Result<Value> {
    if let Some(creative) = world
        .pointer_mut("/drama/creative")
        .and_then(Value::as_object_mut)
    {
        if let Some(opening) = creative.get_mut("payoff_opening").filter(|v| !v.is_null()) {
            let obj = opening
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("invalid historical payoff_opening"))?;
            obj.remove("unresolved");
        }
        if let Some(rejections) = creative
            .get_mut("proposal_rejections")
            .and_then(Value::as_array_mut)
        {
            for record in rejections {
                let is_payoff = record.pointer("/original/kind").and_then(Value::as_str)
                    == Some("payoff");
                if is_payoff
                    && let Some(content) = record.pointer_mut("/original/content")
                {
                    let obj = content.as_object_mut().ok_or_else(|| {
                        anyhow::anyhow!("invalid historical payoff rejection content")
                    })?;
                    obj.remove("unresolved");
                }
            }
        }
    }
    world["version"] = json!(37);
    Ok(world)
}

fn migrate_v37_payoff_opening(opening: &mut Value) -> anyhow::Result<()> {
    let obj = opening
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("invalid historical v37 payoff opening"))?;
    let beginning = obj
        .remove("beginning")
        .ok_or_else(|| anyhow::anyhow!("missing v37 payoff opening beginning"))?;
    anyhow::ensure!(
        beginning.as_str().is_some_and(|s| !s.trim().is_empty()),
        "invalid v37 payoff opening beginning"
    );
    obj.remove("new_details");
    obj.insert("cue".into(), beginning);
    Ok(())
}

fn migrate_v37_comedy_opening(opening: &mut Value) -> anyhow::Result<()> {
    let obj = opening
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("invalid historical v37 comedy opening"))?;
    obj.remove("new_details");
    match obj.get("mode").and_then(Value::as_str) {
        Some("closing") => {
            obj.insert("unresolved".into(), Value::Null);
        }
        Some("volley") => {
            anyhow::ensure!(
                obj.get("unresolved")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty()),
                "invalid v37 volley comedy opening unresolved"
            );
        }
        _ => anyhow::bail!("invalid v37 comedy opening mode"),
    }
    Ok(())
}

/// Remove `new_details` from payoff and comedy openings, rename payoff `beginning` to `cue`,
/// and clear `unresolved` to `null` on `closing` comedy openings (retained non-blank for `volley`).
pub(super) fn migrate_v37_to_v38(mut world: Value) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama").and_then(Value::as_object_mut) {
        if let Some(directions) = drama.get_mut("directions").and_then(Value::as_array_mut) {
            for direction in directions {
                if let Some(opening) = direction.get_mut("opening").filter(|v| !v.is_null()) {
                    migrate_v37_comedy_opening(opening)?;
                }
            }
        }
        if let Some(ended) = drama.get_mut("ended").and_then(Value::as_array_mut) {
            for retired in ended {
                if let Some(opening) = retired
                    .get_mut("direction")
                    .and_then(|d| d.get_mut("opening"))
                    .filter(|v| !v.is_null())
                {
                    migrate_v37_comedy_opening(opening)?;
                }
            }
        }
        if let Some(creative) = drama.get_mut("creative").and_then(Value::as_object_mut) {
            if let Some(opening) = creative
                .get_mut("payoff_opening")
                .filter(|v| !v.is_null())
            {
                migrate_v37_payoff_opening(opening)?;
            }
            if let Some(opening) = creative
                .get_mut("selected_comedy_beat")
                .and_then(|b| b.get_mut("opening"))
                .filter(|v| !v.is_null())
            {
                migrate_v37_comedy_opening(opening)?;
            }
            if let Some(rejections) = creative
                .get_mut("proposal_rejections")
                .and_then(Value::as_array_mut)
            {
                for record in rejections {
                    if let Some(orig) = record.get_mut("original").and_then(Value::as_object_mut)
                        && let Some(kind) = orig
                            .get("kind")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                        && let Some(content) = orig.get_mut("content").filter(|v| !v.is_null())
                    {
                        if matches!(
                            kind.as_str(),
                            "opening" | "reactive_comedy" | "comedy_escalation"
                        ) {
                            migrate_v37_comedy_opening(content)?;
                        } else if kind == "payoff" {
                            migrate_v37_payoff_opening(content)?;
                        }
                    }
                }
            }
        }
    }
    world["version"] = json!(38);
    Ok(world)
}

/// Remove retired optional-setup state: drop `proposed` hooks and `"setup"` proposal rejections,
/// flatten `hook.proposal.{detail,earliest_time}` onto `Hook`, and drop `existing_evidence`.
pub(super) fn migrate_v38_to_v39(mut world: Value) -> anyhow::Result<Value> {
    if let Some(creative) = world
        .pointer_mut("/drama/creative")
        .and_then(Value::as_object_mut)
    {
        let selected_payoff_id = creative
            .get("selected_payoff")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(hooks) = creative.get_mut("hooks").and_then(Value::as_array_mut) {
            let mut migrated = Vec::with_capacity(hooks.len());
            for mut hook in hooks.drain(..) {
                let obj = hook
                    .as_object_mut()
                    .ok_or_else(|| anyhow::anyhow!("invalid historical v38 hook"))?;
                let status = obj
                    .get("status")
                    .and_then(Value::as_str)
                    .ok_or_else(|| anyhow::anyhow!("missing historical v38 hook status"))?;
                if status == "proposed" {
                    let id = obj.get("id").and_then(Value::as_str);
                    anyhow::ensure!(
                        selected_payoff_id.as_deref() != id || id.is_none(),
                        "proposed hook cannot be selected_payoff"
                    );
                    continue;
                }
                anyhow::ensure!(
                    matches!(status, "established" | "ready" | "recovered" | "invalidated"),
                    "invalid historical v38 hook status {status}"
                );
                let mut proposal = obj
                    .remove("proposal")
                    .ok_or_else(|| anyhow::anyhow!("missing historical v38 hook proposal"))?;
                let prop = proposal
                    .as_object_mut()
                    .ok_or_else(|| anyhow::anyhow!("invalid historical v38 hook proposal"))?;
                let detail = prop
                    .remove("detail")
                    .ok_or_else(|| anyhow::anyhow!("missing historical v38 hook detail"))?;
                anyhow::ensure!(
                    detail.as_str().is_some_and(|s| !s.trim().is_empty()),
                    "invalid historical v38 hook detail"
                );
                let earliest_time = prop.remove("earliest_time").unwrap_or(Value::Null);
                anyhow::ensure!(
                    earliest_time.is_null()
                        || earliest_time.as_str().is_some_and(valid_rfc3339),
                    "invalid historical v38 hook earliest_time"
                );
                obj.insert("detail".into(), detail);
                obj.insert("earliest_time".into(), earliest_time);
                migrated.push(hook);
            }
            *hooks = migrated;
        }
        if let Some(rejections) = creative
            .get_mut("proposal_rejections")
            .and_then(Value::as_array_mut)
        {
            rejections.retain(|record| {
                record.pointer("/original/kind").and_then(Value::as_str) != Some("setup")
            });
        }
    }
    world["version"] = json!(39);
    Ok(world)
}

fn migrate_v39_to_v40(mut world: Value) -> anyhow::Result<Value> {
    if let Some(creative) = world
        .pointer_mut("/drama/creative")
        .and_then(Value::as_object_mut)
    {
        // The submitted hook still needs next-turn settlement. The old cue is not a fact.
        let selected = creative
            .get("selected_payoff")
            .is_some_and(|v| !v.is_null());
        let opening = creative.remove("payoff_opening").filter(|v| !v.is_null());
        anyhow::ensure!(
            selected == opening.is_some(),
            "incomplete v39 payoff selection"
        );
        if let Some(opening) = opening {
            validate_payoff_cue(&opening, false)?;
        }
        if let Some(records) = creative
            .get_mut("proposal_rejections")
            .and_then(Value::as_array_mut)
        {
            for record in records {
                if record.pointer("/original/kind").and_then(Value::as_str) == Some("payoff") {
                    let content = record.pointer_mut("/original/content").ok_or_else(|| {
                        anyhow::anyhow!("missing historical payoff rejection content")
                    })?;
                    validate_payoff_cue(content, false)?;
                    content["source"] = json!("archived");
                }
            }
        }
    }
    world["version"] = json!(40);
    Ok(world)
}

fn retire_direction_opening(direction: &mut Value) -> anyhow::Result<()> {
    let direction = direction
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("invalid historical direction"))?;
    if let Some(opening) = direction.remove("opening").filter(|v| !v.is_null()) {
        validate_current_comedy_opening(&opening)?;
    }
    Ok(())
}

fn migrate_v40_to_v41(mut world: Value, committed: bool) -> anyhow::Result<Value> {
    if let Some(drama) = world.get_mut("drama").filter(|v| !v.is_null()) {
        if let Some(live) = drama.get_mut("directions").and_then(Value::as_array_mut) {
            for direction in live {
                retire_direction_opening(direction)?;
            }
        }
        if let Some(ended) = drama.get_mut("ended").and_then(Value::as_array_mut) {
            for record in ended {
                let direction = record
                    .get_mut("direction")
                    .ok_or_else(|| anyhow::anyhow!("invalid historical retired direction"))?;
                retire_direction_opening(direction)?;
            }
        }
        let creative = drama
            .get_mut("creative")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| anyhow::anyhow!("invalid historical creative state"))?;
        anyhow::ensure!(
            creative
                .remove("pending_reactive_review")
                .is_some_and(|v| v.is_boolean())
                && !creative.contains_key("comedy_permission")
                && !creative.contains_key("gag_discovery_blocked"),
            "invalid v40 comedy state"
        );
        if let Some(beat) = creative.get_mut("selected_comedy_beat")
            && beat["kind"] == "reactive"
        {
            validate_comedy_beat(beat, false)?;
            *beat = Value::Null;
        }
        // Preserve pending gag reviews, including legacy first beats. Only discovery
        // of a *new* gag from a pre-upgrade submission is suppressed.
        creative.insert("comedy_permission".into(), Value::Null);
        creative.insert("gag_discovery_blocked".into(), json!(committed));
    }
    world["version"] = json!(41);
    Ok(world)
}

// Before the writer took over, pending reviews repeated the selected proposal's text.
// Keep the original proposal for historical reads and verify it before dropping the copy.
fn migrate_v41_to_v42(mut world: Value) -> anyhow::Result<Value> {
    if let Some(creative) = world.get_mut("drama").and_then(|d| d.get_mut("creative"))
        && let Some(pending) = creative
            .get("pending_environment_review")
            .filter(|v| !v.is_null())
    {
        let selected = &creative["selected_environment"];
        anyhow::ensure!(
            valid_id(&pending["condition"])
                && pending["condition"] == selected["condition"]
                && environment_matches(pending, selected),
            "invalid v41 pending environment or mismatched proposal"
        );
        creative["pending_environment_review"]
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("invalid v41 pending environment"))?
            .remove("condition");
    }
    world["version"] = json!(42);
    Ok(world)
}

fn valid_id(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn environment_matches(pending: &Value, selected: &Value) -> bool {
    ["id", "trigger_kind", "departure_tier"]
        .iter()
        .all(|k| pending[*k] == selected[*k])
        && pending["turn"] == selected["source_turn"]
}

fn validate_environment_state(creative: &Value) -> anyhow::Result<()> {
    let Some(pending) = creative
        .get("pending_environment_review")
        .filter(|v| !v.is_null())
    else {
        return Ok(());
    };
    let selected = &creative["selected_environment"];
    anyhow::ensure!(
        pending.as_object().is_some_and(|o| o.len() == 4)
            && valid_id(&pending["id"])
            && matches!(
                pending["trigger_kind"].as_str(),
                Some("entry" | "mid_scene")
            )
            && matches!(
                pending["departure_tier"].as_str(),
                Some("everyday" | "offbeat")
            )
            && pending["turn"].as_u64().is_some_and(|n| n > 0)
            && (selected.is_null() || environment_matches(pending, selected))
            && creative["selected_payoff"].is_null()
            && creative["selected_comedy_beat"].is_null()
            && creative["comedy_permission"].is_null()
            && creative["selected_wish"].is_null(),
        "invalid pending environment review"
    );
    Ok(())
}

fn validate_payoff_cue(opening: &Value, archived: bool) -> anyhow::Result<()> {
    let obj = opening
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("invalid payoff opening"))?;
    anyhow::ensure!(
        obj.len() == 3 + usize::from(archived)
            && obj.get("source").and_then(Value::as_str) == archived.then_some("archived")
            && opening["cue"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
            && opening["actors"]
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string))
            && opening["selection_actors"]
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string)),
        "invalid payoff opening fields"
    );
    Ok(())
}

fn validate_current_comedy_opening(opening: &Value) -> anyhow::Result<()> {
    let obj = opening
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("invalid current comedy opening"))?;
    let valid_unresolved = match obj.get("mode").and_then(Value::as_str) {
        Some("closing") => obj.get("unresolved").is_none_or(Value::is_null),
        Some("volley") => obj
            .get("unresolved")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty()),
        _ => false,
    };
    anyhow::ensure!(
        obj.get("buildup")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
            && obj
                .get("punch")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty())
            && ["aftershock", "gag_premise"].iter().all(|field| {
                obj.get(*field)
                    .is_none_or(|v| v.is_null() || v.as_str().is_some_and(|s| !s.trim().is_empty()))
            })
            && ["actors", "selection_actors"].iter().all(|field| {
                opening[*field]
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string))
            })
            && valid_unresolved
            && obj.keys().all(|key| matches!(
                key.as_str(),
                "mode"
                    | "buildup"
                    | "punch"
                    | "aftershock"
                    | "actors"
                    | "selection_actors"
                    | "unresolved"
                    | "gag_premise"
            )),
        "invalid or legacy comedy opening fields"
    );
    Ok(())
}

fn validate_comedy_beat(beat: &Value, escalation: bool) -> anyhow::Result<()> {
    anyhow::ensure!(
        beat.as_object()
            .is_some_and(|obj| obj.len() == 3 + usize::from(escalation))
            && valid_id(&beat["id"])
            && if escalation {
                beat["kind"] == "escalation" && valid_id(&beat["gag_id"])
            } else {
                beat["kind"] == "reactive" && beat.get("gag_id").is_none()
            },
        "invalid selected_comedy_beat"
    );
    validate_current_comedy_opening(&beat["opening"])?;
    anyhow::ensure!(
        beat["opening"]["selection_actors"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "standalone comedy cannot have selected actors"
    );
    Ok(())
}

fn validate_comedy_state(creative: &Value) -> anyhow::Result<()> {
    anyhow::ensure!(
        creative.get("pending_reactive_review").is_none()
            && creative["gag_discovery_blocked"].is_boolean(),
        "invalid current comedy state"
    );
    if let Some(beat) = creative
        .get("selected_comedy_beat")
        .filter(|b| !b.is_null())
    {
        validate_comedy_beat(beat, true)?;
    }
    let permission = &creative["comedy_permission"];
    if permission.is_null() {
        return Ok(());
    }
    let actors = match permission["kind"].as_str() {
        Some("reactive") if permission.as_object().is_some_and(|v| v.len() == 2) => {
            permission["interaction_targets"].as_array()
        }
        Some("facet")
            if permission.as_object().is_some_and(|v| v.len() == 3)
                && permission["single_beat"].is_boolean() =>
        {
            permission["actors"].as_array().filter(|v| !v.is_empty())
        }
        _ => None,
    }
    .ok_or_else(|| anyhow::anyhow!("invalid comedy permission"))?;
    let mut names = std::collections::BTreeSet::new();
    anyhow::ensure!(
        actors.iter().all(|a| a
            .as_str()
            .is_some_and(|s| !s.trim().is_empty() && names.insert(s)))
            && [
                "selected_payoff",
                "selected_comedy_beat",
                "selected_environment",
                "selected_wish"
            ]
            .iter()
            .all(|key| creative[*key].is_null()),
        "invalid comedy permission or conflicting plot"
    );
    Ok(())
}

fn validate_activity(activity: &Value) -> anyhow::Result<()> {
    let object = activity
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("invalid activity"))?;
    anyhow::ensure!(
        object.keys().all(|k| [
            "matter",
            "participants",
            "shortest",
            "longest",
            "duration_basis",
            "continues",
            "since"
        ]
        .contains(&k.as_str())),
        "unknown activity field"
    );
    anyhow::ensure!(
        activity["matter"].is_string()
            && activity["participants"]
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string)),
        "invalid activity fields"
    );
    for field in ["shortest", "longest"] {
        anyhow::ensure!(
            matches!(
                activity[field].as_str(),
                Some("few_minutes" | "quarter_hour" | "half_hour" | "hour" | "hours")
            ),
            "invalid activity span"
        );
    }
    anyhow::ensure!(
        matches!(
            activity["duration_basis"].as_str(),
            Some("stated" | "common_sense")
        ),
        "invalid duration basis"
    );
    anyhow::ensure!(
        activity["continues"].is_null() || activity["continues"].as_u64().is_some(),
        "invalid continues"
    );
    if let Some(since) = activity.get("since").filter(|v| !v.is_null()) {
        let row = since
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("invalid activity since"))?;
        {
            let field = "turn";
            anyhow::ensure!(
                row.get(field)
                    .is_none_or(|v| v.is_null() || v.as_u64().is_some()),
                "invalid activity since {field}"
            );
        }
        for field in ["at", "observed_at"] {
            anyhow::ensure!(
                row.get(field).is_none_or(|v| v.is_null() || v.is_string()),
                "invalid activity since {field}"
            );
        }
        if let Some(estimate) = row.get("estimate").filter(|v| !v.is_null()) {
            for field in ["shortest", "longest"] {
                anyhow::ensure!(
                    matches!(
                        estimate[field].as_str(),
                        Some("few_minutes" | "quarter_hour" | "half_hour" | "hour" | "hours")
                    ),
                    "invalid since estimate"
                );
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct MigrationContext<'a> {
    pub turn: Option<usize>,
    pub turn_time: &'a dyn Fn(usize) -> Option<&'a str>,
    pub fallback_time: Option<&'a str>,
    pub parent_actors: Option<&'a BackfillActorMap>,
    pub parent_time: Option<&'a str>,
    pub reset: bool,
}

pub(super) fn migrate(
    mut value: Value,
    version: u32,
    ctx: MigrationContext<'_>,
) -> anyhow::Result<(Value, bool)> {
    anyhow::ensure!(
        SUPPORTED.contains(&version),
        "unsupported Planning version {version}"
    );
    anyhow::ensure!(
        value["version"].as_u64() == Some(u64::from(version)) && value["background"].is_object(),
        "Planning envelope/payload mismatch or invalid background"
    );
    if version == 16 {
        value = migrate_v16_to_v17(value, ctx.turn)?;
    }
    if version <= 17 {
        value = migrate_v17_to_v18(value, ctx.turn)?;
    }
    if version <= 18 {
        value = migrate_v18_to_v19(value, ctx.turn)?;
    }
    if version <= 19 {
        value = migrate_v19_to_v20(value);
    }
    if version <= 20 {
        value = migrate_v20_to_v21(value)?;
    }
    if version <= 21 {
        value = migrate_v21_to_v22(value)?;
    }
    if version <= 22 {
        value = migrate_v22_to_v23(value)?;
    }
    if version <= 23 {
        value = migrate_v23_to_v24(value)?;
    }
    if version <= 24 {
        value = migrate_v24_to_v25(value)?;
    }
    if version <= 25 {
        value = migrate_v25_to_v26(value)?;
    }
    let mut was_reset = false;
    if let Some(activities) = value.pointer_mut("/drama/activities") {
        let object = activities
            .as_object_mut()
            .ok_or_else(|| anyhow::anyhow!("invalid activities"))?;
        anyhow::ensure!(
            object.get("through").and_then(Value::as_u64).is_some(),
            "invalid activity watermark"
        );
        for batch in object
            .get("turns")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow::anyhow!("invalid activity batches"))?
        {
            anyhow::ensure!(batch["turn"].as_u64().is_some(), "invalid activity turn");
            for field in ["activities", "scenes"] {
                for activity in batch[field]
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("invalid activity batch {field}"))?
                {
                    validate_activity(activity)?;
                }
            }
        }
        if version < 27 {
            let required = object
                .remove("recheck_required")
                .ok_or_else(|| anyhow::anyhow!("missing recheck_required"))?
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("invalid recheck_required"))?;
            if required {
                anyhow::ensure!(
                    ctx.reset,
                    "unverified activities require --reset-unverified-activities"
                );
                object.insert("turns".into(), json!([]));
                was_reset = true;
            }
        } else {
            anyhow::ensure!(
                !object.contains_key("recheck_required"),
                "retired recheck_required in v27"
            );
        }
        anyhow::ensure!(
            object.get("turns").is_some_and(Value::is_array)
                && object.get("through").and_then(Value::as_u64).is_some(),
            "invalid activity state"
        );
    }
    if version < 27 {
        let object = value.as_object_mut().unwrap();
        for field in ["through_time", "observed_through_turn_id", "drama"] {
            object.entry(field).or_insert(Value::Null);
        }
    }
    if version <= 27 {
        value = migrate_v27_to_v28(value)?;
    }
    if version <= 28 {
        value = migrate_v28_to_v29(value)?;
    }
    if version <= 29 {
        value = migrate_v29_to_v30(value)?;
    }
    if version <= 30 {
        value = migrate_v30_to_v31(value)?;
    }
    if version <= 31 {
        value = migrate_v31_to_v32(value)?;
    }
    if version <= 32 {
        value = migrate_v32_to_v33(value, ctx.turn, ctx.turn_time, ctx.fallback_time)?;
    }
    if version <= 33 {
        value = migrate_v33_to_v34(value)?;
    }
    if version <= 34 {
        value = migrate_v34_to_v35(value)?;
    }
    if version <= 35 {
        value = migrate_v35_to_v36(value, ctx.parent_actors, ctx.parent_time, ctx.fallback_time)?;
    }
    if version <= 36 {
        value = migrate_v36_to_v37(value)?;
    }
    if version <= 37 {
        value = migrate_v37_to_v38(value)?;
    }
    if version <= 38 {
        value = migrate_v38_to_v39(value)?;
    }
    if version <= 39 {
        value = migrate_v39_to_v40(value)?;
    }
    if version <= 40 {
        value = migrate_v40_to_v41(value, ctx.turn.is_some())?;
    }
    if version <= 41 {
        value = migrate_v41_to_v42(value)?;
    }
    validate_current(&value)?;
    Ok((value, was_reset))
}

/// Format checks only: the component remains responsible for full business validity.
fn validate_current(value: &Value) -> anyhow::Result<()> {
    anyhow::ensure!(
        value.as_object().is_some_and(|o| o.keys().all(|k| matches!(
            k.as_str(),
            "version"
                | "through_time"
                | "observed_through_turn_id"
                | "background"
                | "drama"
                | "relationships"
        ))),
        "unknown Planning field"
    );

    anyhow::ensure!(
        value["through_time"].is_null() || value["through_time"].is_string(),
        "invalid through_time"
    );
    if let Some(time) = value["through_time"].as_str() {
        time::OffsetDateTime::parse(time, &time::format_description::well_known::Rfc3339)?;
    }
    anyhow::ensure!(
        value["observed_through_turn_id"].is_null()
            || value["observed_through_turn_id"].is_string(),
        "invalid observed_through_turn_id"
    );
    let background = value["background"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("invalid background"))?;
    anyhow::ensure!(
        background
            .keys()
            .all(|k| matches!(k.as_str(), "actors" | "foreground")),
        "unknown background field"
    );
    let actors = background
        .get("actors")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow::anyhow!("invalid background actors"))?;
    anyhow::ensure!(
        background
            .get("foreground")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().all(Value::is_string)),
        "invalid background foreground"
    );
    for (name, entry) in actors {
        anyhow::ensure!(!name.trim().is_empty(), "blank background actor key");
        let obj = entry
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("invalid background actor state"))?;
        anyhow::ensure!(
            obj.len() == 5
                && obj.keys().all(|k| matches!(
                    k.as_str(),
                    "location" | "action" | "offscreen_since" | "updated_at" | "prior_updates"
                )),
            "invalid current background actor fields"
        );
        anyhow::ensure!(
            obj["location"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
                && obj["action"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty()),
            "blank current background actor location/action"
        );
        let since = obj["offscreen_since"]
            .as_str()
            .and_then(parse_rfc3339)
            .ok_or_else(|| anyhow::anyhow!("invalid background actor offscreen_since"))?;
        let updated = obj["updated_at"]
            .as_str()
            .and_then(parse_rfc3339)
            .ok_or_else(|| anyhow::anyhow!("invalid background actor updated_at"))?;
        anyhow::ensure!(
            since <= updated,
            "background actor offscreen_since exceeds updated_at"
        );
        let prior = obj["prior_updates"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("invalid background actor prior_updates"))?;
        let mut cursor = since;
        for record in prior {
            let row = record
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("invalid background prior_updates entry"))?;
            anyhow::ensure!(
                row.len() == 3
                    && row
                        .keys()
                        .all(|k| matches!(k.as_str(), "at" | "location" | "action")),
                "invalid background prior_updates fields"
            );
            anyhow::ensure!(
                row["location"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())
                    && row["action"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty()),
                "blank background prior_updates location/action"
            );
            let at = row["at"]
                .as_str()
                .and_then(parse_rfc3339)
                .ok_or_else(|| anyhow::anyhow!("invalid background prior_updates at"))?;
            anyhow::ensure!(
                at >= cursor && at <= updated,
                "background prior_updates timestamp out of order"
            );
            cursor = at;
        }
    }
    let relations = &value["relationships"];
    for field in ["through", "last_advanced_turn"] {
        anyhow::ensure!(
            relations[field].as_u64().is_some(),
            "invalid relationships {field}"
        );
    }
    anyhow::ensure!(
        relations["groups"].is_object(),
        "invalid relationship groups"
    );
    for field in ["choice", "trace"] {
        anyhow::ensure!(
            relations
                .get(field)
                .is_none_or(|v| v.is_null() || v.is_object()),
            "invalid relationship {field}"
        );
    }
    if !value["drama"].is_null() {
        let drama = value["drama"]
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("invalid drama"))?;
        for field in ["directions", "ended", "replaced", "appearances"] {
            anyhow::ensure!(
                drama.get(field).is_some_and(Value::is_array),
                "invalid drama {field}"
            );
        }
        for field in ["creative", "activities"] {
            anyhow::ensure!(
                drama.get(field).is_some_and(Value::is_object),
                "invalid drama {field}"
            );
        }
        let activities = &drama["activities"];
        anyhow::ensure!(
            activities["through"].as_u64().is_some()
                && activities["turns"].is_array()
                && activities.get("recheck_required").is_none(),
            "invalid current activities"
        );
        let creative = &drama["creative"];
        anyhow::ensure!(
            creative.get("events").is_none()
                && creative.get("setup_attempted").is_none()
                && creative
                    .get("last_setup_turn")
                    .is_some_and(|v| v.is_null() || v.as_u64().is_some()),
            "invalid current creative setup/event fields"
        );
        anyhow::ensure!(
            creative["wishes"].is_array()
                && creative["wish_pressure"].as_f64().is_some()
                && creative["wish_cooldown_remaining"].as_u64().is_some(),
            "invalid creative wish fields"
        );
        if let Some(wishes) = creative.get("wishes").and_then(Value::as_array) {
            for wish in wishes {
                anyhow::ensure!(
                    wish.get("why_now").is_none(),
                    "legacy wish why_now must be migrated away"
                );
            }
        }
        if let Some(hooks) = creative.get("hooks").and_then(Value::as_array) {
            for hook in hooks {
                anyhow::ensure!(
                    hook.get("proposal").is_none()
                        && hook.get("event_id").is_none()
                        && hook
                            .get("detail")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.trim().is_empty())
                        && hook
                            .get("earliest_time")
                            .is_some_and(|v| v.is_null() || v.as_str().is_some_and(valid_rfc3339))
                        && matches!(
                            hook.get("status").and_then(Value::as_str),
                            Some("established" | "ready" | "recovered" | "invalidated")
                        )
                        && hook
                            .get("created_at")
                            .and_then(Value::as_str)
                            .is_some_and(valid_rfc3339)
                        && hook
                            .get("payoff_backoff_until_turn")
                            .is_some_and(|v| v.is_null() || v.as_u64().is_some())
                        && hook.get("payoff_miss_count").and_then(Value::as_u64).is_some()
                        && hook.get("reason").is_none(),
                    "invalid current hook fields"
                );
            }
        }
        let live = drama["directions"].as_array().unwrap().iter();
        let ended = drama["ended"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["direction"]);
        for direction in live.chain(ended) {
            anyhow::ensure!(
                direction.get("opening").is_none(),
                "retired direction opening"
            );
        }
        anyhow::ensure!(
            creative.get("payoff_opening").is_none(),
            "retired payoff_opening"
        );
        if let Some(selected) = creative.get("selected_payoff").filter(|v| !v.is_null()) {
            let id = selected
                .as_str()
                .filter(|id| !id.trim().is_empty())
                .ok_or_else(|| anyhow::anyhow!("invalid selected_payoff"))?;
            let mut matches = creative["hooks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|hook| hook["id"].as_str() == Some(id));
            anyhow::ensure!(
                matches.next().is_some_and(|hook| hook["status"] == "ready")
                    && matches.next().is_none(),
                "selected_payoff must refer to one ready hook"
            );
        }
        validate_comedy_state(creative)?;
        validate_environment_state(creative)?;
        if let Some(rejections) = creative
            .get("proposal_rejections")
            .and_then(Value::as_array)
        {
            for record in rejections {
                if let Some(orig) = record.get("original") {
                    let content = &orig["content"];
                    if matches!(
                        orig.get("kind").and_then(Value::as_str),
                        Some("opening" | "reactive_comedy" | "comedy_escalation")
                    ) {
                        validate_current_comedy_opening(content)?;
                    } else if orig.get("kind").and_then(Value::as_str) == Some("payoff") {
                        if content["source"] == "writer" {
                            anyhow::ensure!(
                                content.as_object().is_some_and(|o| o.len() == 1),
                                "unexpected writer payoff rejection fields"
                            );
                        } else {
                            validate_payoff_cue(content, true)?;
                        }
                    } else if orig.get("kind").and_then(Value::as_str) == Some("setup") {
                        anyhow::bail!("legacy setup proposal rejection must be migrated away");
                    }
                }
            }
        }
        for turn in activities["turns"].as_array().unwrap() {
            anyhow::ensure!(turn["turn"].as_u64().is_some(), "invalid activity turn");
            for field in ["activities", "scenes"] {
                for activity in turn[field]
                    .as_array()
                    .ok_or_else(|| anyhow::anyhow!("invalid activity batch"))?
                {
                    validate_activity(activity)?;
                }
            }
        }
    }
    Ok(())
}

fn validate_eligibility(value: &Value) -> anyhow::Result<()> {
    let row = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("invalid eligibility"))?;
    anyhow::ensure!(
        row.keys().all(|k| matches!(
            k.as_str(),
            "actor" | "available" | "exclusions" | "active_facets" | "present"
        )),
        "unknown eligibility field"
    );
    anyhow::ensure!(
        value["actor"].is_string()
            && value["available"].is_boolean()
            && value.get("present").is_none_or(Value::is_boolean),
        "invalid eligibility fields"
    );
    for exclusion in value["exclusions"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("invalid exclusions"))?
    {
        anyhow::ensure!(
            exclusion["facet_id"].is_string() && exclusion["reason"].is_string(),
            "invalid exclusion"
        );
    }
    for facet in value["active_facets"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("invalid active facets"))?
    {
        anyhow::ensure!(
            facet["facet_id"].is_string() && facet["evidence"].is_array(),
            "invalid active facet"
        );
    }
    Ok(())
}
fn validate_direction(value: &Value) -> anyhow::Result<()> {
    let core = &value["direction"];
    anyhow::ensure!(
        core["id"].is_string()
            && core["created_at"].is_string()
            && core["created_turn"].as_u64().is_some()
            && core["reason"].is_string(),
        "invalid direction fields"
    );
    anyhow::ensure!(
        matches!(
            core["status"].as_str(),
            Some("pending" | "active" | "paused" | "waiting" | "completed" | "interrupted")
        ),
        "invalid direction status"
    );
    for evidence in core["evidence"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("invalid direction evidence"))?
    {
        anyhow::ensure!(
            evidence["actor"].is_string()
                && evidence["facet_id"].is_string()
                && evidence["realized"].is_boolean()
                && (evidence["turn"].is_null() || evidence["turn"].as_u64().is_some()),
            "invalid evidence"
        );
    }
    for selection in core["selections"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("invalid selections"))?
    {
        let facet = &selection["facet"];
        anyhow::ensure!(
            selection["actor"].is_string()
                && facet["id"].is_string()
                && facet["description"].is_string()
                && facet["characters"]
                    .as_array()
                    .is_some_and(|a| a.iter().all(Value::is_string))
                && facet["impact"].is_string(),
            "invalid selected facet"
        );
        let realization = &selection["realization"];
        anyhow::ensure!(
            realization["scale"].is_string()
                && realization["required"].is_boolean()
                && realization["player_dependent"].is_boolean(),
            "invalid realization"
        );
        let solo = realization["relation"].is_null()
            && realization["counterpart"].is_null()
            && realization["required"] == false
            && realization["player_dependent"] == false;
        anyhow::ensure!(
            solo || (realization["relation"].is_string()
                && realization["counterpart"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty())),
            "invalid counterpart relation"
        );
    }
    Ok(())
}
