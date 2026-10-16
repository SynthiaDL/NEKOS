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
    /// Two bystanders trading remarks about the same object (someone else's interaction, a
    /// third party or the scene) as one side; neither joins the commented matter.
    CoObserve,
}
/// Length of an interaction as stored by earlier snapshots: one typical bucket. Read only.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TypicalDuration {
    FewMinutes,
    QuarterHour,
    HalfHour,
    Hour,
    Hours,
    UntilCondition,
}
/// One end of a recognized plausible length.
#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord,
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
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct Estimate {
    pub shortest: Span,
    pub longest: Span,
}
impl From<TypicalDuration> for Estimate {
    fn from(legacy: TypicalDuration) -> Self {
        let span = match legacy {
            TypicalDuration::FewMinutes => Span::FewMinutes,
            TypicalDuration::QuarterHour => Span::QuarterHour,
            TypicalDuration::HalfHour => Span::HalfHour,
            TypicalDuration::Hour => Span::Hour,
            TypicalDuration::Hours => Span::Hours,
            TypicalDuration::UntilCondition => {
                return Self {
                    shortest: Span::QuarterHour,
                    longest: Span::Hour,
                };
            }
        };
        Self {
            shortest: span,
            longest: span,
        }
    }
}
impl<'de> Deserialize<'de> for Estimate {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Stored {
            Range { shortest: Span, longest: Span },
            Legacy(TypicalDuration),
        }
        Ok(match Stored::deserialize(deserializer)? {
            Stored::Range { shortest, longest } => Self { shortest, longest },
            Stored::Legacy(legacy) => legacy.into(),
        })
    }
}
/// Program-carried start of the run a dyad, group or scene belongs to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Since {
    pub turn: usize,
    pub at: Option<String>,
    pub estimate: Option<Estimate>,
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
    /// Required for dyads and groups; ignored for solo structures.
    #[serde(default)]
    pub shortest: Option<Span>,
    #[serde(default)]
    pub longest: Option<Span>,
    #[serde(default)]
    pub duration_basis: Option<DurationBasis>,
    /// Single-bucket estimate of earlier snapshots.
    #[serde(default, skip_serializing)]
    #[schemars(skip)]
    pub duration: Option<TypicalDuration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub since: Option<Since>,
}
/// A larger occasion several people are part of, such as breakfast, a nap or a queue; not a
/// conversation or a gesture. It bounds when someone may plausibly walk away from it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub matter: String,
    pub participants: Vec<String>,
    pub shortest: Span,
    pub longest: Span,
    pub duration_basis: DurationBasis,
    /// Index of the same occasion in the previous turn's scenes; null when it begins here.
    pub continues: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    pub since: Option<Since>,
}
impl Scene {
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
    pub structures: Vec<Structure>,
    #[serde(default)]
    pub scenes: Vec<Scene>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub kind: Kind,
    pub participants: Vec<String>,
    pub initiators: Vec<String>,
}
impl Structure {
    /// The recognized plausible length, or the single bucket of an earlier snapshot.
    pub fn estimate(&self) -> Option<Estimate> {
        match (self.shortest, self.longest) {
            (Some(shortest), Some(longest)) => Some(Estimate { shortest, longest }),
            _ => self.duration.map(Estimate::from),
        }
    }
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
            Kind::Dyadic | Kind::CoObserve => count == 2,
            Kind::Group => count >= 3,
        };
        if !valid_count
            || count != self.participants.len()
            || names.iter().any(|n| !characters.contains(n))
            || initiators.is_empty()
            || initiators.len() != self.initiators.len()
            || !initiators.is_subset(&names)
            || self.matter.trim().is_empty()
            || (matches!(self.kind, Kind::Dyadic | Kind::Group)
                && (self.duration_basis.is_none()
                    || !matches!((self.shortest, self.longest), (Some(a), Some(b)) if a <= b)))
        {
            return Err(invalid(
                "invalid structure participants, initiators, interaction matter or dyad/group shortest/longest",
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
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Omit,
    Rewire,
    /// Invite two bystanders of one scene to co-observe `matter`; never required.
    Pair,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Adjustment {
    pub structure: Key,
    pub actor: Option<String>,
    pub action: Option<Action>,
    pub counterpart: Option<String>,
    pub target_initiators: Vec<String>,
    pub reason: String,
    /// The object a `Pair` co-observes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter: Option<String>,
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
            let previous = next
                .turns
                .last()
                .filter(|p| p.turn + 1 == *turn)
                .map_or(0, |p| p.scenes.len());
            let mut placed = BTreeSet::new();
            for scene in &batch.scenes {
                let names: BTreeSet<_> = scene.participants.iter().collect();
                if scene.matter.trim().is_empty()
                    || names.is_empty()
                    || names.len() != scene.participants.len()
                    || names
                        .iter()
                        .any(|n| !characters.contains(n) || !placed.insert(*n))
                    || scene.shortest > scene.longest
                    || scene.continues.is_some_and(|i| i >= previous)
                {
                    return Err(invalid(
                        "scenes need matter, distinct known participants in at most one scene, shortest <= longest and a continues index into the previous turn's scenes",
                    ));
                }
            }
            next.turns.push(batch.clone());
            next.through = *turn;
        }
        next.turns.drain(..next.turns.len().saturating_sub(8));
        *self = next;
        Ok(())
    }
    /// Carry each dyad/group run's and each scene's start and plausible length forward. A
    /// run keeps its first estimate unless a later recognition states one explicitly. Dyads
    /// and groups continue by category and participants; scenes by their `continues` index.
    /// `start_of(turn)` is the committed time at which that turn began.
    pub fn stamp(&mut self, start_of: &dyn Fn(usize) -> Option<String>) {
        let pair = |s: &Structure| {
            let mut participants = s.participants.clone();
            participants.sort();
            (s.kind, participants)
        };
        let carry =
            |carried: Option<Since>, turn: usize, estimate: Option<Estimate>, stated: bool| {
                match carried {
                    Some(mut since) => {
                        if stated || since.estimate.is_none() {
                            since.estimate = estimate;
                        }
                        since
                    }
                    None => Since {
                        turn,
                        at: start_of(turn),
                        estimate,
                    },
                }
            };
        for index in 0..self.turns.len() {
            let (earlier, rest) = self.turns.split_at_mut(index);
            let current = &mut rest[0];
            let previous = earlier.last().filter(|p| p.turn + 1 == current.turn);
            for structure in &mut current.structures {
                if structure.since.is_some()
                    || !matches!(structure.kind, Kind::Dyadic | Kind::Group)
                {
                    continue;
                }
                let carried = previous
                    .into_iter()
                    .flat_map(|p| &p.structures)
                    .find(|p| pair(p) == pair(structure))
                    .and_then(|p| p.since.clone());
                structure.since = Some(carry(
                    carried,
                    current.turn,
                    structure.estimate(),
                    structure.duration_basis == Some(DurationBasis::Stated),
                ));
            }
            for scene in &mut current.scenes {
                if scene.since.is_some() {
                    continue;
                }
                let carried = scene
                    .continues
                    .and_then(|i| previous?.scenes.get(i))
                    .and_then(|p| p.since.clone());
                scene.since = Some(carry(
                    carried,
                    current.turn,
                    Some(scene.estimate()),
                    scene.duration_basis == DurationBasis::Stated,
                ));
            }
        }
    }
    /// The latest committed turn's scene that `actor` is part of.
    pub fn scene_of(&self, actor: &str) -> Option<&Scene> {
        self.turns
            .last()?
            .scenes
            .iter()
            .find(|s| s.participants.iter().any(|p| p == actor))
    }
    /// Dyad and group structures of the latest committed turn.
    pub fn current_activities(&self) -> impl Iterator<Item = &Structure> {
        self.turns
            .last()
            .into_iter()
            .flat_map(|t| &t.structures)
            .filter(|s| matches!(s.kind, Kind::Dyadic | Kind::Group))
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
    /// Latest-turn keys with the number of consecutive committed turns, ending at the latest,
    /// in which the same participants shared a structure of the same category. Initiator
    /// changes do not reset the count; a missing intervening turn does.
    pub fn runs(&self) -> BTreeMap<Key, usize> {
        let pair = |s: &Structure| {
            let mut participants = s.participants.clone();
            participants.sort();
            (s.kind, participants)
        };
        let Some(last) = self.turns.last() else {
            return BTreeMap::new();
        };
        last.structures
            .iter()
            .map(|s| {
                let target = pair(s);
                let mut run = 1;
                for (later, earlier) in self.turns.iter().rev().zip(self.turns.iter().rev().skip(1))
                {
                    if earlier.turn + 1 != later.turn
                        || !earlier.structures.iter().any(|e| pair(e) == target)
                    {
                        break;
                    }
                    run += 1;
                }
                (s.key(), run)
            })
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
