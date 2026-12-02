//! Sparse background authorship. No checkpoint simulation or foreground activity registry.
use crate::components::error::Error;
use crate::components::error::Result;
use crate::components::turns::time::timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct BackgroundState {
    pub actors: BTreeMap<String, BackgroundAction>,
    pub foreground: Vec<String>,
}

/// Model-facing background actor state without duplicating the actor name inside map values.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ActorStateView<'a> {
    pub location: &'a str,
    pub action: &'a str,
}

/// Model-facing projection of `BackgroundState` (omits redundant nested `actor` keys).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BackgroundStateView<'a> {
    pub actors: BTreeMap<&'a str, ActorStateView<'a>>,
    pub foreground: &'a [String],
}

impl BackgroundState {
    pub fn view(&self) -> BackgroundStateView<'_> {
        BackgroundStateView {
            actors: self
                .actors
                .iter()
                .map(|(name, action)| {
                    (
                        name.as_str(),
                        ActorStateView {
                            location: &action.location,
                            action: &action.action,
                        },
                    )
                })
                .collect(),
            foreground: &self.foreground,
        }
    }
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
mod tests {
    use super::*;
    const NOW: &str = "2026-10-01T08:00:00Z";
    fn update() -> BackgroundUpdate {
        BackgroundUpdate {
            target_time: NOW.into(),
            foreground: vec!["a".into()],
            updates: vec![BackgroundAction {
                actor: "b".into(),
                location: "卧室".into(),
                action: "睡觉".into(),
            }],
            visible: vec![],
        }
    }
    fn cast() -> Vec<String> {
        vec!["a".into(), "b".into(), "player".into()]
    }
    #[test]
    fn sparse_updates_author_changes_without_waiting_for_foreground_prose() {
        let state = BackgroundState::default()
            .apply(&update(), &cast(), "player", NOW)
            .unwrap();
        let mut u = update();
        u.updates.clear();
        assert_eq!(state.apply(&u, &cast(), "player", NOW).unwrap(), state);
        u.updates.push(BackgroundAction {
            actor: "b".into(),
            location: "卧室".into(),
            action: "醒来，收好被子后挑选今天想穿的衣服".into(),
        });
        let next = state.apply(&u, &cast(), "player", NOW).unwrap();
        assert!(next.actors["b"].action.contains("醒来"));
        assert_eq!(state.actors["b"].action, "睡觉");
    }
    #[test]
    fn arrival_requires_perception_and_removes_offscreen_state() {
        let state = BackgroundState::default()
            .apply(&update(), &cast(), "player", NOW)
            .unwrap();
        let mut u = update();
        u.updates.clear();
        u.foreground.push("b".into());
        let err = state.apply(&u, &cast(), "player", NOW).unwrap_err();
        assert!(
            err.to_string()
                .contains("moved from offscreen background.actors into foreground")
        );
        assert!(err.to_string().contains("\"b\""));
        u.visible.push(Perceptible {
            actor: "b".into(),
            observation: "走进起居室".into(),
            perception_basis: "玩家可以看见门口".into(),
        });
        assert!(
            state
                .apply(&u, &cast(), "player", NOW)
                .unwrap()
                .actors
                .is_empty()
        );
    }
    #[test]
    fn jump_requires_endpoint_coverage_not_replayed_intermediate_events() {
        let state = BackgroundState::default()
            .apply(&update(), &cast(), "player", NOW)
            .unwrap();
        let mut u = update();
        u.target_time = "2026-10-02T08:00:00Z".into();
        u.updates.clear();
        assert!(state.apply(&u, &cast(), "player", NOW).is_err());
        u.updates.push(BackgroundAction {
            actor: "b".into(),
            location: "厨房".into(),
            action: "正在烤面包".into(),
        });
        let next = state.apply(&u, &cast(), "player", NOW).unwrap();
        assert_eq!(next.actors.len(), 1);
        assert_eq!(next.actors["b"].action, "正在烤面包");
        u.foreground.push("player".into());
        assert!(state.apply(&u, &cast(), "player", NOW).is_err());
    }
    #[test]
    fn pair_in_scene_handles_player_and_offscreen_counterparts() {
        let state = BackgroundState {
            actors: BTreeMap::new(),
            foreground: vec!["a".into(), "c".into()],
        };
        assert!(state.has_pair_in_scene("player", "a", "player"));
        assert!(state.has_pair_in_scene("player", "a", "c"));
        assert!(!state.has_pair_in_scene("player", "a", "b"));
        assert!(!state.has_pair_in_scene("player", "b", "player"));
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackgroundAction {
    pub actor: String,
    pub location: String,
    /// Current autonomous action, motive and any meaningful unresolved constraint, concisely.
    pub action: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Perceptible {
    pub actor: String,
    pub observation: String,
    pub perception_basis: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackgroundUpdate {
    pub target_time: String,
    pub foreground: Vec<String>,
    /// Normal turn: changed background actors only. Jump: all endpoint background actors.
    pub updates: Vec<BackgroundAction>,
    pub visible: Vec<Perceptible>,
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
            next.actors.insert(a.actor.clone(), a.clone());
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
        Ok(next)
    }
}
