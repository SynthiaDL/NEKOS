//! Actor-local interpretation candidates; evidence and joint research stay offline.
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::planning::drama::Facet;
use crate::components::planning::drama::Selection;
use crate::components::planning::drama::realization::Counterpart;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub enabled: bool,
    pub characterization_preference_probability: f64,
    pub candidates: Vec<Candidate>,
}
/// Applies only to the ordinary draw. Relationship opportunities always require evidence.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Activation {
    Proactive,
    Evidence,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub activation: Activation,
    pub id: String,
    pub actor: String,
    pub facet_id: String,
    pub counterpart: String,
    pub characterization: String,
    pub prerequisite: String,
    pub weight: u32,
}
impl Candidate {
    pub(crate) fn matches_slot(&self, slot: &super::drama::PendingOrdinarySlot) -> bool {
        self.actor == slot.actor
            && self.facet_id == slot.facet.id
            && slot
                .realization
                .options
                .iter()
                .flatten()
                .any(|cp| cp.name() == &self.counterpart)
    }

    pub fn matches_selection(&self, selection: &Selection) -> bool {
        self.actor == selection.actor
            && self.facet_id == selection.facet.id
            && selection.counterpart() == Some(self.counterpart.as_str())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Chosen {
    pub id: String,
    pub characterization: String,
}

pub(crate) fn validate_verdict_ids<'a>(
    allowed: impl IntoIterator<Item = &'a str>,
    verdicts: &[String],
    message: &str,
) -> Result<()> {
    let allowed: BTreeSet<&str> = allowed.into_iter().collect();
    let mut seen = BTreeSet::new();
    if verdicts
        .iter()
        .any(|id| !seen.insert(id.as_str()) || !allowed.contains(id.as_str()))
    {
        return Err(Error::InvalidModelOutput(message.into()));
    }
    Ok(())
}

impl Config {
    pub fn is_disabled(&self) -> bool {
        !self.enabled
    }
    pub(crate) fn validate_preference_probability(probability: f64) -> Result<()> {
        if !probability.is_finite() || !(0.0..=1.0).contains(&probability) {
            return Err(Error::InvalidConfiguration(
                "characterization_preference_probability must be finite and within [0.0, 1.0]"
                    .into(),
            ));
        }
        Ok(())
    }
    pub(crate) fn validate(&self, facets: &[Facet], characters: &[String]) -> Result<()> {
        Self::validate_preference_probability(self.characterization_preference_probability)?;
        if !self.enabled {
            return Ok(());
        }
        let mut ids = BTreeSet::new();
        for c in &self.candidates {
            if c.id.trim().is_empty()
                || !ids.insert(&c.id)
                || c.characterization.trim().is_empty()
                || c.prerequisite.trim().is_empty()
                || c.actor == c.counterpart
                || !characters.contains(&c.actor)
                || c.counterpart.trim().is_empty()
                || !facets
                    .iter()
                    .any(|f| f.id == c.facet_id && f.characters.contains(&c.actor))
            {
                return Err(Error::InvalidConfiguration(
                    "invalid characterization candidate".into(),
                ));
            }
        }
        Ok(())
    }
    /// The recognition model can only adjudicate evidence-dependent candidates.
    pub fn offered<'a>(&'a self, foreground: &[String], player: &str) -> Vec<&'a Candidate> {
        let mut candidates = self.in_scene(foreground, player);
        candidates.retain(|c| c.activation == Activation::Evidence);
        candidates
    }

    pub(crate) fn in_scene<'a>(
        &'a self,
        foreground: &[String],
        player: &str,
    ) -> Vec<&'a Candidate> {
        self.candidates
            .iter()
            .filter(|c| {
                self.enabled
                    && c.weight > 0
                    && crate::components::planning::background::pair_in_scene(
                        foreground,
                        player,
                        &c.actor,
                        &c.counterpart,
                    )
            })
            .collect()
    }
    pub fn assign(
        &self,
        selections: &mut [Selection],
        applicable_ids: &[String],
        seed: &str,
    ) -> Vec<DrawTrace> {
        let mut trace = Vec::new();
        if !self.enabled {
            return trace;
        }
        for s in selections {
            let mut pool: Vec<_> = self
                .candidates
                .iter()
                .filter(|c| {
                    c.weight > 0 && c.matches_selection(s) && applicable_ids.contains(&c.id)
                })
                .collect();
            pool.sort_by(|a, b| a.id.cmp(&b.id));
            let (chosen, entry) =
                pick_from_pool(&pool, &s.actor, &s.facet.id, s.counterpart(), seed);
            trace.push(entry);
            s.characterization = chosen;
        }
        trace
    }
    pub(crate) fn resolve_slot(
        &self,
        actor: &str,
        facet_id: &str,
        options: &[Option<Counterpart>],
        weights: &[u64],
        applicable_ids: &[String],
        seed: &str,
    ) -> (usize, Option<Chosen>, DrawTrace) {
        let mut applicable: Vec<&Candidate> = self
            .candidates
            .iter()
            .filter(|c| {
                c.weight > 0
                    && c.actor == actor
                    && c.facet_id == facet_id
                    && applicable_ids.contains(&c.id)
                    && options
                        .iter()
                        .flatten()
                        .any(|cp| *cp.name() == c.counterpart)
            })
            .collect();
        applicable.sort_by(|a, b| a.id.cmp(&b.id));

        let chosen_index = if applicable.is_empty() {
            crate::components::planning::drama::pick(seed, &format!("counterpart-{actor}"), weights)
                .0
        } else {
            let prefer_roll = crate::components::planning::drama::roll_f64(
                seed,
                &format!("characterization-prefer-{actor}-{facet_id}"),
            );
            if prefer_roll < self.characterization_preference_probability {
                let mut app_indices = Vec::new();
                let mut app_weights = Vec::new();
                for (idx, (opt, weight)) in options.iter().zip(weights.iter()).enumerate() {
                    if let Some(cp) = opt
                        && applicable.iter().any(|c| c.counterpart == *cp.name())
                    {
                        app_indices.push(idx);
                        app_weights.push(*weight);
                    }
                }
                let app_pick = crate::components::planning::drama::pick(
                    seed,
                    &format!("counterpart-applicable-{actor}"),
                    &app_weights,
                )
                .0;
                app_indices[app_pick]
            } else {
                crate::components::planning::drama::pick(
                    seed,
                    &format!("counterpart-{actor}"),
                    weights,
                )
                .0
            }
        };

        let chosen_counterpart = options[chosen_index].as_ref().map(|cp| cp.name().as_str());
        let pool: Vec<&Candidate> = match chosen_counterpart {
            Some(cp_name) => applicable
                .into_iter()
                .filter(|c| c.counterpart == cp_name)
                .collect(),
            None => Vec::new(),
        };
        let (chosen, trace) = pick_from_pool(&pool, actor, facet_id, chosen_counterpart, seed);
        (chosen_index, chosen, trace)
    }
}

fn pick_from_pool(
    pool: &[&Candidate],
    actor: &str,
    facet_id: &str,
    counterpart: Option<&str>,
    seed: &str,
) -> (Option<Chosen>, DrawTrace) {
    if pool.is_empty() {
        return (
            None,
            DrawTrace {
                actor: actor.to_owned(),
                facet_id: facet_id.to_owned(),
                counterpart: counterpart.map(str::to_owned),
                candidates: vec![],
                weights: None,
                roll: None,
                chosen: None,
            },
        );
    }
    let (index, roll) = crate::components::planning::drama::pick(
        seed,
        &format!("characterization-{actor}-{facet_id}"),
        &pool.iter().map(|c| u64::from(c.weight)).collect::<Vec<_>>(),
    );
    let c = pool[index];
    (
        Some(Chosen {
            id: c.id.clone(),
            characterization: c.characterization.clone(),
        }),
        DrawTrace {
            actor: actor.to_owned(),
            facet_id: facet_id.to_owned(),
            counterpart: counterpart.map(str::to_owned),
            candidates: pool.iter().map(|c| c.id.clone()).collect(),
            weights: Some(pool.iter().map(|c| c.weight).collect()),
            roll: Some(roll),
            chosen: Some(c.id.clone()),
        },
    )
}

#[derive(Debug, Clone, Serialize)]
pub struct DrawTrace {
    pub actor: String,
    pub facet_id: String,
    pub counterpart: Option<String>,
    pub candidates: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weights: Option<Vec<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roll: Option<u64>,
    pub chosen: Option<String>,
}
