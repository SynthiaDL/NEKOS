//! Persistent NPC activities. Sampling is a lifecycle operation, not a turn quota.
use std::collections::{BTreeMap, BTreeSet};

use rand::Rng;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{Error, Result};

fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("activity planner: {message}"))
}

pub fn timestamp(value: &str) -> Result<OffsetDateTime> {
    OffsetDateTime::parse(value, &Rfc3339).map_err(|_| invalid("time must be an RFC3339 timestamp"))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Motive {
    pub id: String,
    /// Empty means usable by every NPC, not an activity without an actor.
    pub characters: Vec<String>,
    pub description: String,
    pub eligibility: String,
    pub weight: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityCatalog {
    pub version: u32,
    pub characters: Vec<String>,
    pub motives: Vec<Motive>,
}

impl ActivityCatalog {
    pub fn validate(&self) -> Result<()> {
        let characters: BTreeSet<_> = self.characters.iter().collect();
        if self.version != 1
            || characters.is_empty()
            || characters.len() != self.characters.len()
            || characters.iter().any(|c| c.trim().is_empty())
        {
            return Err(invalid("catalog requires version one and unique NPC names"));
        }
        let mut ids = BTreeSet::new();
        for m in &self.motives {
            if m.id.trim().is_empty()
                || !ids.insert(&m.id)
                || m.weight == 0
                || m.description.trim().is_empty()
                || m.eligibility.trim().is_empty()
                || m.characters.iter().any(|c| !characters.contains(c))
            {
                return Err(invalid(
                    "invalid motive identity, scope, weight or description",
                ));
            }
        }
        if !self
            .motives
            .iter()
            .any(|m| m.id == "ordinary_life" && m.characters.is_empty())
        {
            return Err(invalid("catalog must include universal ordinary_life"));
        }
        Ok(())
    }

    pub fn load(path: &std::path::Path) -> Result<Self> {
        let catalog: Self = serde_json::from_str(&std::fs::read_to_string(path)?)?;
        catalog.validate()?;
        Ok(catalog)
    }

    /// Eligibility is assessed from the scene before sampling; weights are configuration,
    /// never model scores. A rejected motive must not be silently replaced after the roll.
    pub fn draw(
        &self,
        actor: &str,
        eligible_ids: &[String],
        draw_id: String,
        rng: &mut impl Rng,
    ) -> Result<Draw> {
        self.validate()?;
        if !self.characters.iter().any(|c| c == actor) || draw_id.trim().is_empty() {
            return Err(invalid("draw requires a known NPC and identity"));
        }
        let eligible: BTreeSet<_> = eligible_ids.iter().collect();
        if eligible.len() != eligible_ids.len()
            || !eligible_ids.iter().any(|id| id == "ordinary_life")
        {
            return Err(invalid("eligibility requires unique ids and ordinary_life"));
        }
        let mut weights = Vec::new();
        for id in eligible {
            let m = self
                .motives
                .iter()
                .find(|m| &m.id == id)
                .ok_or_else(|| invalid("unknown eligible motive"))?;
            if !m.characters.is_empty() && !m.characters.iter().any(|c| c == actor) {
                return Err(invalid("motive belongs to another NPC"));
            }
            weights.push(WeightedMotive {
                id: m.id.clone(),
                weight: m.weight,
            });
        }
        let total = weights
            .iter()
            .try_fold(0u64, |sum, m| sum.checked_add(u64::from(m.weight)))
            .ok_or_else(|| invalid("weight overflow"))?;
        let raw_roll = rng.random_range(0..total);
        let mut cursor = raw_roll;
        let selected = weights
            .iter()
            .find(|m| {
                if cursor < u64::from(m.weight) {
                    true
                } else {
                    cursor -= u64::from(m.weight);
                    false
                }
            })
            .ok_or_else(|| invalid("empty draw"))?
            .id
            .clone();
        Ok(Draw {
            id: draw_id,
            actor: actor.into(),
            weights,
            raw_roll,
            selected,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WeightedMotive {
    pub id: String,
    pub weight: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Draw {
    pub id: String,
    pub actor: String,
    pub weights: Vec<WeightedMotive>,
    pub raw_roll: u64,
    pub selected: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActivityStatus {
    Active,
    Waiting,
    Completed,
    Interrupted,
}

impl ActivityStatus {
    pub fn ongoing(&self) -> bool {
        matches!(self, Self::Active | Self::Waiting)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Participation {
    pub actor: String,
    /// None only when inheriting an already established activity, e.g. initial sleep.
    pub draw_id: Option<String>,
    /// A member can leave without terminating the other members' shared activity.
    #[serde(default)]
    pub released_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Activity {
    pub id: String,
    pub participants: Vec<Participation>,
    pub status: ActivityStatus,
    pub location: String,
    pub goal: String,
    pub phase: String,
    pub started_at: String,
    /// Next meaningful phase transition to review, not the duration of the whole activity
    /// or a not-before gate. Normal updates may advance elapsed background steps earlier.
    /// Keep long checkpoints for unchanged sleep/rest; do not slide deadlines every turn.
    pub next_check_at: String,
    pub completion_condition: String,
    pub interruption_condition: String,
    pub player_dependency: Option<String>,
    pub continuation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorldEvent {
    pub id: String,
    pub at: String,
    pub activity_id: Option<String>,
    pub fact: String,
    /// Characters with an actual route to this information, not every resident.
    pub known_by: Vec<String>,
    pub observable_cue: Option<String>,
}

/// An explicit change at a world-time boundary. Omitting an activity preserves it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityChange {
    pub activity: Activity,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityDelta {
    pub at: String,
    pub changes: Vec<ActivityChange>,
    pub events: Vec<WorldEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActivityState {
    #[serde(default)]
    pub background: Option<crate::background::BackgroundState>,
    #[serde(default)]
    pub drama_v2: Option<crate::drama::InterventionState>,
    /// Missing in legacy snapshots; never reconstructed from old prose.
    #[serde(default)]
    pub drama: Option<crate::drama::DramaState>,
    pub version: u32,
    pub through_time: Option<String>,
    pub observed_through_turn_id: Option<String>,
    pub activities: Vec<Activity>,
    pub draws: Vec<Draw>,
    pub events: Vec<WorldEvent>,
    /// Recent allocated initiative slots, not claims about what the Writer performed.
    #[serde(default)]
    pub focus_history: Vec<FocusAllocation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FocusAllocation {
    pub actor: String,
    pub targets: Vec<String>,
}

impl Default for ActivityState {
    fn default() -> Self {
        Self {
            background: Some(crate::background::BackgroundState::default()),
            drama_v2: Some(crate::drama::InterventionState::default()),
            drama: Some(crate::drama::DramaState::default()),
            version: 1,
            through_time: None,
            observed_through_turn_id: None,
            activities: vec![],
            draws: vec![],
            events: vec![],
            focus_history: vec![],
        }
    }
}

impl ActivityState {
    /// Apply one event boundary atomically. The caller processes intermediate checkpoints
    /// in chronological order before advancing to a later player time jump.
    pub fn apply_delta(
        &self,
        delta: &ActivityDelta,
        catalog: &ActivityCatalog,
        player: &str,
        allow_inherited: bool,
    ) -> Result<Self> {
        let at = timestamp(&delta.at)?;
        if self
            .through_time
            .as_ref()
            .map(|t| timestamp(t))
            .transpose()?
            .is_some_and(|t| t > at)
        {
            return Err(invalid("world time cannot move backwards"));
        }
        let mut next = self.clone();
        let mut changed = BTreeSet::new();
        for change in &delta.changes {
            let a = &change.activity;
            if change.reason.trim().is_empty()
                || !changed.insert(&a.id)
                || timestamp(&a.started_at)? > at
                || (a.status.ongoing() && timestamp(&a.next_check_at)? <= at)
                || a.participants
                    .iter()
                    .filter_map(|p| p.released_at.as_ref())
                    .map(|t| timestamp(t))
                    .collect::<Result<Vec<_>>>()?
                    .iter()
                    .any(|t| *t > at)
            {
                return Err(invalid(
                    "change requires reason, unique target and valid event time",
                ));
            }
            if let Some(old) = next.activities.iter_mut().find(|old| old.id == a.id) {
                if !old.status.ongoing() || old.started_at != a.started_at {
                    return Err(invalid(
                        "cannot reopen an ended activity or rewrite its start",
                    ));
                }
                // Membership is explicit. Leaving releases occupancy, not historical identity.
                if old.participants.len() != a.participants.len()
                    || old.participants.iter().any(|p| {
                        !a.participants.iter().any(|new| {
                            new.actor == p.actor
                                && new.draw_id == p.draw_id
                                && (p.released_at.is_none() || new.released_at == p.released_at)
                        })
                    })
                {
                    return Err(invalid(
                        "existing membership and draw provenance cannot be rewritten",
                    ));
                }
                *old = a.clone();
            } else {
                if a.participants.iter().any(|p| p.draw_id.is_none()) && !allow_inherited {
                    return Err(invalid(
                        "new activities require draws; only initialization inherits actions",
                    ));
                }
                if !a.status.ongoing() || a.participants.iter().any(|p| p.released_at.is_some()) {
                    return Err(invalid("new activity must start with ongoing participants"));
                }
                next.activities.push(a.clone());
            }
        }
        for event in &delta.events {
            if timestamp(&event.at)? != at || next.events.iter().any(|e| e.id == event.id) {
                return Err(invalid(
                    "events require a fresh id and the current boundary time",
                ));
            }
            next.events.push(event.clone());
        }
        next.through_time = Some(delta.at.clone());
        next.validate(catalog, player)?;
        Ok(next)
    }

    pub fn free_characters(&self, catalog: &ActivityCatalog, player: &str) -> Vec<String> {
        let occupied: BTreeSet<_> = self
            .activities
            .iter()
            .filter(|a| a.status.ongoing())
            .flat_map(|a| {
                a.participants
                    .iter()
                    .filter(|p| p.released_at.is_none())
                    .map(|p| p.actor.as_str())
            })
            .collect();
        catalog
            .characters
            .iter()
            .filter(|c| c.as_str() != player && !occupied.contains(c.as_str()))
            .cloned()
            .collect()
    }

    pub fn record_draw(&mut self, draw: Draw) -> Result<()> {
        if self.draws.iter().any(|d| d.id == draw.id)
            || self
                .activities
                .iter()
                .filter(|a| a.status.ongoing())
                .any(|a| {
                    a.participants
                        .iter()
                        .any(|p| p.actor == draw.actor && p.released_at.is_none())
                })
        {
            return Err(invalid("cannot redraw an occupied NPC or reuse a draw id"));
        }
        // A pending draw remains selected until a plan consumes it. Retrying planning
        // does not grant a second draw just because the actor has no activity yet.
        if self.draws.iter().any(|d| {
            d.actor == draw.actor
                && !self.activities.iter().any(|a| {
                    a.participants
                        .iter()
                        .any(|p| p.draw_id.as_ref() == Some(&d.id))
                })
        }) {
            return Err(invalid("NPC already has a pending draw"));
        }
        self.draws.push(draw);
        Ok(())
    }

    pub fn due(&self, through: &str) -> Result<Vec<&Activity>> {
        let through = timestamp(through)?;
        let mut due = Vec::new();
        for a in self.activities.iter().filter(|a| a.status.ongoing()) {
            let at = timestamp(&a.next_check_at)?;
            if at <= through {
                due.push((at, a));
            }
        }
        due.sort_by_key(|(at, _)| *at);
        Ok(due.into_iter().map(|(_, a)| a).collect())
    }

    pub fn validate(&self, catalog: &ActivityCatalog, player: &str) -> Result<()> {
        if self.focus_history.len() > 6
            || self.focus_history.iter().any(|f| {
                !catalog.characters.contains(&f.actor)
                    || f.actor == player
                    || f.targets.iter().collect::<BTreeSet<_>>().len() != f.targets.len()
                    || f.targets
                        .iter()
                        .any(|t| t == &f.actor || (!catalog.characters.contains(t) && t != player))
            })
        {
            return Err(invalid("invalid recent focus allocations"));
        }
        if self.version != 1 {
            return Err(invalid("unsupported activity state"));
        }
        if let Some(at) = &self.through_time {
            timestamp(at)?;
        }
        let mut occupied = BTreeSet::new();
        let mut ids = BTreeSet::new();
        let draws: BTreeMap<_, _> = self.draws.iter().map(|d| (&d.id, d)).collect();
        if draws.len() != self.draws.len() {
            return Err(invalid("duplicate draw id"));
        }
        let mut used_draws = BTreeSet::new();
        for a in &self.activities {
            if a.id.trim().is_empty()
                || !ids.insert(&a.id)
                || a.participants.is_empty()
                || (a.status.ongoing() && a.participants.iter().all(|p| p.released_at.is_some()))
                || [
                    &a.location,
                    &a.goal,
                    &a.phase,
                    &a.completion_condition,
                    &a.interruption_condition,
                    &a.continuation,
                ]
                .iter()
                .any(|v| v.trim().is_empty())
                || timestamp(&a.next_check_at)? <= timestamp(&a.started_at)?
            {
                return Err(invalid(
                    "activity requires identity, participants, conditions and positive duration",
                ));
            }
            let mut participants = BTreeSet::new();
            for p in &a.participants {
                if p.actor == player
                    || !catalog.characters.contains(&p.actor)
                    || !participants.insert(&p.actor)
                    || (a.status.ongoing() && p.released_at.is_none() && !occupied.insert(&p.actor))
                {
                    return Err(invalid("invalid or multiply occupied participant"));
                }
                if let Some(at) = &p.released_at
                    && timestamp(at)? < timestamp(&a.started_at)?
                {
                    return Err(invalid("participant cannot leave before activity starts"));
                }
                if let Some(id) = &p.draw_id
                    && (!used_draws.insert(id) || draws.get(id).is_none_or(|d| d.actor != p.actor))
                {
                    return Err(invalid(
                        "draw must belong to participant and be consumed once",
                    ));
                }
            }
        }
        let mut event_ids = BTreeSet::new();
        for e in &self.events {
            timestamp(&e.at)?;
            if e.id.trim().is_empty()
                || !event_ids.insert(&e.id)
                || e.fact.trim().is_empty()
                || e.activity_id.as_ref().is_some_and(|id| !ids.contains(id))
                || e.known_by
                    .iter()
                    .any(|c| c != player && !catalog.characters.contains(c))
            {
                return Err(invalid("invalid world event"));
            }
        }
        Ok(())
    }
}
