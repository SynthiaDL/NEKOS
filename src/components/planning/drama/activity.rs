//! Committed activity and occasion facts for ordinary casting constraints.
use crate::components::error::{Error, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("interaction activity: {message}"))
}
// One end of a recognized plausible length, ordered from shortest to longest.
#[derive(
    strum::VariantArray,
    Debug,
    Clone,
    Copy,
    Serialize,
    Deserialize,
    JsonSchema,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Span {
    FewMinutes,
    QuarterHour,
    HalfHour,
    Hour,
    Hours,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DurationBasis {
    Stated,
    CommonSense,
}
/// Shortest and longest plausible length of an activity, as recognized when it begins.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Estimate {
    pub shortest: Span,
    pub longest: Span,
}
/// Program-carried start of a concrete activity or scene.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityStart {
    pub turn: Option<usize>,
    pub at: Option<String>,
    /// First confirmed observation; a duration lower bound, never a claimed real start.
    pub observed_at: Option<String>,
    pub estimate: Estimate,
}
// A larger occasion several people are part of, such as breakfast, a nap or a queue; not a
// conversation or a gesture. It bounds when someone may plausibly walk away from it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityScene {
    pub matter: String,
    pub participants: Vec<String>,
    pub shortest: Span,
    pub longest: Span,
    pub duration_basis: DurationBasis,
    // Index of the same occasion in the previous turn's scenes; null when it begins here.
    pub continues: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub since: Option<ActivityStart>,
}
impl ActivityScene {
    pub fn since(&self) -> Option<&ActivityStart> {
        self.since.as_ref()
    }
    pub fn estimate(&self) -> Estimate {
        Estimate {
            shortest: self.shortest,
            longest: self.longest,
        }
    }
}
// An NPC's concrete request to another NPC in the latest committed turn, not yet answered.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PendingRequest {
    pub from: String,
    pub to: String,
    pub request: String,
    pub turn: usize,
}
impl PendingRequest {
    pub(crate) fn validate(&self, npcs: &[String], latest: usize) -> Result<()> {
        if self.from == self.to
            || !npcs.contains(&self.from)
            || !npcs.contains(&self.to)
            || self.turn != latest
            || self.request.trim().is_empty()
        {
            return Err(invalid(
                "pending requests link two different NPCs in the latest committed turn",
            ));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
// A concrete direct interaction; sharing an occasion is represented by a scene instead.
pub struct Activity {
    pub matter: String,
    #[schemars(length(min = 2))]
    pub participants: Vec<String>,
    pub shortest: Span,
    pub longest: Span,
    pub duration_basis: DurationBasis,
    // Index of the same activity in the immediately previous committed turn.
    pub continues: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub since: Option<ActivityStart>,
}
impl Activity {
    pub fn since(&self) -> Option<&ActivityStart> {
        self.since.as_ref()
    }
    pub fn estimate(&self) -> Estimate {
        Estimate {
            shortest: self.shortest,
            longest: self.longest,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub turn: usize,
    pub activities: Vec<Activity>,
    pub scenes: Vec<ActivityScene>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub turns: Vec<Turn>,
    #[serde(rename = "through")]
    pub recognized_through_turn: usize,
}
impl State {
    pub fn refresh(
        &mut self,
        batches: &[Turn],
        committed: &[(usize, &str)],
        characters: &[String],
    ) -> Result<()> {
        *self = self.clone().refreshed(batches, committed, characters)?;
        Ok(())
    }
    pub(crate) fn refreshed(
        mut self,
        batches: &[Turn],
        committed: &[(usize, &str)],
        characters: &[String],
    ) -> Result<Self> {
        let start = committed.partition_point(|(t, _)| *t <= self.recognized_through_turn);
        let pending = &committed[start..];
        if pending.len() != batches.len()
            || pending.iter().zip(batches).any(|((t, _), b)| *t != b.turn)
        {
            return Err(invalid(
                "activity batches must cover every unprocessed committed turn in order",
            ));
        }
        for batch in batches {
            let previous = self.turns.last().filter(|p| p.turn + 1 == batch.turn);
            let mut continued = BTreeSet::new();
            let mut matters = BTreeSet::new();
            for a in &batch.activities {
                let names: BTreeSet<_> = a.participants.iter().collect();
                if a.matter.trim().is_empty()
                    || names.len() < 2
                    || names.len() != a.participants.len()
                    || !matters.insert((names.clone(), a.matter.trim()))
                    || names.iter().any(|n| !characters.contains(n))
                    || a.shortest > a.longest
                    || a.since.is_some()
                    || a.continues.is_some_and(|i| {
                        previous.and_then(|p| p.activities.get(i)).is_none() || !continued.insert(i)
                    })
                {
                    return Err(invalid(
                        "activities require a concrete direct interaction, at least two distinct known participants, ordered duration and a unique continuation of the previous committed boundary",
                    ));
                }
                if let Some(old) = a.continues.and_then(|i| previous?.activities.get(i))
                    && !a.participants.iter().any(|n| old.participants.contains(n))
                {
                    return Err(invalid(
                        "continued activity must retain an actual participant",
                    ));
                }
            }
            let mut placed = BTreeSet::new();
            let mut continued = BTreeSet::new();
            for a in &batch.scenes {
                let names: BTreeSet<_> = a.participants.iter().collect();
                if a.matter.trim().is_empty()
                    || names.is_empty()
                    || names.len() != a.participants.len()
                    || names
                        .iter()
                        .any(|n| !characters.contains(n) || !placed.insert(*n))
                    || a.shortest > a.longest
                    || a.since.is_some()
                    || a.continues.is_some_and(|i| {
                        previous.and_then(|p| p.scenes.get(i)).is_none() || !continued.insert(i)
                    })
                {
                    return Err(invalid(
                        "scenes require distinct known participants in at most one scene, ordered duration and a unique previous-boundary continuation",
                    ));
                }
                if let Some(old) = a.continues.and_then(|i| previous?.scenes.get(i))
                    && !a.participants.iter().any(|n| old.participants.contains(n))
                {
                    return Err(invalid("continued scene must retain an actual participant"));
                }
            }
            self.turns.push(batch.clone());
            self.recognized_through_turn = batch.turn;
        }
        Ok(self)
    }
    pub fn stamp(
        &mut self,
        start_of: &dyn Fn(usize) -> Option<String>,
        observed_of: &dyn Fn(usize) -> Option<String>,
    ) {
        fn carry(
            old: Option<ActivityStart>,
            turn: usize,
            estimate: Estimate,
            stated: bool,
            start_of: &dyn Fn(usize) -> Option<String>,
            observed_of: &dyn Fn(usize) -> Option<String>,
        ) -> ActivityStart {
            let mut start = match old {
                Some(mut s) => {
                    if stated {
                        s.estimate = estimate;
                    }
                    s
                }
                None => ActivityStart {
                    turn: Some(turn),
                    at: start_of(turn),
                    observed_at: None,
                    estimate,
                },
            };
            if start.at.is_none() && start.observed_at.is_none() {
                start.observed_at = observed_of(turn);
            }
            start
        }
        for index in 0..self.turns.len() {
            let (earlier, rest) = self.turns.split_at_mut(index);
            let current = &mut rest[0];
            let previous = earlier.last().filter(|p| p.turn + 1 == current.turn);
            for a in &mut current.activities {
                if let Some(start) = a.since.as_mut() {
                    if start.at.is_none() && start.observed_at.is_none() {
                        start.observed_at = observed_of(current.turn);
                    }
                    continue;
                }
                let old = a
                    .continues
                    .and_then(|i| previous?.activities.get(i))
                    .and_then(|a| a.since().cloned());
                a.since = Some(carry(
                    old,
                    current.turn,
                    a.estimate(),
                    a.duration_basis == DurationBasis::Stated,
                    start_of,
                    observed_of,
                ));
            }
            for a in &mut current.scenes {
                if let Some(start) = a.since.as_mut() {
                    if start.at.is_none() && start.observed_at.is_none() {
                        start.observed_at = observed_of(current.turn);
                    }
                    continue;
                }
                let old = a
                    .continues
                    .and_then(|i| previous?.scenes.get(i))
                    .and_then(|a| a.since().cloned());
                a.since = Some(carry(
                    old,
                    current.turn,
                    a.estimate(),
                    a.duration_basis == DurationBasis::Stated,
                    start_of,
                    observed_of,
                ));
            }
        }
        // Preserve the full accepted chain until starts have been carried across it.
        self.turns.drain(..self.turns.len().saturating_sub(8));
    }
    pub fn scene_of(&self, actor: &str) -> Option<&ActivityScene> {
        self.turns
            .last()?
            .scenes
            .iter()
            .find(|a| a.participants.iter().any(|p| p == actor))
    }
    pub fn current_activities(&self) -> impl Iterator<Item = &Activity> {
        self.turns
            .last()
            .into_iter()
            .flat_map(|t| &t.activities)
            // Direct-interaction occupancy requires at least two actual participants.
            .filter(|activity| activity.participants.len() >= 2)
    }
}

#[cfg(test)]
#[path = "activity_tests.rs"]
mod tests;
