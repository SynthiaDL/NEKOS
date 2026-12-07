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
            offscreen_exits: vec![],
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
    fn departure_requires_visible_or_offscreen_exit_and_validates_exit_entries() {
        let state = BackgroundState::default()
            .apply(&update(), &cast(), "player", NOW)
            .unwrap();
        let exit_action = BackgroundAction {
            actor: "a".into(),
            location: "厨房".into(),
            action: "准备点心".into(),
        };
        let base_exit = || BackgroundUpdate {
            target_time: NOW.into(),
            foreground: vec![],
            updates: vec![exit_action.clone()],
            visible: vec![],
            offscreen_exits: vec![],
        };

        // Silent foreground -> background exit on normal turn is rejected.
        let err = state.apply(&base_exit(), &cast(), "player", NOW).unwrap_err();
        assert!(
            err.to_string()
                .contains("moved from foreground into background.actors without an exit record")
        );
        assert!(err.to_string().contains("\"a\""));

        // Perceptible current-turn departure via `visible` succeeds.
        let mut via_visible = base_exit();
        via_visible.visible.push(Perceptible {
            actor: "a".into(),
            observation: "转身走向厨房准备点心".into(),
            perception_basis: "起居室可直接看见她离开".into(),
        });
        let next_visible = state.apply(&via_visible, &cast(), "player", NOW).unwrap();
        assert!(next_visible.foreground.is_empty());
        assert_eq!(next_visible.actors["a"].location, "厨房");

        // Non-visible exit via `offscreen_exits` succeeds for both PlayerLeft and LeftInPriorTurn.
        for reason in [
            OffscreenExitReason::PlayerLeft,
            OffscreenExitReason::LeftInPriorTurn,
        ] {
            let mut via_offscreen = base_exit();
            via_offscreen.offscreen_exits.push(OffscreenExit {
                actor: "a".into(),
                reason,
                basis: "上一轮正文已写她离开，或玩家离开原房间".into(),
            });
            let next = state.apply(&via_offscreen, &cast(), "player", NOW).unwrap();
            assert!(next.foreground.is_empty());
            assert_eq!(next.actors["a"].location, "厨房");
        }

        // Overlap between `visible` and `offscreen_exits` is rejected.
        let mut overlap = via_visible.clone();
        overlap.offscreen_exits.push(OffscreenExit {
            actor: "a".into(),
            reason: OffscreenExitReason::LeftInPriorTurn,
            basis: "重复登记".into(),
        });
        assert!(state.apply(&overlap, &cast(), "player", NOW).is_err());

        // Blank basis is rejected.
        let mut blank_basis = base_exit();
        blank_basis.offscreen_exits.push(OffscreenExit {
            actor: "a".into(),
            reason: OffscreenExitReason::PlayerLeft,
            basis: "   ".into(),
        });
        assert!(state.apply(&blank_basis, &cast(), "player", NOW).is_err());

        // Actor already offscreen (not in previous foreground) cannot be listed in `offscreen_exits`.
        let mut not_prev_fg = update();
        not_prev_fg.updates.clear();
        not_prev_fg.offscreen_exits.push(OffscreenExit {
            actor: "b".into(),
            reason: OffscreenExitReason::LeftInPriorTurn,
            basis: "b 本就不在前台".into(),
        });
        assert!(state.apply(&not_prev_fg, &cast(), "player", NOW).is_err());

        // Actor remaining in foreground cannot be listed in `offscreen_exits`.
        let mut still_fg = update();
        still_fg.updates.clear();
        still_fg.offscreen_exits.push(OffscreenExit {
            actor: "a".into(),
            reason: OffscreenExitReason::PlayerLeft,
            basis: "a 仍在前台".into(),
        });
        assert!(state.apply(&still_fg, &cast(), "player", NOW).is_err());

        // Duplicate actor in `offscreen_exits` is rejected.
        let mut duplicate = base_exit();
        duplicate.offscreen_exits.push(OffscreenExit {
            actor: "a".into(),
            reason: OffscreenExitReason::PlayerLeft,
            basis: "玩家离开".into(),
        });
        duplicate.offscreen_exits.push(OffscreenExit {
            actor: "a".into(),
            reason: OffscreenExitReason::PlayerLeft,
            basis: "重复".into(),
        });
        assert!(state.apply(&duplicate, &cast(), "player", NOW).is_err());

        // Time-jump turn does not require `visible` or `offscreen_exits` for foreground -> background.
        let jump_update = BackgroundUpdate {
            target_time: "2026-10-01T09:00:00Z".into(),
            foreground: vec![],
            updates: vec![
                exit_action,
                BackgroundAction {
                    actor: "b".into(),
                    location: "卧室".into(),
                    action: "刚睡醒".into(),
                },
            ],
            visible: vec![],
            offscreen_exits: vec![],
        };
        let jumped = state.apply(&jump_update, &cast(), "player", NOW).unwrap();
        assert!(jumped.foreground.is_empty());
        assert_eq!(jumped.actors.len(), 2);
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
    fn offscreen_timing_tracks_stint_trajectory_deduplicates_echoes_and_resets_on_reentry_or_jump() {
        let t0 = "2026-10-01T08:00:00Z";
        let t1 = "2026-10-01T08:05:00Z";
        let t2 = "2026-10-01T08:12:00Z";
        let t3 = "2026-10-01T08:15:00Z";
        let t4 = "2026-10-01T08:20:00Z";
        let t5 = "2026-10-01T09:30:00Z";

        // Initial placement sets offscreen_since == updated_at and empty prior_updates.
        let s0 = BackgroundState::default()
            .apply(&update(), &cast(), "player", t0)
            .unwrap();
        assert_eq!(s0.actors["b"].offscreen_since, t0);
        assert_eq!(s0.actors["b"].updated_at, t0);
        assert!(s0.actors["b"].prior_updates.is_empty());

        // Identical (location, action) echo must not reset updated_at or push duplicate history.
        let echo = BackgroundUpdate {
            target_time: t1.into(),
            foreground: vec!["a".into()],
            updates: vec![BackgroundAction {
                actor: "b".into(),
                location: "卧室".into(),
                action: "睡觉".into(),
            }],
            visible: vec![],
            offscreen_exits: vec![],
        };
        let s1 = s0.apply(&echo, &cast(), "player", t1).unwrap();
        assert_eq!(s1.actors["b"].offscreen_since, t0);
        assert_eq!(s1.actors["b"].updated_at, t0);
        assert!(s1.actors["b"].prior_updates.is_empty());

        // Real change archives previous (at, location, action) into prior_updates.
        let move1 = BackgroundUpdate {
            target_time: t2.into(),
            foreground: vec!["a".into()],
            updates: vec![BackgroundAction {
                actor: "b".into(),
                location: "走廊".into(),
                action: "走向厨房".into(),
            }],
            visible: vec![],
            offscreen_exits: vec![],
        };
        let s2 = s1.apply(&move1, &cast(), "player", t2).unwrap();
        assert_eq!(s2.actors["b"].offscreen_since, t0);
        assert_eq!(s2.actors["b"].updated_at, t2);
        assert_eq!(
            s2.actors["b"].prior_updates,
            vec![BackgroundUpdateRecord {
                at: t0.into(),
                location: "卧室".into(),
                action: "睡觉".into(),
            }]
        );

        // View separation: review view strips timing/history; planning_view includes them (and omits empty prior_updates).
        let review_json = serde_json::to_value(s2.view()).unwrap();
        assert!(review_json["actors"]["b"].get("offscreen_since").is_none());
        assert!(review_json["actors"]["b"].get("updated_at").is_none());
        assert!(review_json["actors"]["b"].get("prior_updates").is_none());
        let planning_json = serde_json::to_value(s2.planning_view()).unwrap();
        assert_eq!(planning_json["actors"]["b"]["offscreen_since"], t0);
        assert_eq!(planning_json["actors"]["b"]["updated_at"], t2);
        assert_eq!(
            planning_json["actors"]["b"]["prior_updates"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let initial_planning_json = serde_json::to_value(s0.planning_view()).unwrap();
        assert!(
            initial_planning_json["actors"]["b"]
                .get("prior_updates")
                .is_none()
        );

        // Entering foreground drops offscreen stint; later exit starts a fresh stint.
        let enter_fg = BackgroundUpdate {
            target_time: t3.into(),
            foreground: vec!["a".into(), "b".into()],
            updates: vec![],
            visible: vec![Perceptible {
                actor: "b".into(),
                observation: "走进起居室".into(),
                perception_basis: "客厅门口可见".into(),
            }],
            offscreen_exits: vec![],
        };
        let s3 = s2.apply(&enter_fg, &cast(), "player", t3).unwrap();
        assert!(s3.actors.is_empty());

        let leave_fg = BackgroundUpdate {
            target_time: t4.into(),
            foreground: vec!["a".into()],
            updates: vec![BackgroundAction {
                actor: "b".into(),
                location: "院子".into(),
                action: "浇花".into(),
            }],
            visible: vec![Perceptible {
                actor: "b".into(),
                observation: "出门去院子浇花".into(),
                perception_basis: "当面可见".into(),
            }],
            offscreen_exits: vec![],
        };
        let s4 = s3.apply(&leave_fg, &cast(), "player", t4).unwrap();
        assert_eq!(s4.actors["b"].offscreen_since, t4);
        assert_eq!(s4.actors["b"].updated_at, t4);
        assert!(s4.actors["b"].prior_updates.is_empty());

        // Time jump resets offscreen_since, updated_at, and clears prior_updates.
        let jump = BackgroundUpdate {
            target_time: t5.into(),
            foreground: vec!["a".into()],
            updates: vec![BackgroundAction {
                actor: "b".into(),
                location: "厨房".into(),
                action: "准备早茶".into(),
            }],
            visible: vec![],
            offscreen_exits: vec![],
        };
        let s5 = s2.apply(&jump, &cast(), "player", t2).unwrap();
        assert_eq!(s5.actors["b"].offscreen_since, t5);
        assert_eq!(s5.actors["b"].updated_at, t5);
        assert!(s5.actors["b"].prior_updates.is_empty());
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
    #[test]
    fn background_state_rejects_unknown_fields() {
        let valid = serde_json::json!({"actors": {}, "foreground": []});
        assert!(serde_json::from_value::<BackgroundState>(valid).is_ok());
        let invalid = serde_json::json!({"actors": {}, "foreground": [], "extra": 1});
        assert!(serde_json::from_value::<BackgroundState>(invalid).is_err());
    }
}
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
