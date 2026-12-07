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
mod tests {
    use super::*;
    fn activity(matter: &str, continues: Option<usize>) -> Activity {
        Activity {
            matter: matter.into(),
            participants: vec!["a".into(), "b".into()],
            shortest: Span::FewMinutes,
            longest: Span::QuarterHour,
            duration_basis: DurationBasis::CommonSense,
            continues,
            since: None,
        }
    }
    fn turn(n: usize, a: Activity) -> Turn {
        Turn {
            turn: n,
            activities: vec![a],
            scenes: vec![],
        }
    }
    fn load(turns: &[Turn]) -> Result<State> {
        let mut state = State::default();
        state.refresh(
            turns,
            &turns
                .iter()
                .map(|t| (t.turn, "committed"))
                .collect::<Vec<_>>(),
            &["a".into(), "b".into(), "c".into()],
        )?;
        state.stamp(
            &|n| {
                Some(format!(
                    "2026-10-22T{:02}:{:02}:00Z",
                    10 + n / 12,
                    (n * 5) % 60
                ))
            },
            &|n| Some(format!("2026-10-22T12:{n:02}:00Z")),
        );
        Ok(state)
    }
    #[test]
    fn empty_projection_preserves_boundary_and_cannot_continue_missing_records() {
        let state = State {
            turns: vec![],
            recognized_through_turn: 7,
        };
        let characters = ["a".into(), "b".into()];
        let mut rejected = state.clone();
        assert!(
            rejected
                .refresh(
                    &[turn(8, activity("interaction", Some(0)))],
                    &[(7, "old"), (8, "new")],
                    &characters,
                )
                .is_err()
        );
        assert_eq!(rejected, state);
        let mut scene_continuation = turn(8, activity("interaction", None));
        scene_continuation.scenes.push(ActivityScene {
            matter: "breakfast".into(),
            participants: vec!["a".into(), "b".into()],
            shortest: Span::FewMinutes,
            longest: Span::QuarterHour,
            duration_basis: DurationBasis::CommonSense,
            continues: Some(0),
            since: None,
        });
        assert!(
            rejected
                .refresh(&[scene_continuation], &[(8, "new")], &characters)
                .is_err()
        );
        assert_eq!(rejected, state);

        let mut resumed = state;
        resumed
            .refresh(
                &[turn(8, activity("interaction", None))],
                &[(7, "old"), (8, "new")],
                &characters,
            )
            .unwrap();
        assert_eq!(resumed.recognized_through_turn, 8);
        assert_eq!(resumed.turns.len(), 1);
        assert_eq!(resumed.turns[0].turn, 8);
        assert!(resumed.turns[0].activities[0].since.is_none());
    }
    #[test]
    fn first_turn_without_known_start_uses_committed_observation_and_carries_it() {
        let mut state = State::default();
        state
            .refresh(
                &[
                    turn(1, activity("actual activity", None)),
                    turn(2, activity("same activity", Some(0))),
                ],
                &[(1, "first"), (2, "second")],
                &["a".into(), "b".into()],
            )
            .unwrap();
        state.stamp(&|_| None, &|turn| {
            Some(format!("2026-10-22T10:{turn:02}:00Z"))
        });
        let start = state.turns[1].activities[0].since().unwrap();
        assert_eq!(start.turn, Some(1));
        assert_eq!(start.at, None);
        assert_eq!(start.observed_at.as_deref(), Some("2026-10-22T10:01:00Z"));
    }
    #[test]
    fn same_participants_new_activity_resets_clock_while_explicit_continuation_carries_it() {
        let state = load(&[
            turn(1, activity("discussing breakfast preparation", None)),
            turn(2, activity("discussing breakfast preparation", Some(0))),
            turn(3, activity("inviting a companion to taste tea", None)),
        ])
        .unwrap();
        assert_eq!(state.turns[1].activities[0].since().unwrap().turn, Some(1));
        assert_eq!(state.turns[2].activities[0].since().unwrap().turn, Some(3));
        assert_eq!(
            state.turns[2].activities[0].since().unwrap().at.as_deref(),
            Some("2026-10-22T10:15:00Z")
        );
    }
    #[test]
    fn stated_duration_updates_a_continuing_activity_and_common_sense_does_not() {
        let mut second = activity("continued", Some(0));
        second.shortest = Span::Hour;
        second.longest = Span::Hours;
        let mut third = second.clone();
        third.duration_basis = DurationBasis::Stated;
        let state = load(&[
            turn(1, activity("start", None)),
            turn(2, second),
            turn(3, third),
        ])
        .unwrap();
        assert_eq!(
            state.turns[1].activities[0]
                .since()
                .unwrap()
                .estimate
                .longest,
            Span::QuarterHour
        );
        assert_eq!(
            state.turns[2].activities[0]
                .since()
                .unwrap()
                .estimate
                .longest,
            Span::Hours
        );
        assert_eq!(state.turns[2].activities[0].since().unwrap().turn, Some(1));
    }
    #[test]
    fn invalid_continuations_participants_and_injected_starts_fail_atomically() {
        let initial = load(&[turn(1, activity("start", None))]).unwrap();
        let mut invalids = vec![activity("bad", Some(1))];
        let mut a = activity("bad", Some(0));
        a.participants = vec!["c".into()];
        invalids.push(a);
        let mut a = activity("bad", None);
        a.participants.push("a".into());
        invalids.push(a);
        let mut a = activity("bad", None);
        a.shortest = Span::Hours;
        invalids.push(a);
        let mut a = activity("bad", None);
        a.since = Some(ActivityStart {
            turn: Some(1),
            at: None,
            observed_at: None,
            estimate: Estimate {
                shortest: Span::FewMinutes,
                longest: Span::QuarterHour,
            },
        });
        invalids.push(a);
        for a in invalids {
            let mut state = initial.clone();
            assert!(
                state
                    .refresh(
                        &[turn(2, a)],
                        &[(1, "committed"), (2, "committed")],
                        &["a".into(), "b".into(), "c".into()]
                    )
                    .is_err()
            );
            assert_eq!(state, initial);
        }
        assert!(
            load(&[
                turn(1, activity("start", None)),
                turn(3, activity("gap", Some(0)))
            ])
            .is_err()
        );
        let mut second = turn(2, activity("first continuation", Some(0)));
        second
            .activities
            .push(activity("duplicate continuation", Some(0)));
        assert!(load(&[turn(1, activity("start", None)), second]).is_err());
    }
    #[test]
    fn a_large_initial_batch_carries_start_before_trimming_history() {
        let turns: Vec<_> = (1..=12)
            .map(|n| turn(n, activity("same activity", (n > 1).then_some(0))))
            .collect();
        let state = load(&turns).unwrap();
        assert_eq!(state.turns.len(), 8);
        assert_eq!(
            state.turns.last().unwrap().activities[0]
                .since()
                .unwrap()
                .turn,
            Some(1)
        );
    }
    #[test]
    fn solitary_actions_are_not_accepted_or_used_as_direct_interaction_occupancy() {
        let mut alone = activity("drinking tea alone", None);
        alone.participants.truncate(1);
        assert!(load(&[turn(1, alone.clone())]).is_err());
        // Occupancy has the same participant requirement as ordinary recognition.
        let state = State {
            turns: vec![turn(1, alone)],
            recognized_through_turn: 1,
        };
        assert_eq!(state.current_activities().count(), 0);
    }
    #[test]
    fn scene_continuity_is_separate_and_cannot_duplicate_a_person() {
        let scene = |matter: &str, continues| ActivityScene {
            matter: matter.into(),
            participants: vec!["a".into(), "b".into()],
            shortest: Span::QuarterHour,
            longest: Span::Hour,
            duration_basis: DurationBasis::CommonSense,
            continues,
            since: None,
        };
        let mut first = turn(1, activity("talk", None));
        first.scenes = vec![scene("breakfast", None)];
        let mut second = turn(2, activity("new conversation", None));
        second.scenes = vec![scene("breakfast", Some(0))];
        let state = load(&[first.clone(), second.clone()]).unwrap();
        assert_eq!(state.scene_of("a").unwrap().since().unwrap().turn, Some(1));
        assert_eq!(state.turns[1].activities[0].since().unwrap().turn, Some(2));
        second.scenes.push(scene("another occasion", None));
        assert!(load(&[first, second]).is_err());
    }
    #[test]
    fn activity_start_is_strict_and_activity_since_omits_from_schema() {
        let start = serde_json::json!({
            "turn": 1,
            "at": "2026-10-22T10:00:00Z",
            "observed_at": null,
            "estimate": { "shortest": "few_minutes", "longest": "quarter_hour" }
        });
        assert!(serde_json::from_value::<ActivityStart>(start.clone()).is_ok());
        let mut extra = start.clone();
        extra["legacy"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ActivityStart>(extra).is_err());
        let mut null_estimate = start;
        null_estimate["estimate"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<ActivityStart>(null_estimate).is_err());

        let activity_json = serde_json::json!({
            "matter": "tea",
            "participants": ["a", "b"],
            "shortest": "few_minutes",
            "longest": "quarter_hour",
            "duration_basis": "common_sense",
            "continues": null
        });
        let decoded: Activity = serde_json::from_value(activity_json).unwrap();
        assert!(decoded.since.is_none());
        let schema = serde_json::to_value(schemars::schema_for!(Activity)).unwrap();
        assert!(schema["properties"].get("since").is_none());
        let scene_schema = serde_json::to_value(schemars::schema_for!(ActivityScene)).unwrap();
        assert!(scene_schema["properties"].get("since").is_none());
    }
}
