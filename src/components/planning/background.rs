//! Sparse background authorship. No checkpoint simulation or foreground activity registry.
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::turns::time::timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackgroundUpdateRecord {
    pub at: String,
    pub location: String,
    pub action: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OffscreenActorState {
    pub location: String,
    pub action: String,
    pub offscreen_since: String,
    pub updated_at: String,
    pub prior_updates: Vec<BackgroundUpdateRecord>,
}

impl OffscreenActorState {
    pub fn new(
        location: impl Into<String>,
        action: impl Into<String>,
        at: impl Into<String>,
    ) -> Self {
        let at = at.into();
        Self {
            location: location.into(),
            action: action.into(),
            offscreen_since: at.clone(),
            updated_at: at,
            prior_updates: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(deny_unknown_fields)]
pub struct BackgroundState {
    pub actors: BTreeMap<String, OffscreenActorState>,
    pub foreground: Vec<String>,
}

fn is_empty_slice<T>(slice: &[T]) -> bool {
    slice.is_empty()
}

/// Model-facing background actor state for Review (strips offscreen timing and stint history).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ActorStateView<'a> {
    pub location: &'a str,
    pub action: &'a str,
}

/// Model-facing projection of `BackgroundState` for Review.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BackgroundStateView<'a> {
    pub actors: BTreeMap<&'a str, ActorStateView<'a>>,
    pub foreground: &'a [String],
}

/// Planner-only view of one offscreen actor including stint timestamps and prior updates.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PlanningActorStateView<'a> {
    pub location: &'a str,
    pub action: &'a str,
    pub offscreen_since: &'a str,
    pub updated_at: &'a str,
    #[serde(skip_serializing_if = "is_empty_slice")]
    pub prior_updates: &'a [BackgroundUpdateRecord],
}

/// Planner-only projection of `BackgroundState` scoped strictly to `background_update`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BackgroundPlanningView<'a> {
    pub actors: BTreeMap<&'a str, PlanningActorStateView<'a>>,
    pub foreground: &'a [String],
}

impl BackgroundState {
    pub fn view(&self) -> BackgroundStateView<'_> {
        BackgroundStateView {
            actors: self
                .actors
                .iter()
                .map(|(name, actor)| {
                    (
                        name.as_str(),
                        ActorStateView {
                            location: &actor.location,
                            action: &actor.action,
                        },
                    )
                })
                .collect(),
            foreground: &self.foreground,
        }
    }

    pub fn planning_view(&self) -> BackgroundPlanningView<'_> {
        BackgroundPlanningView {
            actors: self
                .actors
                .iter()
                .map(|(name, actor)| {
                    (
                        name.as_str(),
                        PlanningActorStateView {
                            location: &actor.location,
                            action: &actor.action,
                            offscreen_since: &actor.offscreen_since,
                            updated_at: &actor.updated_at,
                            prior_updates: &actor.prior_updates,
                        },
                    )
                })
                .collect(),
            foreground: &self.foreground,
        }
    }
}

pub(super) fn check_decoded_actors(actors: &BTreeMap<String, OffscreenActorState>) -> Result<()> {
    use serde::de::Error as _;
    for (name, actor) in actors {
        if name.trim().is_empty()
            || actor.location.trim().is_empty()
            || actor.action.trim().is_empty()
        {
            return Err(Error::InvalidStoredPlanningState(
                serde_json::Error::custom("background actor name, location, and action must be non-blank"),
            ));
        }
        let since = timestamp(&actor.offscreen_since)?;
        let updated = timestamp(&actor.updated_at)?;
        if since > updated {
            return Err(Error::InvalidWorldTime(format!(
                "offscreen_since {} cannot exceed updated_at {} for actor {:?}",
                actor.offscreen_since, actor.updated_at, name
            )));
        }
        let mut cursor = since;
        for record in &actor.prior_updates {
            if record.location.trim().is_empty() || record.action.trim().is_empty() {
                return Err(Error::InvalidStoredPlanningState(
                    serde_json::Error::custom("background prior_updates location and action must be non-blank"),
                ));
            }
            let at = timestamp(&record.at)?;
            if at < cursor || at > updated {
                return Err(Error::InvalidWorldTime(format!(
                    "prior_updates timestamp {} out of range [{}, {}] for actor {:?}",
                    record.at, actor.offscreen_since, actor.updated_at, name
                )));
            }
            cursor = at;
        }
    }
    Ok(())
}

pub fn pair_in_scene(foreground: &[String], player: &str, actor: &str, counterpart: &str) -> bool {
    foreground.iter().any(|a| a == actor)
        && (counterpart == player || foreground.iter().any(|a| a == counterpart))
}

impl BackgroundState {
    pub fn has_pair_in_scene(&self, player: &str, actor: &str, counterpart: &str) -> bool {
        pair_in_scene(&self.foreground, player, actor, counterpart)
    }
}

#[cfg(test)]
#[path = "background_tests.rs"]
mod tests;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackgroundAction {
    pub actor: String,
    pub location: String,
    // Current autonomous action, motive and any meaningful unresolved constraint, concisely.
    pub action: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Perceptible {
    pub actor: String,
    pub observation: String,
    pub perception_basis: String,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OffscreenExitReason {
    PlayerLeft,
    LeftInPriorTurn,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OffscreenExit {
    pub actor: String,
    pub reason: OffscreenExitReason,
    pub basis: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackgroundUpdate {
    pub target_time: String,
    pub foreground: Vec<String>,
    // Normal turn: changed background actors only. Jump: all endpoint background actors.
    pub updates: Vec<BackgroundAction>,
    pub visible: Vec<Perceptible>,
    // Non-jump exits from previous foreground caused by player movement or prior-turn departure.
    pub offscreen_exits: Vec<OffscreenExit>,
}
impl BackgroundUpdate {
    /// A jump advances past the previously committed narrative endpoint.
    pub fn advances_time_from(&self, committed_time: &str) -> Result<bool> {
        Ok(timestamp(&self.target_time)? > timestamp(committed_time)?)
    }
}
impl BackgroundState {
    pub fn apply(
        &self,
        update: &BackgroundUpdate,
        characters: &[String],
        player: &str,
        committed_time: &str,
    ) -> Result<Self> {
        let invalid =
            |detail: String| Error::InvalidModelOutput(format!("background planner: {detail}"));
        let jump = update.advances_time_from(committed_time)?;
        if timestamp(&update.target_time)? < timestamp(committed_time)? {
            return Err(invalid(format!(
                "target_time {} cannot precede committed_time {committed_time}",
                update.target_time
            )));
        }
        let npcs: BTreeSet<_> = characters.iter().filter(|a| a.as_str() != player).collect();
        let foreground: BTreeSet<_> = update.foreground.iter().collect();
        if foreground.len() != update.foreground.len() || !foreground.is_subset(&npcs) {
            return Err(invalid(
                "foreground must contain unique known NPC names excluding the player character"
                    .into(),
            ));
        }
        let mut next = if jump { Self::default() } else { self.clone() };
        let target_ts = timestamp(&update.target_time)?;
        let mut changed = BTreeSet::new();
        for a in &update.updates {
            if !npcs.contains(&a.actor)
                || !changed.insert(&a.actor)
                || a.location.trim().is_empty()
                || a.action.trim().is_empty()
                || foreground.contains(&a.actor)
            {
                return Err(invalid(format!(
                    "updates entry for {:?} must be a unique non-blank offscreen NPC not in foreground",
                    a.actor
                )));
            }
            if let Some(existing) = next.actors.get_mut(&a.actor) {
                if target_ts < timestamp(&existing.updated_at)? {
                    return Err(invalid(format!(
                        "target_time {} cannot precede existing updated_at {} for {:?}",
                        update.target_time, existing.updated_at, a.actor
                    )));
                }
                if existing.location != a.location || existing.action != a.action {
                    let prev_location =
                        std::mem::replace(&mut existing.location, a.location.clone());
                    let prev_action = std::mem::replace(&mut existing.action, a.action.clone());
                    let prev_updated_at =
                        std::mem::replace(&mut existing.updated_at, update.target_time.clone());
                    existing.prior_updates.push(BackgroundUpdateRecord {
                        at: prev_updated_at,
                        location: prev_location,
                        action: prev_action,
                    });
                }
            } else {
                next.actors.insert(
                    a.actor.clone(),
                    OffscreenActorState::new(
                        a.location.clone(),
                        a.action.clone(),
                        update.target_time.clone(),
                    ),
                );
            }
        }
        next.actors.retain(|a, _| !foreground.contains(a));
        next.foreground.clone_from(&update.foreground);
        let covered: BTreeSet<_> = next
            .actors
            .keys()
            .chain(next.foreground.iter())
            .collect();
        if covered != npcs {
            let missing: Vec<&str> = npcs.difference(&covered).map(|s| s.as_str()).collect();
            return Err(invalid(format!(
                "cast coverage mismatch: every offscreen NPC must be covered in updates on init/jump (missing: {missing:?})"
            )));
        }
        let mut visible = BTreeSet::new();
        for v in &update.visible {
            if !npcs.contains(&v.actor)
                || !visible.insert(&v.actor)
                || v.observation.trim().is_empty()
                || v.perception_basis.trim().is_empty()
            {
                return Err(invalid(format!(
                    "visible entry for {:?} must be a unique known NPC with non-blank observation and perception_basis",
                    v.actor
                )));
            }
        }
        // Newly foreground actors need a visible entrance (or an explicit input/history basis).
        let missing_visible: Vec<&str> = update
            .foreground
            .iter()
            .filter(|a| self.actors.contains_key(a.as_str()) && !visible.contains(a))
            .map(String::as_str)
            .collect();
        if !missing_visible.is_empty() {
            return Err(invalid(format!(
                "actor(s) {missing_visible:?} moved from offscreen background.actors into foreground and require a matching entry in visible with observation and perception_basis (citing the entrance, prior committed narrative, or current input basis)"
            )));
        }
        let prev_foreground: BTreeSet<&str> = self.foreground.iter().map(String::as_str).collect();
        let mut offscreen_exits = BTreeSet::new();
        for exit in &update.offscreen_exits {
            if !npcs.contains(&exit.actor)
                || !offscreen_exits.insert(&exit.actor)
                || exit.basis.trim().is_empty()
                || foreground.contains(&exit.actor)
                || visible.contains(&exit.actor)
                || !prev_foreground.contains(exit.actor.as_str())
            {
                return Err(invalid(format!(
                    "offscreen_exits entry for {:?} must be a unique previous-foreground NPC not in foreground or visible with a non-blank basis",
                    exit.actor
                )));
            }
        }
        if !jump {
            let missing_exit: Vec<&str> = self
                .foreground
                .iter()
                .filter(|a| {
                    !foreground.contains(a)
                        && !visible.contains(a)
                        && !offscreen_exits.contains(a)
                })
                .map(String::as_str)
                .collect();
            if !missing_exit.is_empty() {
                return Err(invalid(format!(
                    "actor(s) {missing_exit:?} moved from foreground into background.actors without an exit record: keep them in foreground if they have not visibly left yet, add a matching entry in visible for a perceptible current-turn departure, or add a matching entry in offscreen_exits with reason player_left or left_in_prior_turn and basis"
                )));
            }
        }
        Ok(next)
    }
}
