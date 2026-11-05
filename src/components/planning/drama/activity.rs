//! Committed activity and occasion facts for ordinary casting constraints.
use crate::components::error::{Error, Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
fn invalid(message: &str) -> Error {
    Error::InvalidModelOutput(format!("interaction activity: {message}"))
}
/// One end of a recognized plausible length, ordered from shortest to longest.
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
pub struct ActivityStart {
    pub turn: Option<usize>,
    pub at: Option<String>,
    /// First confirmed observation; a duration lower bound, never a claimed real start.
    pub observed_at: Option<String>,
    pub estimate: Option<Estimate>,
}
/// A larger occasion several people are part of, such as breakfast, a nap or a queue; not a
/// conversation or a gesture. It bounds when someone may plausibly walk away from it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityScene {
    pub matter: String,
    pub participants: Vec<String>,
    pub shortest: Span,
    pub longest: Span,
    pub duration_basis: DurationBasis,
    /// Index of the same occasion in the previous turn's scenes; null when it begins here.
    pub continues: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub since: Option<ActivityStart>,
}
impl ActivityScene {
    pub fn estimate(&self) -> Estimate {
        Estimate {
            shortest: self.shortest,
            longest: self.longest,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RequiredActor {
    pub actor: String,
    pub reason: String,
}
/// An NPC's concrete request to another NPC in the latest committed turn, not yet answered.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PendingRequest {
    pub from: String,
    pub to: String,
    pub request: String,
    pub turn: usize,
}
impl PendingRequest {
    pub fn validate(&self, npcs: &[String], latest: usize) -> Result<()> {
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
/// A concrete direct interaction; sharing an occasion is represented by a scene instead.
pub struct Activity {
    pub matter: String,
    #[schemars(length(min = 2))]
    pub participants: Vec<String>,
    pub shortest: Span,
    pub longest: Span,
    pub duration_basis: DurationBasis,
    /// Index of the same activity in the immediately previous committed turn.
    pub continues: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub since: Option<ActivityStart>,
}
impl Activity {
    pub fn since(&self) -> Option<&ActivityStart> {
        self.since.as_ref()
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub turn: usize,
    pub activities: Vec<Activity>,
    pub scenes: Vec<ActivityScene>,
}
/// One-time verification of legacy activities at their already recognized boundary.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ActivityRecheck {
    pub turn: usize,
    pub activities: Vec<RecheckedActivity>,
    pub scenes: Vec<RecheckedScene>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecheckedActivity {
    pub activity: Activity,
    /// Index in the old activity batch at this same boundary, if it is the same real activity.
    #[schemars(required)]
    pub previous: Option<usize>,
    /// True only when committed evidence confirms the old recorded start.
    pub start_confirmed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecheckedScene {
    pub scene: ActivityScene,
    #[schemars(required)]
    pub previous: Option<usize>,
    pub start_confirmed: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct State {
    /// Historical activity records need explicit fact verification before reuse.
    pub recheck_required: bool,
    pub turns: Vec<Turn>,
    #[serde(rename = "through")]
    pub recognized_through_turn: usize,
}
fn rechecked_start(
    old: Option<&ActivityStart>,
    confirmed: bool,
    estimate: Estimate,
) -> Result<ActivityStart> {
    if confirmed {
        let old = old
            .filter(|s| s.turn.is_some())
            .ok_or_else(|| invalid("confirmed legacy start requires a known old start"))?;
        Ok(old.clone())
    } else {
        Ok(ActivityStart {
            turn: None,
            at: None,
            observed_at: None,
            estimate: Some(estimate),
        })
    }
}

impl State {
    /// Recheck facts without changing the recognized boundary or inventing start times.
    pub fn rechecked(mut self, review: &ActivityRecheck, characters: &[String]) -> Result<Self> {
        if !self.recheck_required || review.turn != self.recognized_through_turn {
            return Err(invalid(
                "legacy recheck must target the required recognized boundary",
            ));
        }
        let old = self.turns.last().filter(|t| t.turn == review.turn);
        let mut batch = Turn {
            turn: review.turn,
            activities: review
                .activities
                .iter()
                .map(|a| a.activity.clone())
                .collect(),
            scenes: review.scenes.iter().map(|a| a.scene.clone()).collect(),
        };
        // Reuse the ordinary fact boundary validation with no continuation claims.
        if batch.activities.iter().any(|a| a.continues.is_some())
            || batch.scenes.iter().any(|a| a.continues.is_some())
        {
            return Err(invalid(
                "legacy recheck uses previous indices, not ordinary continuations",
            ));
        }
        let validation = Self {
            recognized_through_turn: review.turn.saturating_sub(1),
            ..Self::default()
        };
        if review.turn == 0 {
            if !batch.activities.is_empty() || !batch.scenes.is_empty() {
                return Err(invalid("pre-story recheck cannot assert activity facts"));
            }
        } else {
            validation.refreshed(
                &[batch.clone()],
                &[(review.turn, "legacy boundary")],
                characters,
            )?;
        }
        let mut used = BTreeSet::new();
        for (a, check) in batch.activities.iter_mut().zip(&review.activities) {
            let previous = check
                .previous
                .map(|i| {
                    if !used.insert(i) {
                        return Err(invalid("legacy activity may be referenced only once"));
                    }
                    old.and_then(|t| t.activities.get(i))
                        .ok_or_else(|| invalid("unknown legacy activity index"))
                })
                .transpose()?;
            if previous.is_some_and(|p| !a.participants.iter().any(|n| p.participants.contains(n)))
            {
                return Err(invalid(
                    "rechecked activity must retain an actual participant",
                ));
            }
            a.since = Some(rechecked_start(
                previous.and_then(|a| a.since.as_ref()),
                check.start_confirmed,
                Estimate {
                    shortest: a.shortest,
                    longest: a.longest,
                },
            )?);
        }
        let mut used = BTreeSet::new();
        for (a, check) in batch.scenes.iter_mut().zip(&review.scenes) {
            let previous = check
                .previous
                .map(|i| {
                    if !used.insert(i) {
                        return Err(invalid("legacy scene may be referenced only once"));
                    }
                    old.and_then(|t| t.scenes.get(i))
                        .ok_or_else(|| invalid("unknown legacy scene index"))
                })
                .transpose()?;
            if previous.is_some_and(|p| !a.participants.iter().any(|n| p.participants.contains(n)))
            {
                return Err(invalid("rechecked scene must retain an actual participant"));
            }
            a.since = Some(rechecked_start(
                previous.and_then(|a| a.since.as_ref()),
                check.start_confirmed,
                a.estimate(),
            )?);
        }
        if self.turns.last().is_some_and(|t| t.turn == review.turn) {
            self.turns.pop();
        }
        self.turns.push(batch);
        self.recheck_required = false;
        Ok(self)
    }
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
        if self.recheck_required {
            return Err(invalid(
                "legacy activity facts require explicit recheck before refresh",
            ));
        }
        let pending: Vec<_> = committed
            .iter()
            .filter(|(t, _)| *t > self.recognized_through_turn)
            .collect();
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
                    if stated || s.estimate.is_none() {
                        s.estimate = Some(estimate);
                    }
                    s
                }
                None => ActivityStart {
                    turn: Some(turn),
                    at: start_of(turn),
                    observed_at: None,
                    estimate: Some(estimate),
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
                    .and_then(|a| a.since.clone());
                a.since = Some(carry(
                    old,
                    current.turn,
                    Estimate {
                        shortest: a.shortest,
                        longest: a.longest,
                    },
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
                    .and_then(|a| a.since.clone());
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
            // Earlier v17 records could include solitary actions. They did not occupy
            // the original direct-interaction path and must not acquire that policy.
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
    fn legacy_recheck_keeps_verified_start_and_carries_unknown_observation_across_turns() {
        let mut legacy = load(&[turn(1, activity("real interaction", None))]).unwrap();
        legacy.recheck_required = true;
        let review = |confirmed| ActivityRecheck {
            turn: 1,
            activities: vec![RecheckedActivity {
                activity: activity("real interaction", None),
                previous: Some(0),
                start_confirmed: confirmed,
            }],
            scenes: vec![],
        };
        let verified = legacy
            .clone()
            .rechecked(&review(true), &["a".into(), "b".into()])
            .unwrap();
        assert_eq!(
            verified.turns[0].activities[0].since,
            legacy.turns[0].activities[0].since
        );
        let mut unknown = legacy
            .clone()
            .rechecked(&review(false), &["a".into(), "b".into()])
            .unwrap();
        unknown.stamp(&|_| None, &|_| Some("2026-10-22T10:00:00Z".into()));
        for n in 2..=3 {
            unknown
                .refresh(
                    &[turn(n, activity("same real activity", Some(0)))],
                    &[(n, "committed")],
                    &["a".into(), "b".into()],
                )
                .unwrap();
            unknown.stamp(&|_| None, &|_| Some("2026-10-22T11:00:00Z".into()));
        }
        let start = unknown.turns.last().unwrap().activities[0].since().unwrap();
        assert_eq!(start.turn, None);
        assert_eq!(start.at, None);
        assert_eq!(start.observed_at.as_deref(), Some("2026-10-22T10:00:00Z"));
        assert!(!unknown.recheck_required);
        let clock = crate::components::planning::drama::DramaState {
            decided_at: Some("2026-10-22T10:30:00Z".into()),
            ..Default::default()
        };
        let (previous, now) = clock.activity_minutes(Some(start), "2026-10-22T11:00:00Z");
        assert!((previous - 30.0).abs() < f64::EPSILON);
        assert!((now - 60.0).abs() < f64::EPSILON);
        let before = legacy.clone();
        let mut invalid = review(true);
        invalid.activities[0].previous = None;
        assert!(
            legacy
                .clone()
                .rechecked(&invalid, &["a".into(), "b".into()])
                .is_err()
        );
        assert_eq!(legacy, before);
        let empty = ActivityRecheck {
            turn: 1,
            activities: vec![],
            scenes: vec![],
        };
        assert!(
            legacy
                .rechecked(&empty, &["a".into(), "b".into()])
                .unwrap()
                .current_activities()
                .next()
                .is_none()
        );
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
                .unwrap()
                .longest,
            Span::QuarterHour
        );
        assert_eq!(
            state.turns[2].activities[0]
                .since()
                .unwrap()
                .estimate
                .unwrap()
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
            estimate: None,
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
        // Existing v17 storage is not reinterpreted as a new direct interaction.
        let state = State {
            turns: vec![turn(1, alone)],
            recognized_through_turn: 1,
            recheck_required: false,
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
        assert_eq!(
            state.scene_of("a").unwrap().since.as_ref().unwrap().turn,
            Some(1)
        );
        assert_eq!(state.turns[1].activities[0].since().unwrap().turn, Some(2));
        second.scenes.push(scene("another occasion", None));
        assert!(load(&[first, second]).is_err());
    }
}
