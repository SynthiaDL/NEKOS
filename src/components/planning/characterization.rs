//! Actor-local interpretation candidates; evidence and joint research stay offline.
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::planning::drama::Facet;
use crate::components::planning::drama::Selection;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub enabled: bool,
    pub candidates: Vec<Candidate>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub id: String,
    pub actor: String,
    pub facet_id: String,
    pub counterpart: String,
    pub characterization: String,
    pub prerequisite: String,
    pub weight: u32,
}
impl Candidate {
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
    pub fn validate(&self, facets: &[Facet], characters: &[String]) -> Result<()> {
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
    pub fn offered<'a>(&'a self, foreground: &[String], player: &str) -> Vec<&'a Candidate> {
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
    pub fn validate_verdicts(&self, offered: &[&Candidate], verdicts: &[String]) -> Result<()> {
        validate_verdict_ids(
            offered.iter().map(|c| c.id.as_str()),
            verdicts,
            "applicable characterization IDs must be unique members of the offered pool",
        )
    }
    pub fn assign(
        &self,
        selections: &mut [Selection],
        verdicts: &[String],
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
                .filter(|c| c.weight > 0 && c.matches_selection(s) && verdicts.contains(&c.id))
                .collect();
            pool.sort_by(|a, b| a.id.cmp(&b.id));
            let chosen = if pool.is_empty() {
                None
            } else {
                let (index, roll) = crate::components::planning::drama::pick(
                    seed,
                    &format!("characterization-{}-{}", s.actor, s.facet.id),
                    &pool.iter().map(|c| u64::from(c.weight)).collect::<Vec<_>>(),
                );
                let c = pool[index];
                trace.push(DrawTrace {
                    actor: s.actor.clone(),
                    facet_id: s.facet.id.clone(),
                    counterpart: s.counterpart().map(str::to_owned),
                    candidates: pool.iter().map(|c| c.id.clone()).collect(),
                    weights: Some(pool.iter().map(|c| c.weight).collect()),
                    roll: Some(roll),
                    chosen: Some(c.id.clone()),
                });
                Some(Chosen {
                    id: c.id.clone(),
                    characterization: c.characterization.clone(),
                })
            };
            if chosen.is_none() {
                trace.push(DrawTrace {
                    actor: s.actor.clone(),
                    facet_id: s.facet.id.clone(),
                    counterpart: s.counterpart().map(str::to_owned),
                    candidates: vec![],
                    weights: None,
                    roll: None,
                    chosen: None,
                });
            }
            s.characterization = chosen;
        }
        trace
    }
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
