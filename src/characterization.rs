//! Actor-local interpretation candidates; evidence and joint research stay offline.
use crate::{
    Error, Result,
    drama::{Facet, Selection},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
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
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Chosen {
    pub id: String,
    pub characterization: String,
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
                return Err(Error::InvalidPromptConfig(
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
                    && foreground.contains(&c.actor)
                    && (c.counterpart == player || foreground.contains(&c.counterpart))
            })
            .collect()
    }
    pub fn validate_verdicts(&self, offered: &[&Candidate], verdicts: &[String]) -> Result<()> {
        let mut ids = BTreeSet::new();
        if verdicts
            .iter()
            .any(|id| !ids.insert(id) || !offered.iter().any(|c| &c.id == id))
        {
            return Err(Error::InvalidModelOutput(
                "applicable characterization IDs must be unique members of the offered pool".into(),
            ));
        }
        Ok(())
    }
    pub fn assign(
        &self,
        selections: &mut [Selection],
        verdicts: &[String],
        seed: &str,
    ) -> serde_json::Value {
        let mut trace = Vec::new();
        if !self.enabled {
            return serde_json::json!(trace);
        }
        for s in selections {
            let mut pool: Vec<_> = self
                .candidates
                .iter()
                .filter(|c| {
                    c.weight > 0
                        && c.actor == s.actor
                        && c.facet_id == s.facet.id
                        && s.realization.counterpart.as_deref() == Some(c.counterpart.as_str())
                        && verdicts.contains(&c.id)
                })
                .collect();
            pool.sort_by(|a, b| a.id.cmp(&b.id));
            let chosen = if pool.is_empty() {
                None
            } else {
                let (index, roll) = crate::drama::pick(
                    seed,
                    &format!("characterization-{}-{}", s.actor, s.facet.id),
                    &pool.iter().map(|c| u64::from(c.weight)).collect::<Vec<_>>(),
                );
                let c = pool[index];
                trace.push(serde_json::json!({"actor":s.actor,"facet_id":s.facet.id,"counterpart":s.realization.counterpart,"candidates":pool.iter().map(|c| &c.id).collect::<Vec<_>>(),"weights":pool.iter().map(|c|c.weight).collect::<Vec<_>>(),"roll":roll,"chosen":c.id}));
                Some(Chosen {
                    id: c.id.clone(),
                    characterization: c.characterization.clone(),
                })
            };
            if chosen.is_none() {
                trace.push(serde_json::json!({"actor":s.actor,"facet_id":s.facet.id,"counterpart":s.realization.counterpart,"candidates":[],"chosen":null}));
            }
            s.characterization = chosen;
        }
        serde_json::json!(trace)
    }
}
