//! Independent, one-turn relationship interpretations and their prose-based opportunity counters.
use super::characterization::Candidate;
use crate::components::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub enabled: bool,
    pub base_probability: f64,
    pub missed_probability_step: f64,
    pub groups: Vec<Group>,
    /// Loaded from this function's explicitly selected candidate catalog.
    pub candidates: Vec<Candidate>,
    pub writer_contract: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub actor: String,
    pub counterpart: String,
    /// The actual prose realization that resets this group's accumulated opportunities.
    pub definition: String,
    pub candidate_ids: Vec<String>,
}

impl Config {
    pub(crate) fn validate_probabilities(
        base_probability: f64,
        missed_probability_step: f64,
    ) -> Result<()> {
        if !base_probability.is_finite() || !(0.0..=1.0).contains(&base_probability) {
            return Err(configuration(
                "base_probability must be finite and between zero and one",
            ));
        }
        if !missed_probability_step.is_finite()
            || !(0.0..=1.0).contains(&missed_probability_step)
        {
            return Err(configuration(
                "missed_probability_step must be finite and between zero and one",
            ));
        }
        Ok(())
    }

    pub(crate) fn validate(&self, catalog: &[Candidate]) -> Result<()> {
        Self::validate_probabilities(self.base_probability, self.missed_probability_step)?;
        if !self.enabled {
            return Ok(());
        }
        if self.writer_contract.trim().is_empty() {
            return Err(configuration(
                "writer_contract must not be empty when enabled",
            ));
        }
        if self.groups.is_empty() {
            return Err(configuration("groups must not be empty when enabled"));
        }
        let mut candidates = BTreeMap::new();
        for candidate in catalog {
            if candidate.id.trim().is_empty() {
                return Err(configuration("candidate.id must not be empty"));
            }
            if candidates.insert(&candidate.id, candidate).is_some() {
                return Err(configuration(&format!(
                    "duplicate candidate.id {}",
                    candidate.id
                )));
            }
            for (field, value) in [
                ("actor", &candidate.actor),
                ("counterpart", &candidate.counterpart),
                ("characterization", &candidate.characterization),
                ("prerequisite", &candidate.prerequisite),
            ] {
                if value.trim().is_empty() {
                    return Err(configuration(&format!(
                        "candidate {}.{field} must not be empty",
                        candidate.id
                    )));
                }
            }
            if candidate.actor == candidate.counterpart {
                return Err(configuration(&format!(
                    "candidate {}.actor must differ from counterpart",
                    candidate.id
                )));
            }
        }
        let mut groups = BTreeSet::new();
        let mut assigned = BTreeMap::new();
        for group in &self.groups {
            if group.id.trim().is_empty() {
                return Err(configuration("group.id must not be empty"));
            }
            if !groups.insert(&group.id) {
                return Err(configuration(&format!("duplicate group.id {}", group.id)));
            }
            for (field, value) in [
                ("actor", &group.actor),
                ("counterpart", &group.counterpart),
                ("definition", &group.definition),
            ] {
                if value.trim().is_empty() {
                    return Err(configuration(&format!(
                        "group {}.{field} must not be empty",
                        group.id
                    )));
                }
            }
            if group.actor == group.counterpart || group.candidate_ids.is_empty() {
                return Err(configuration(&format!(
                    "group {} needs distinct actor/counterpart and nonempty candidate_ids",
                    group.id
                )));
            }
            for id in &group.candidate_ids {
                let Some(candidate) = candidates.get(id) else {
                    return Err(configuration(&format!(
                        "group {}.candidate_ids references unknown candidate {id}",
                        group.id
                    )));
                };
                if let Some(previous) = assigned.insert(id, &group.id) {
                    return Err(configuration(&format!(
                        "candidate {id} appears more than once across groups {previous} and {}",
                        group.id
                    )));
                }
                if candidate.actor != group.actor || candidate.counterpart != group.counterpart {
                    return Err(configuration(&format!(
                        "group {} candidate {id} must match the group's actor/counterpart",
                        group.id
                    )));
                }
            }
        }
        Ok(())
    }

    fn group(&self, id: &str) -> Option<&Group> {
        self.groups.iter().find(|group| group.id == id)
    }

    fn probability(&self, missed: usize) -> f64 {
        #[allow(
            clippy::cast_precision_loss,
            reason = "the integer counter is preserved; only the continuous probability is rounded to f64"
        )]
        let missed = missed as f64;
        // A probability naturally saturates at one; the opportunity counter itself is uncapped.
        (self.base_probability + self.missed_probability_step * missed).min(1.0)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GroupState {
    pub missed_opportunities: usize,
    pub evidence_through: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// Last committed prose turn completely checked by this function's recognition.
    pub through: usize,
    /// The future/current submission turn whose scheduling was last advanced.
    pub last_advanced_turn: usize,
    pub groups: BTreeMap<String, GroupState>,
    pub choice: Option<Choice>,
    pub trace: Option<Trace>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub group_id: String,
    pub turns: Vec<usize>,
}

/// The aggregate filters these opportunities by presence, character policy and ordinary assignments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opportunity {
    pub group_id: String,
    pub candidate_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub turn: usize,
    pub group_id: String,
    pub actor: String,
    pub counterpart: String,
    pub candidate_id: String,
    pub characterization: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GroupTrace {
    pub group_id: String,
    pub candidate_ids: Vec<String>,
    pub missed_before: usize,
    pub missed_after: usize,
    pub probability: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub turn: usize,
    pub groups: Vec<GroupTrace>,
    pub selected_group: Option<String>,
    pub group_roll: Option<u64>,
    pub trigger_roll: Option<f64>,
    pub candidate_roll: Option<u64>,
    pub chosen_candidate: Option<String>,
}

// Attempt-only metadata. Historical attempts only contain the flattened draw.
#[derive(Debug, Serialize, Deserialize)]
pub struct DrawDiagnostic {
    pub gate: Option<CharacterGate>,
    #[serde(flatten)]
    pub trace: Trace,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CharacterGate {
    pub probability: f64,
    pub roll: f64,
    pub allowed: bool,
    pub time_jump: bool,
    pub recognized_groups: usize,
}

impl State {
    /// Consume newly checked prose using the static configuration proof owned by `CheckedPlanningConfig`.
    /// Selecting a direction never calls this reset.
    pub(in crate::components::planning) fn observe(
        &mut self,
        config: &Config,
        observations: &[Observation],
        through: usize,
    ) -> Result<()> {
        if through < self.through {
            return Err(invalid("prose recognition cannot move backwards"));
        }
        let mut seen = BTreeSet::new();
        for observation in observations {
            if config.group(&observation.group_id).is_none()
                || !seen.insert(&observation.group_id)
                || observation.turns.is_empty()
            {
                return Err(invalid(
                    "realization groups must be known, unique and cite prose",
                ));
            }
            let mut turns = BTreeSet::new();
            if observation
                .turns
                .iter()
                .any(|turn| *turn <= self.through || *turn > through || !turns.insert(*turn))
            {
                return Err(invalid(
                    "realization evidence must cite unique newly checked turns",
                ));
            }
        }
        let mut next = self.clone();
        for observation in observations {
            let group = next.groups.entry(observation.group_id.clone()).or_default();
            group.missed_opportunities = 0;
            group.evidence_through = *observation.turns.iter().max().unwrap();
        }
        next.through = through;
        *self = next;
        Ok(())
    }

    /// Advance once per submission turn using `CheckedPlanningConfig`'s static configuration proof.
    /// Opportunity membership and boundary freshness are still checked at this dynamic boundary.
    pub(in crate::components::planning) fn advance(
        &mut self,
        config: &Config,
        catalog: &[Candidate],
        opportunities: &[Opportunity],
        turn: usize,
        seed: &str,
    ) -> Result<()> {
        if turn <= self.last_advanced_turn || turn <= self.through {
            return Err(invalid(
                "relationship scheduling requires a fresh submission turn",
            ));
        }
        let pools = checked_pools(config, catalog, opportunities)?;
        let mut next = self.clone();
        next.choice = None;
        let mut trace = Trace {
            turn,
            groups: Vec::new(),
            selected_group: None,
            group_roll: None,
            trigger_roll: None,
            candidate_roll: None,
            chosen_candidate: None,
        };
        if config.enabled {
            for (id, candidates) in &pools {
                let group = next.groups.entry((*id).to_owned()).or_default();
                let missed_before = group.missed_opportunities;
                group.missed_opportunities = missed_before
                    .checked_add(1)
                    .ok_or_else(|| invalid("opportunity counter overflow"))?;
                trace.groups.push(GroupTrace {
                    group_id: (*id).to_owned(),
                    candidate_ids: candidates.iter().map(|c| c.id.clone()).collect(),
                    missed_before,
                    missed_after: group.missed_opportunities,
                    probability: config.probability(missed_before),
                });
            }
            if !pools.is_empty() {
                let (index, roll) =
                    super::drama::pick(seed, "relationship-group", &vec![1; pools.len()]);
                let (id, candidates) = pools.iter().nth(index).unwrap();
                trace.selected_group = Some((*id).to_string());
                trace.group_roll = Some(roll);
                let probability = trace.groups[index].probability;
                let trigger_roll =
                    super::drama::roll_f64(seed, &format!("relationship-trigger-{id}"));
                trace.trigger_roll = Some(trigger_roll);
                if trigger_roll < probability {
                    let (index, candidate_roll) = super::drama::pick(
                        seed,
                        &format!("relationship-candidate-{id}"),
                        &candidates
                            .iter()
                            .map(|c| u64::from(c.weight))
                            .collect::<Vec<_>>(),
                    );
                    let candidate = candidates[index];
                    trace.candidate_roll = Some(candidate_roll);
                    trace.chosen_candidate = Some(candidate.id.clone());
                    next.choice = Some(Choice {
                        turn,
                        group_id: (*id).to_string(),
                        actor: candidate.actor.clone(),
                        counterpart: candidate.counterpart.clone(),
                        candidate_id: candidate.id.clone(),
                        characterization: candidate.characterization.clone(),
                    });
                }
            }
        }
        next.last_advanced_turn = turn;
        next.trace = Some(trace);
        *self = next;
        Ok(())
    }

    /// An independent interpretation belongs only to the turn for which it was selected.
    pub fn selection_for_turn(&self, turn: usize) -> Option<&Choice> {
        self.choice.as_ref().filter(|choice| choice.turn == turn)
    }
}

fn checked_pools<'a>(
    config: &'a Config,
    catalog: &'a [Candidate],
    opportunities: &'a [Opportunity],
) -> Result<BTreeMap<&'a str, Vec<&'a Candidate>>> {
    let mut pools = BTreeMap::new();
    for opportunity in opportunities {
        let group = config
            .group(&opportunity.group_id)
            .ok_or_else(|| invalid("opportunity references an unknown group"))?;
        if opportunity.candidate_ids.is_empty() || pools.contains_key(group.id.as_str()) {
            return Err(invalid(
                "opportunities must have a unique group and nonempty pool",
            ));
        }
        let mut ids = BTreeSet::new();
        let mut candidates = Vec::new();
        for id in &opportunity.candidate_ids {
            if !ids.insert(id) || !group.candidate_ids.contains(id) {
                return Err(invalid(
                    "opportunity candidate is duplicate or outside its group",
                ));
            }
            let candidate = catalog
                .iter()
                .find(|candidate| candidate.id == *id)
                .ok_or_else(|| invalid("opportunity candidate is not configured"))?;
            if candidate.weight == 0 {
                return Err(invalid(
                    "zero-weight candidates cannot create an opportunity",
                ));
            }
            candidates.push(candidate);
        }
        candidates.sort_by(|a, b| a.id.cmp(&b.id));
        candidates
            .iter()
            .try_fold(0_u64, |total, candidate| {
                total.checked_add(u64::from(candidate.weight))
            })
            .ok_or_else(|| invalid("candidate weight total overflow"))?;
        pools.insert(group.id.as_str(), candidates);
    }
    Ok(pools)
}

fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("relationship characterizations: {message}"))
}

fn configuration(message: &str) -> Error {
    Error::InvalidConfiguration(format!("relationship characterizations: {message}"))
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests;
