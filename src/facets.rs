//! Character-facet planning, sampling and append-only opportunity accounting.
use crate::{
    Error, Result,
    runtime_types::{
        DirectorDecision, DirectorKind, DirectorOutcome, DirectorResolution, DirectorResult,
        DirectorVisibility, SocialDecisionMetadata, SocialProposalStatus,
    },
};
use rand::Rng;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FacetDefinition {
    pub id: String,
    pub character: String,
    pub direction: String,
    pub basis_condition: String,
    pub requires_trigger: bool,
    pub semantic_boundary: String,
}

pub fn catalog() -> Vec<FacetDefinition> {
    serde_json::from_str(include_str!("../prompts/director-facet-catalog.json"))
        .expect("bundled facet catalog must be valid")
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FacetStatus {
    Ready,
    NoOpportunity,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FacetCandidate {
    pub id: String,
    pub rating: u8,
    pub goal: String,
    #[serde(default)]
    pub need_stance: String,
    #[serde(default)]
    pub other_stance: String,
    pub action: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FacetPlan {
    pub status: FacetStatus,
    pub focus_character: String,
    pub focus_reason: String,
    pub locked_facts: Vec<String>,
    pub directions: Vec<FacetCandidate>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FacetPlanWire {
    pub status: FacetStatus,
    pub focus_character: String,
    pub focus_reason: String,
    pub locked_facts: Vec<String>,
    pub directions: Vec<FacetCandidateWire>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FacetCandidateWire {
    Available(AvailableFacet),
    Unavailable(UnavailableFacet),
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AvailableFacet {
    pub id: String,
    #[schemars(range(min = 1, max = 5))]
    pub rating: u8,
    #[schemars(length(min = 1))]
    pub goal: String,
    #[schemars(length(min = 1))]
    pub need_stance: String,
    #[schemars(length(min = 1))]
    pub other_stance: String,
    #[schemars(length(min = 1))]
    pub action: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnavailableFacet {
    pub id: String,
    #[schemars(range(min = 0, max = 0))]
    pub rating: u8,
    #[schemars(length(min = 1))]
    pub reason: String,
}

impl FacetPlanWire {
    pub fn into_plan(self) -> Result<FacetPlan> {
        let mut directions = Vec::new();
        for d in self.directions {
            directions.push(match d {
                FacetCandidateWire::Available(d) if (1..=5).contains(&d.rating) => FacetCandidate {
                    id: d.id,
                    rating: d.rating,
                    goal: d.goal,
                    need_stance: d.need_stance,
                    other_stance: d.other_stance,
                    action: d.action,
                    reason: String::new(),
                },
                FacetCandidateWire::Unavailable(d) if d.rating == 0 => FacetCandidate {
                    id: d.id,
                    rating: 0,
                    goal: String::new(),
                    need_stance: String::new(),
                    other_stance: String::new(),
                    action: String::new(),
                    reason: d.reason,
                },
                _ => {
                    return Err(Error::InvalidModelOutput(
                        "facet wire rating does not match its branch".into(),
                    ));
                }
            });
        }
        let plan = FacetPlan {
            status: self.status,
            focus_character: self.focus_character,
            focus_reason: self.focus_reason,
            locked_facts: self.locked_facts,
            directions,
        };
        // The orchestrator records this output before validating the full plan.
        // Keep invalid semantic output available for diagnosis, not just its error.
        Ok(plan)
    }
}

impl FacetPlan {
    pub fn none(reason: &str) -> Self {
        Self {
            status: FacetStatus::NoOpportunity,
            focus_character: String::new(),
            focus_reason: reason.into(),
            locked_facts: Vec::new(),
            directions: Vec::new(),
        }
    }
    pub fn validate(&mut self) -> Result<()> {
        // Display-name variation must not change stable catalog identifiers.
        if self.focus_character == "水无月时雨" {
            self.focus_character = "时雨".into();
        }
        for d in &mut self.directions {
            if let Some(suffix) = d.id.strip_prefix("水无月时雨.") {
                d.id = format!("时雨.{suffix}");
            }
        }
        if self.status == FacetStatus::NoOpportunity {
            if !self.focus_character.is_empty()
                || !self.directions.is_empty()
                || self.focus_reason.trim().is_empty()
            {
                return Err(Error::InvalidModelOutput(
                    "invalid no_opportunity facet plan".into(),
                ));
            }
            return Ok(());
        }
        let expected = catalog()
            .into_iter()
            .filter(|d| d.character == self.focus_character)
            .map(|d| d.id)
            .collect::<BTreeSet<_>>();
        let actual = self
            .directions
            .iter()
            .map(|d| d.id.clone())
            .collect::<BTreeSet<_>>();
        if expected.is_empty() || expected != actual || actual.len() != self.directions.len() {
            return Err(Error::InvalidModelOutput(
                "facet plan must cover the focus character's complete catalog exactly once".into(),
            ));
        }
        for d in &self.directions {
            if d.rating > 5
                || (d.rating > 0) == d.goal.trim().is_empty()
                || (d.rating > 0) == d.need_stance.trim().is_empty()
                || (d.rating > 0) == d.other_stance.trim().is_empty()
                || (d.rating > 0) == d.action.trim().is_empty()
                || (d.rating == 0 && d.reason.trim().is_empty())
            {
                return Err(Error::InvalidModelOutput(format!(
                    "invalid facet rating/action: {} (rating={}, goal_empty={}, need_stance_empty={}, other_stance_empty={}, action_empty={}, reason_empty={})",
                    d.id,
                    d.rating,
                    d.goal.trim().is_empty(),
                    d.need_stance.trim().is_empty(),
                    d.other_stance.trim().is_empty(),
                    d.action.trim().is_empty(),
                    d.reason.trim().is_empty()
                )));
            }
        }
        if !self.directions.iter().any(|d| d.rating > 0) {
            return Err(Error::InvalidModelOutput(
                "ready facet plan has no eligible direction".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FacetWeight {
    pub id: String,
    pub rating: u8,
    pub misses_before: u32,
    pub base_weight: u32,
    pub effective_weight: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FacetMetadata {
    #[serde(default)]
    pub interaction: Option<crate::interactions::InteractionSelection>,
    pub plan: FacetPlan,
    pub selected: FacetCandidate,
    pub definition: FacetDefinition,
    pub weights: Vec<FacetWeight>,
    pub raw_roll: u32,
    pub total_weight: u32,
    pub performed_directions: Vec<String>,
    pub misses_after: BTreeMap<String, u32>,
}

pub fn weights(plan: &FacetPlan, state: &BTreeMap<String, u32>, cap: u32) -> Vec<FacetWeight> {
    plan.directions
        .iter()
        .map(|d| {
            let misses = state.get(&d.id).copied().unwrap_or(0).min(cap);
            let base = if d.rating == 0 {
                0
            } else {
                1u32 << (d.rating - 1)
            };
            FacetWeight {
                id: d.id.clone(),
                rating: d.rating,
                misses_before: misses,
                base_weight: base,
                effective_weight: base * (1 + misses),
            }
        })
        .collect()
}

pub fn roll(
    plan: FacetPlan,
    state: &BTreeMap<String, u32>,
    cap: u32,
    session: &str,
    request: &str,
    attempt: &str,
) -> Option<DirectorDecision> {
    roll_with_rng(
        plan,
        state,
        cap,
        session,
        request,
        attempt,
        &mut rand::rng(),
    )
}

#[allow(clippy::too_many_arguments)]
fn roll_with_rng(
    plan: FacetPlan,
    state: &BTreeMap<String, u32>,
    cap: u32,
    session: &str,
    request: &str,
    attempt: &str,
    rng: &mut impl Rng,
) -> Option<DirectorDecision> {
    if plan.status == FacetStatus::NoOpportunity {
        return None;
    }
    let weights = weights(&plan, state, cap);
    let total_weight = weights.iter().map(|w| w.effective_weight).sum();
    let raw_roll = rng.random_range(0..total_weight);
    let mut cursor = raw_roll;
    let selected = plan
        .directions
        .iter()
        .zip(&weights)
        .find_map(|(d, w)| {
            if cursor < w.effective_weight {
                Some(d.clone())
            } else {
                cursor -= w.effective_weight;
                None
            }
        })
        .expect("nonzero validated pool");
    let definition = catalog().into_iter().find(|d| d.id == selected.id).unwrap();
    let mut result = DirectorResult::no_roll("人物侧面：基础适配×可用机会补偿");
    result.outcome = DirectorOutcome::Roll;
    result.kind = DirectorKind::RelationshipInitiative;
    result.resolution = DirectorResolution::WeightedChoice;
    result.question = format!("{} 本轮采用哪个人物方向？", plan.focus_character);
    result.visibility = DirectorVisibility::PublicImmediately;
    result.reveal_condition = "immediate".into();
    result.social_metadata = Some(SocialDecisionMetadata {
        proposal_status: SocialProposalStatus::Propose,
        selected_beat: None,
        hazard_before: 0,
        hazard_after: 0,
        roll_trace: Vec::new(),
        facet: Some(FacetMetadata {
            interaction: None,
            plan,
            selected: selected.clone(),
            definition,
            weights,
            raw_roll,
            total_weight,
            performed_directions: Vec::new(),
            misses_after: BTreeMap::new(),
        }),
    });
    Some(DirectorDecision {
        id: uuid::Uuid::now_v7().to_string(),
        session_id: session.into(),
        request_id: request.into(),
        attempt_id: attempt.into(),
        linked_turn_id: None,
        raw_roll: Some(raw_roll),
        selected_option_id: Some(selected.id),
        selected_fact: Some(format!(
            "目的：{}；自身态度：{}；待人态度：{}；行动：{}",
            selected.goal, selected.need_stance, selected.other_stance, selected.action
        )),
        result,
    })
}

pub fn metadata(decision: &DirectorDecision) -> Option<&FacetMetadata> {
    decision.result.social_metadata.as_ref()?.facet.as_ref()
}

/// Only called after the final text has passed audits/verification, before atomic commit.
pub fn observation_misses_after(
    state: &BTreeMap<String, u32>,
    performed: &[String],
    cap: u32,
) -> Result<BTreeMap<String, u32>> {
    validate_observations(performed)?;
    Ok(performed
        .iter()
        .map(|id| (id.clone(), state.get(id).copied().unwrap_or(0).min(cap) / 2))
        .collect())
}

pub fn finalize(
    decision: &mut DirectorDecision,
    performed: &[String],
    cap: u32,
    state: &BTreeMap<String, u32>,
) -> Result<()> {
    let Some(meta) = decision
        .result
        .social_metadata
        .as_mut()
        .and_then(|m| m.facet.as_mut())
    else {
        return Ok(());
    };
    validate_observations(performed)?;
    meta.performed_directions = performed
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    meta.misses_after = meta
        .weights
        .iter()
        .map(|w| {
            let misses = if performed.contains(&w.id) {
                w.misses_before / 2
            } else if w.rating > 0 {
                w.misses_before.saturating_add(1).min(cap)
            } else {
                w.misses_before
            };
            (w.id.clone(), misses)
        })
        .collect();
    meta.misses_after
        .extend(observation_misses_after(state, performed, cap)?);
    // A sampled opportunity is not a historical fact if Writer did not take it.
    // Keep the decision and compensation trace, but exclude it from fact loading.
    if !performed.contains(&meta.selected.id) {
        decision.selected_fact = None;
    }
    Ok(())
}

pub fn validate_observations(performed: &[String]) -> Result<()> {
    let known: BTreeSet<_> = catalog().into_iter().map(|d| d.id).collect();
    if performed.iter().any(|id| !known.contains(id)) {
        return Err(Error::InvalidModelOutput(
            "unknown performed direction ID".into(),
        ));
    }
    Ok(())
}

/// Only a catalog prefilter: mention does not imply actual performance or presence.
/// Include every direction of mentioned characters, even if the planner rated it zero.
pub fn observation_input(
    decisions: &[DirectorDecision],
    narrative: &str,
    provisional: bool,
) -> String {
    let selected = decisions.iter().find(|d| metadata(d).is_some());
    let focus = selected
        .and_then(metadata)
        .map(|m| m.plan.focus_character.as_str());
    let definitions: Vec<_> = catalog()
        .into_iter()
        .filter(|d| Some(d.character.as_str()) == focus || narrative.contains(&d.character))
        .collect();
    let mut value = selected
        .and_then(packet)
        .unwrap_or_else(|| serde_json::json!({}));
    value["observation_catalog"] = serde_json::to_value(definitions).expect("catalog serializes");
    let heading = if selected.is_none() {
        "## 本轮自然表现观察目录（无选中方向）"
    } else if provisional {
        "## Provisional 人物方向选择包"
    } else {
        "## 已接受的人物方向选择与观察目录"
    };
    format!("\n\n{heading}\n{value}")
}

pub fn packet(decision: &DirectorDecision) -> Option<serde_json::Value> {
    let m = metadata(decision)?;
    Some(
        serde_json::json!({"decision_id": decision.id, "lane": "social",
        "selected_direction": m.selected.id, "definition": m.definition,
        "goal": m.selected.goal, "need_stance": m.selected.need_stance,
        "other_stance": m.selected.other_stance, "action": m.selected.action,
        "locked_facts": m.plan.locked_facts,
        "selected_interaction": m.interaction.as_ref().map(crate::interactions::InteractionSelection::packet),
        "observation_catalog": catalog().into_iter().filter(|d| m.plan.directions.iter().any(|c| c.id == d.id && c.rating > 0)).collect::<Vec<_>>() }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    fn plan() -> FacetPlan {
        FacetPlan {
            status: FacetStatus::Ready,
            focus_character: "香草".into(),
            focus_reason: "test".into(),
            locked_facts: Vec::new(),
            directions: catalog()
                .into_iter()
                .filter(|d| d.character == "香草")
                .map(|d| {
                    let rating = match d.id.as_str() {
                        "香草.curiosity" => 1,
                        "香草.dry_humor" => 5,
                        _ => 0,
                    };
                    FacetCandidate {
                        id: d.id,
                        rating,
                        goal: if rating > 0 {
                            "goal".into()
                        } else {
                            String::new()
                        },
                        need_stance: if rating > 0 {
                            "self".into()
                        } else {
                            String::new()
                        },
                        other_stance: if rating > 0 {
                            "other".into()
                        } else {
                            String::new()
                        },
                        action: if rating > 0 {
                            "action".into()
                        } else {
                            String::new()
                        },
                        reason: "test".into(),
                    }
                })
                .collect(),
        }
    }
    #[test]
    fn compact_wire_preserves_candidates_and_validates_branches() {
        let original = plan();
        let mut value = serde_json::to_value(&original).unwrap();
        for d in value["directions"].as_array_mut().unwrap() {
            let positive = d["rating"].as_u64().unwrap() > 0;
            let obj = d.as_object_mut().unwrap();
            if positive {
                obj.remove("reason");
            } else {
                obj.remove("goal");
                obj.remove("need_stance");
                obj.remove("other_stance");
                obj.remove("action");
            }
        }
        let converted = serde_json::from_value::<FacetPlanWire>(value.clone())
            .unwrap()
            .into_plan()
            .unwrap();
        for (old, new) in original.directions.iter().zip(&converted.directions) {
            assert_eq!(
                (
                    &old.id,
                    old.rating,
                    &old.goal,
                    &old.need_stance,
                    &old.other_stance,
                    &old.action
                ),
                (
                    &new.id,
                    new.rating,
                    &new.goal,
                    &new.need_stance,
                    &new.other_stance,
                    &new.action
                )
            );
            assert_eq!(new.reason, if new.rating > 0 { "" } else { "test" });
        }
        let zero = value["directions"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|d| d["rating"] == 0)
            .unwrap();
        zero["rating"] = 1.into();
        assert!(
            serde_json::from_value::<FacetPlanWire>(value)
                .unwrap()
                .into_plan()
                .is_err()
        );
        assert!(
            serde_json::from_value::<FacetPlan>(serde_json::to_value(original).unwrap()).is_ok()
        );
        let schema = serde_json::to_value(schemars::schema_for!(FacetPlanWire)).unwrap();
        let positive = &schema["$defs"]["AvailableFacet"];
        let zero = &schema["$defs"]["UnavailableFacet"];
        assert!(positive["properties"].get("reason").is_none());
        assert_eq!(positive["properties"]["rating"]["minimum"], 1);
        assert_eq!(positive["properties"]["rating"]["maximum"], 5);
        assert_eq!(positive["properties"]["goal"]["minLength"], 1);
        assert_eq!(positive["properties"]["need_stance"]["minLength"], 1);
        assert_eq!(positive["properties"]["other_stance"]["minLength"], 1);
        assert_eq!(positive["properties"]["action"]["minLength"], 1);
        assert!(zero["properties"].get("goal").is_none());
        assert!(zero["properties"].get("need_stance").is_none());
        assert!(zero["properties"].get("other_stance").is_none());
        assert!(zero["properties"].get("action").is_none());
        assert_eq!(zero["properties"]["rating"]["maximum"], 0);
        assert_eq!(zero["properties"]["reason"]["minLength"], 1);
    }

    #[test]
    fn empty_wire_content_survives_conversion_but_fails_full_validation() {
        for (rating, field) in [
            (1, "goal"),
            (1, "need_stance"),
            (1, "other_stance"),
            (1, "action"),
            (0, "reason"),
        ] {
            let mut candidate = if rating > 0 {
                serde_json::json!({"id":"香草.curiosity", "rating":rating, "goal":"want", "need_stance":"self", "other_stance":"other", "action":"act"})
            } else {
                serde_json::json!({"id":"香草.curiosity", "rating":0, "reason":"unavailable"})
            };
            candidate[field] = serde_json::json!(" ");
            let wire = FacetPlanWire {
                status: FacetStatus::Ready,
                focus_character: "香草".into(),
                focus_reason: "test".into(),
                locked_facts: vec![],
                directions: vec![serde_json::from_value(candidate).unwrap()],
            };
            let bad = wire.into_plan().unwrap().directions.remove(0);
            let mut full = plan();
            let slot = full.directions.iter_mut().find(|d| d.id == bad.id).unwrap();
            *slot = bad;
            let error = full.validate().unwrap_err().to_string();
            assert!(error.contains(&format!("{field}_empty=true")), "{error}");
        }
    }

    #[test]
    fn catalog_complete_aliases_and_coverage() {
        let c = catalog();
        assert_eq!(
            c.len(),
            c.iter().map(|d| &d.id).collect::<BTreeSet<_>>().len()
        );
        assert!(!c.iter().any(|d| d.id.starts_with("时雨.cat_")));
        let mut p = plan();
        p.validate().unwrap();
        p.directions.pop();
        assert!(p.validate().is_err());
        let mut alias = FacetPlan {
            status: FacetStatus::Ready,
            focus_character: "水无月时雨".into(),
            focus_reason: "在场".into(),
            locked_facts: Vec::new(),
            directions: catalog()
                .into_iter()
                .filter(|d| d.character == "时雨")
                .map(|d| FacetCandidate {
                    id: d.id.replace("时雨.", "水无月时雨."),
                    rating: 1,
                    goal: "want".into(),
                    need_stance: "self".into(),
                    other_stance: "other".into(),
                    action: "act".into(),
                    reason: "test".into(),
                })
                .collect(),
        };
        alias.validate().unwrap();
        assert_eq!(alias.focus_character, "时雨");
        assert!(alias.directions.iter().all(|d| d.id.starts_with("时雨.")));
        let mut p = FacetPlan::none("none");
        p.validate().unwrap();
        p.focus_character = "香草".into();
        assert!(p.validate().is_err());
    }
    #[test]
    fn opportunity_compensation_freeze_cap_and_natural_reset() {
        let mut p = plan();
        p.validate().unwrap();
        let state = BTreeMap::from([("香草.curiosity".into(), 15), ("香草.cat_touch".into(), 7)]);
        let ws = weights(&p, &state, 15);
        assert_eq!(
            ws.iter()
                .find(|w| w.id == "香草.curiosity")
                .unwrap()
                .effective_weight,
            16
        );
        let mut d = roll(p, &state, 15, "s", "r", "a").unwrap();
        assert!(finalize(&mut d, &["unknown.facet".into()], 15, &state).is_err());
        let both = vec!["香草.curiosity".into(), "香草.dry_humor".into()];
        finalize(&mut d, &both, 15, &state).unwrap();
        let m = metadata(&d).unwrap();
        assert_eq!(m.misses_after["香草.curiosity"], 7);
        assert_eq!(m.misses_after["香草.dry_humor"], 0);
        assert_eq!(m.misses_after["香草.cat_touch"], 7);
        let mut d = roll(plan(), &state, 15, "s", "r", "a").unwrap();
        let selected = metadata(&d).unwrap().selected.id.clone();
        finalize(&mut d, std::slice::from_ref(&selected), 15, &state).unwrap();
        for w in &metadata(&d).unwrap().weights {
            let after = metadata(&d).unwrap().misses_after[&w.id];
            assert_eq!(
                after,
                if w.id == selected {
                    w.misses_before / 2
                } else if w.rating > 0 {
                    (w.misses_before + 1).min(15)
                } else {
                    w.misses_before
                }
            );
        }
    }
    #[test]
    fn natural_observations_halve_nonfocus_and_zero_rated_directions_only() {
        let state = BTreeMap::from([("巧克力.cat_play".into(), 9), ("香草.cat_touch".into(), 7)]);
        let mut d = roll(plan(), &state, 15, "s", "r", "a").unwrap();
        finalize(
            &mut d,
            &["巧克力.cat_play".into(), "香草.cat_touch".into()],
            15,
            &state,
        )
        .unwrap();
        let m = metadata(&d).unwrap();
        assert_eq!(m.misses_after["巧克力.cat_play"], 4);
        assert_eq!(m.misses_after["香草.cat_touch"], 3);
        assert_eq!(m.misses_after["香草.curiosity"], 1);
        assert!(!m.misses_after.contains_key("巧克力.cat_food"));
        let input = observation_input(&[d], "巧克力：抓到了！", true);
        assert!(input.contains("巧克力.cat_play"));
        assert!(input.contains("香草.cat_touch"));
        assert!(!input.contains("枫.own_preference"));
        let input = observation_input(&[], "红豆：我想先吃这个。", true);
        assert!(input.contains("红豆.own_preference"));
        assert!(!input.contains("selected_direction"));
    }

    #[test]
    fn default_cap_and_observation_decay_are_bounded() {
        let mut state = BTreeMap::from([("香草.curiosity".into(), 15)]);
        let ids = vec!["香草.curiosity".into(), "香草.curiosity".into()];
        assert_eq!(
            weights(&plan(), &state, 7)
                .iter()
                .find(|w| w.id == ids[0])
                .unwrap()
                .effective_weight,
            8
        );
        for expected in [3, 1, 0, 0] {
            state.extend(observation_misses_after(&state, &ids, 7).unwrap());
            assert_eq!(state[&ids[0]], expected);
        }
    }

    #[test]
    fn omitted_selection_commits_misses_without_historical_fact() {
        let mut d = roll(plan(), &BTreeMap::new(), 15, "s", "r", "a").unwrap();
        let selected = metadata(&d).unwrap().selected.id.clone();
        finalize(&mut d, &[], 15, &BTreeMap::new()).unwrap();
        assert!(d.selected_fact.is_none());
        assert!(d.selected_option_id.is_some());
        let m = metadata(&d).unwrap();
        assert!(m.performed_directions.is_empty());
        assert_eq!(m.misses_after[&selected], 1);
    }
    #[test]
    fn seeded_sampling_matches_compensated_weights_and_never_selects_zero() {
        let p = plan();
        let mut rng = rand::rngs::StdRng::seed_from_u64(20_260_919);
        for (misses, expected) in [(0, 1.0 / 17.0), (15, 0.5)] {
            let state = BTreeMap::from([("香草.curiosity".into(), misses)]);
            let mut count = 0;
            for _ in 0..4000 {
                let d = roll_with_rng(p.clone(), &state, 15, "s", "r", "a", &mut rng).unwrap();
                let m = metadata(&d).unwrap();
                assert!(m.selected.rating > 0);
                assert!(m.raw_roll < m.total_weight);
                count += u32::from(m.selected.id == "香草.curiosity");
            }
            assert!((f64::from(count) / 4000.0 - expected).abs() < 0.03);
        }
    }
    #[test]
    fn legacy_metadata_and_selection_packet_omit_unselected_proposals() {
        let legacy: SocialDecisionMetadata = serde_json::from_value(serde_json::json!({
            "proposal_status":"no_opportunity", "selected_beat":null, "roll_trace":[], "hazard_before":0,"hazard_after":0
        })).unwrap();
        assert!(legacy.facet.is_none());
        let d = roll(plan(), &BTreeMap::new(), 15, "s", "r", "a").unwrap();
        let packet = packet(&d).unwrap();
        assert!(packet.get("weights").is_none());
        assert!(packet.get("directions").is_none());
        assert!(packet.get("observation_catalog").is_some());
        assert_eq!(
            packet["need_stance"],
            metadata(&d).unwrap().selected.need_stance
        );
        assert_eq!(
            packet["other_stance"],
            metadata(&d).unwrap().selected.other_stance
        );
        let old: FacetCandidate = serde_json::from_value(serde_json::json!({
            "id":"香草.curiosity", "rating":1, "goal":"ask", "action":"question", "reason":""
        }))
        .unwrap();
        assert!(old.need_stance.is_empty() && old.other_stance.is_empty());
    }
}
