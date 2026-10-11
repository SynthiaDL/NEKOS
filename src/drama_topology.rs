//! Committed interaction structures and deterministic, per-beat participation scheduling.
use crate::{Error, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("interaction topology: {message}"))
}
#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    IndependentEnvironment,
    Dyadic,
    Group,
    ObserverComment,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Structure {
    pub kind: Kind,
    pub participants: Vec<String>,
    pub initiators: Vec<String>,
    // Read earlier persisted snapshots; all new output and schemas use matter.
    #[serde(alias = "quote")]
    pub matter: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub turn: usize,
    pub structures: Vec<Structure>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub kind: Kind,
    pub participants: Vec<String>,
    pub initiators: Vec<String>,
}
impl Structure {
    pub fn key(&self) -> Key {
        let mut participants = self.participants.clone();
        participants.sort();
        let mut initiators = self.initiators.clone();
        initiators.sort();
        Key {
            kind: self.kind,
            participants,
            initiators,
        }
    }
    fn validate(&self, characters: &[String]) -> Result<()> {
        let names: BTreeSet<_> = self.participants.iter().collect();
        let count = names.len();
        let initiators: BTreeSet<_> = self.initiators.iter().collect();
        let valid_count = match self.kind {
            Kind::IndependentEnvironment | Kind::ObserverComment => count == 1,
            Kind::Dyadic => count == 2,
            Kind::Group => count >= 3,
        };
        if !valid_count
            || count != self.participants.len()
            || names.iter().any(|n| !characters.contains(n))
            || initiators.is_empty()
            || initiators.len() != self.initiators.len()
            || !initiators.is_subset(&names)
            || self.matter.trim().is_empty()
        {
            return Err(invalid(
                "invalid structure participants, initiators or interaction matter",
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RequiredActor {
    pub actor: String,
    pub reason: String,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Omit,
    Rewire,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Adjustment {
    pub structure: Key,
    pub actor: Option<String>,
    pub action: Option<Action>,
    pub counterpart: Option<String>,
    pub target_initiators: Vec<String>,
    pub reason: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct State {
    pub turns: Vec<Turn>,
    pub through: usize,
    pub adjustments: Vec<Adjustment>,
}
impl State {
    pub fn refresh(
        &mut self,
        batches: &[Turn],
        committed: &[(usize, String)],
        characters: &[String],
    ) -> Result<()> {
        let pending: Vec<_> = committed
            .iter()
            .filter(|(t, _)| *t > self.through)
            .collect();
        if pending.len() != batches.len()
            || pending.iter().zip(batches).any(|((t, _), b)| *t != b.turn)
        {
            return Err(invalid(
                "structure batches must cover every unprocessed committed turn in order",
            ));
        }
        let mut next = self.clone();
        for ((turn, _), batch) in pending.iter().zip(batches) {
            let mut matters = BTreeSet::new();
            for structure in &batch.structures {
                structure.validate(characters)?;
                if !matters.insert((structure.key(), structure.matter.trim())) {
                    return Err(invalid("duplicate interaction matter within a turn"));
                }
            }
            next.turns.push(batch.clone());
            next.through = *turn;
        }
        next.turns.drain(..next.turns.len().saturating_sub(8));
        *self = next;
        Ok(())
    }
    pub fn repeated(&self) -> BTreeMap<Key, Structure> {
        if self.turns.len() < 2 {
            return BTreeMap::new();
        }
        let last = &self.turns[self.turns.len() - 1];
        let previous: BTreeSet<_> = self.turns[self.turns.len() - 2]
            .structures
            .iter()
            .map(Structure::key)
            .collect();
        last.structures
            .iter()
            .filter(|s| previous.contains(&s.key()))
            .map(|s| (s.key(), s.clone()))
            .collect()
    }
    pub fn omitted(&self) -> BTreeSet<String> {
        self.adjustments
            .iter()
            .filter(|a| a.action == Some(Action::Omit))
            .filter_map(|a| a.actor.clone())
            .collect()
    }
}
