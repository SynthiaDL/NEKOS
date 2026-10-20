//! Sparse background authorship. No checkpoint simulation or foreground activity registry.
use crate::{
    Error, Result,
    domain::{
        drama::{AppearanceBatch, InterventionAssessment},
        world::timestamp,
    },
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct BackgroundState {
    pub actors: BTreeMap<String, BackgroundAction>,
    pub foreground: Vec<String>,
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
        assert!(state.apply(&u, &cast(), "player", NOW).is_err());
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
/// Internal merge of independently generated components; applied atomically.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackgroundOutput {
    pub background: BackgroundUpdate,
    pub drama: Option<InterventionAssessment>,
    pub appearances: Vec<AppearanceBatch>,
}
/// Recognition is independent of this turn's authored offscreen endpoint.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DramaOutput {
    pub drama: Option<InterventionAssessment>,
    pub appearances: Vec<AppearanceBatch>,
}
impl BackgroundState {
    pub fn apply(
        &self,
        update: &BackgroundUpdate,
        characters: &[String],
        player: &str,
        committed_time: &str,
    ) -> Result<Self> {
        let invalid = || {
            Error::InvalidModelOutput(
                "background planner: invalid endpoint, cast coverage or perception".into(),
            )
        };
        let jump = timestamp(&update.target_time)? > timestamp(committed_time)?;
        if timestamp(&update.target_time)? < timestamp(committed_time)? {
            return Err(invalid());
        }
        let npcs: BTreeSet<_> = characters.iter().filter(|a| a.as_str() != player).collect();
        let foreground: BTreeSet<_> = update.foreground.iter().collect();
        if foreground.len() != update.foreground.len() || !foreground.is_subset(&npcs) {
            return Err(invalid());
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
                return Err(invalid());
            }
            next.actors.insert(a.actor.clone(), a.clone());
        }
        next.actors.retain(|a, _| !foreground.contains(a));
        next.foreground.clone_from(&update.foreground);
        if next
            .actors
            .keys()
            .chain(next.foreground.iter())
            .collect::<BTreeSet<_>>()
            != npcs
        {
            return Err(invalid());
        }
        let mut visible = BTreeSet::new();
        for v in &update.visible {
            if !npcs.contains(&v.actor)
                || !visible.insert(&v.actor)
                || v.observation.trim().is_empty()
                || v.perception_basis.trim().is_empty()
            {
                return Err(invalid());
            }
        }
        // Newly foreground actors need a visible entrance (or an explicit input/history basis).
        if update
            .foreground
            .iter()
            .any(|a| self.actors.contains_key(a) && !visible.contains(a))
        {
            return Err(invalid());
        }
        Ok(next)
    }
}
