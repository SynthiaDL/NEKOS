//! Committed interaction structures and deterministic, per-beat participation scheduling.
use crate::components::error::Error;
use crate::components::error::Result;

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
/// Program-carried start of the run a dyad, group or scene belongs to.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActivityStart {
    pub turn: usize,
    pub at: Option<String>,
    pub estimate: Option<Estimate>,
}
#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "StructureWire")]
#[schemars(with = "StructureWire")]
pub struct Structure {
    pub interaction: StructureKind,
    pub participants: Vec<String>,
    pub initiators: Vec<String>,
    pub matter: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StructureKind {
    IndependentEnvironment,
    Dyadic {
        duration: ActivityDuration,
        since: Option<ActivityStart>,
    },
    Group {
        duration: ActivityDuration,
        since: Option<ActivityStart>,
    },
    ObserverComment,
    CoObserve,
}
/// Historical stored activity records can lack a recognized duration. New model
/// structures must carry an estimate; `Structure::validate` rejects `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityDuration {
    Unknown,
    Estimated(Duration),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Duration {
    pub estimate: Estimate,
    pub basis: DurationBasis,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "Structure")]
struct StructureWire {
    kind: Kind,
    participants: Vec<String>,
    initiators: Vec<String>,
    matter: String,
    /// Required for dyads and groups; null for other structure kinds.
    #[serde(default)]
    shortest: Option<Span>,
    #[serde(default)]
    longest: Option<Span>,
    #[serde(default)]
    duration_basis: Option<DurationBasis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(skip)]
    since: Option<ActivityStart>,
}
impl TryFrom<StructureWire> for Structure {
    type Error = String;
    fn try_from(w: StructureWire) -> std::result::Result<Self, Self::Error> {
        let interaction = match w.kind {
            Kind::Dyadic | Kind::Group => {
                let duration = match (w.shortest, w.longest, w.duration_basis) {
                    (None, None, None) => ActivityDuration::Unknown,
                    (Some(shortest), Some(longest), Some(basis)) if shortest <= longest => ActivityDuration::Estimated(Duration { estimate: Estimate { shortest, longest }, basis }),
                    _ => return Err("dyad/group requires a complete ordered duration or an entirely unknown historical duration".into()),
                };
                if w.kind == Kind::Dyadic {
                    StructureKind::Dyadic {
                        duration,
                        since: w.since,
                    }
                } else {
                    StructureKind::Group {
                        duration,
                        since: w.since,
                    }
                }
            }
            kind => {
                if w.shortest.is_some()
                    || w.longest.is_some()
                    || w.duration_basis.is_some()
                    || w.since.is_some()
                {
                    return Err(
                        "only dyad/group may carry duration fields or an activity start".into(),
                    );
                }
                match kind {
                    Kind::IndependentEnvironment => StructureKind::IndependentEnvironment,
                    Kind::ObserverComment => StructureKind::ObserverComment,
                    Kind::CoObserve => StructureKind::CoObserve,
                    _ => unreachable!(),
                }
            }
        };
        Ok(Self {
            interaction,
            participants: w.participants,
            initiators: w.initiators,
            matter: w.matter,
        })
    }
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
pub struct Turn {
    pub turn: usize,
    pub structures: Vec<Structure>,
    pub scenes: Vec<ActivityScene>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub kind: Kind,
    pub participants: Vec<String>,
    pub initiators: Vec<String>,
}
impl Structure {
    pub fn since(&self) -> Option<&ActivityStart> {
        match &self.interaction {
            StructureKind::Dyadic { since, .. } | StructureKind::Group { since, .. } => {
                since.as_ref()
            }
            _ => None,
        }
    }
    fn since_mut(&mut self) -> Option<&mut Option<ActivityStart>> {
        match &mut self.interaction {
            StructureKind::Dyadic { since, .. } | StructureKind::Group { since, .. } => Some(since),
            _ => None,
        }
    }
    pub fn kind(&self) -> Kind {
        match self.interaction {
            StructureKind::IndependentEnvironment => Kind::IndependentEnvironment,
            StructureKind::Dyadic { .. } => Kind::Dyadic,
            StructureKind::Group { .. } => Kind::Group,
            StructureKind::ObserverComment => Kind::ObserverComment,
            StructureKind::CoObserve => Kind::CoObserve,
        }
    }
    pub fn estimate(&self) -> Option<Estimate> {
        match self.interaction {
            StructureKind::Dyadic {
                duration: ActivityDuration::Estimated(duration),
                ..
            }
            | StructureKind::Group {
                duration: ActivityDuration::Estimated(duration),
                ..
            } => Some(duration.estimate),
            _ => None,
        }
    }
    pub fn duration_basis(&self) -> Option<DurationBasis> {
        match self.interaction {
            StructureKind::Dyadic {
                duration: ActivityDuration::Estimated(duration),
                ..
            }
            | StructureKind::Group {
                duration: ActivityDuration::Estimated(duration),
                ..
            } => Some(duration.basis),
            _ => None,
        }
    }
    pub fn key(&self) -> Key {
        let mut participants = self.participants.clone();
        participants.sort();
        let mut initiators = self.initiators.clone();
        initiators.sort();
        Key {
            kind: self.kind(),
            participants,
            initiators,
        }
    }
    fn validate(&self, characters: &[String]) -> Result<()> {
        let names: BTreeSet<_> = self.participants.iter().collect();
        let count = names.len();
        let initiators: BTreeSet<_> = self.initiators.iter().collect();
        let valid_count = match self.kind() {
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
            || (matches!(self.kind(), Kind::Dyadic | Kind::Group) && self.estimate().is_none())
            || self.estimate().is_some_and(|e| e.shortest > e.longest)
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdjustmentAction {
    Unchanged,
    Omit {
        actor: String,
    },
    Rewire {
        actor: String,
        counterpart: String,
        target_initiators: Vec<String>,
    },
    Pair {
        actor: String,
        counterpart: String,
        matter: String,
    },
}
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(try_from = "AdjustmentWire")]
pub struct Adjustment {
    pub structure: Key,
    pub action: AdjustmentAction,
    pub reason: String,
}
impl Adjustment {
    pub fn actor(&self) -> Option<&String> {
        match &self.action {
            AdjustmentAction::Unchanged => None,
            AdjustmentAction::Omit { actor }
            | AdjustmentAction::Rewire { actor, .. }
            | AdjustmentAction::Pair { actor, .. } => Some(actor),
        }
    }
    pub fn counterpart(&self) -> Option<&String> {
        match &self.action {
            AdjustmentAction::Rewire { counterpart, .. }
            | AdjustmentAction::Pair { counterpart, .. } => Some(counterpart),
            _ => None,
        }
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ActionWire {
    Omit,
    Rewire,
    Pair,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
struct AdjustmentWire {
    structure: Key,
    actor: Option<String>,
    action: Option<ActionWire>,
    counterpart: Option<String>,
    target_initiators: Vec<String>,
    reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    matter: Option<String>,
}
impl TryFrom<AdjustmentWire> for Adjustment {
    type Error = String;
    fn try_from(w: AdjustmentWire) -> std::result::Result<Self, Self::Error> {
        let action = match (w.action, w.actor, w.counterpart, w.matter) {
            (None, None, None, None) if w.target_initiators.is_empty() => {
                AdjustmentAction::Unchanged
            }
            (Some(ActionWire::Omit), Some(actor), None, None)
                if !actor.is_empty() && w.target_initiators.is_empty() =>
            {
                AdjustmentAction::Omit { actor }
            }
            (Some(ActionWire::Rewire), Some(actor), Some(counterpart), None)
                if !actor.is_empty()
                    && !counterpart.is_empty()
                    && actor != counterpart
                    && !w.target_initiators.is_empty() =>
            {
                AdjustmentAction::Rewire {
                    actor,
                    counterpart,
                    target_initiators: w.target_initiators,
                }
            }
            (Some(ActionWire::Pair), Some(actor), Some(counterpart), Some(matter))
                if !actor.is_empty()
                    && !counterpart.is_empty()
                    && actor != counterpart
                    && !matter.trim().is_empty()
                    && w.target_initiators.is_empty() =>
            {
                AdjustmentAction::Pair {
                    actor,
                    counterpart,
                    matter,
                }
            }
            _ => return Err("invalid topology adjustment action and payload".into()),
        };
        Ok(Self {
            structure: w.structure,
            action,
            reason: w.reason,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct State {
    pub turns: Vec<Turn>,
    #[serde(rename = "through")]
    pub recognized_through_turn: usize,
    pub adjustments: Vec<Adjustment>,
}
impl State {
    pub fn refresh(
        &mut self,
        batches: &[Turn],
        committed: &[(usize, &str)],
        characters: &[String],
    ) -> Result<()> {
        let pending: Vec<_> = committed
            .iter()
            .filter(|(t, _)| *t > self.recognized_through_turn)
            .collect();
        if pending.len() != batches.len()
            || pending.iter().zip(batches).any(|((t, _), b)| *t != b.turn)
        {
            return Err(invalid(
                "structure batches must cover every unprocessed committed turn in order",
            ));
        }
        *self = self.clone().refreshed(batches, committed, characters)?;
        Ok(())
    }
    pub(crate) fn refreshed(
        mut self,
        batches: &[Turn],
        committed: &[(usize, &str)],
        characters: &[String],
    ) -> Result<Self> {
        let pending: Vec<_> = committed
            .iter()
            .filter(|(t, _)| *t > self.recognized_through_turn)
            .collect();
        if pending.len() != batches.len()
            || pending.iter().zip(batches).any(|((t, _), b)| *t != b.turn)
        {
            return Err(invalid(
                "structure batches must cover every unprocessed committed turn in order",
            ));
        }

        for ((turn, _), batch) in pending.iter().zip(batches) {
            let mut matters = BTreeSet::new();
            for structure in &batch.structures {
                structure.validate(characters)?;
                if !matters.insert((structure.key(), structure.matter.trim())) {
                    return Err(invalid("duplicate interaction matter within a turn"));
                }
            }
            let previous = self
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
            self.turns.push(batch.clone());
            self.recognized_through_turn = *turn;
        }
        self.turns.drain(..self.turns.len().saturating_sub(8));
        Ok(self)
    }
    /// Carry each dyad/group run's and each scene's start and plausible length forward. A
    /// run keeps its first estimate unless a later recognition states one explicitly. Dyads
    /// and groups continue by category and participants; scenes by their `continues` index.
    /// `start_of(turn)` is the committed time at which that turn began.
    pub fn stamp(&mut self, start_of: &dyn Fn(usize) -> Option<String>) {
        fn pair(s: &Structure) -> (Kind, Vec<&str>) {
            let mut participants: Vec<_> = s.participants.iter().map(String::as_str).collect();
            participants.sort_unstable();
            (s.kind(), participants)
        }
        let carry = |carried: Option<ActivityStart>,
                     turn: usize,
                     estimate: Option<Estimate>,
                     stated: bool| {
            match carried {
                Some(mut since) => {
                    if stated || since.estimate.is_none() {
                        since.estimate = estimate;
                    }
                    since
                }
                None => ActivityStart {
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
                if structure.since().is_some()
                    || !matches!(structure.kind(), Kind::Dyadic | Kind::Group)
                {
                    continue;
                }
                let carried = previous
                    .into_iter()
                    .flat_map(|p| &p.structures)
                    .find(|p| pair(p) == pair(structure))
                    .and_then(|p| p.since().cloned());
                let since = carry(
                    carried,
                    current.turn,
                    structure.estimate(),
                    structure.duration_basis() == Some(DurationBasis::Stated),
                );
                if let Some(slot) = structure.since_mut() {
                    *slot = Some(since);
                }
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
    pub fn scene_of(&self, actor: &str) -> Option<&ActivityScene> {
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
            .filter(|s| matches!(s.kind(), Kind::Dyadic | Kind::Group))
    }
    pub fn repeated(&self) -> BTreeMap<Key, &Structure> {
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
            .map(|s| (s.key(), s))
            .collect()
    }
    /// Latest-turn keys with the number of consecutive committed turns, ending at the latest,
    /// in which the same participants shared a structure of the same category. Initiator
    /// changes do not reset the count; a missing intervening turn does.
    pub fn runs(&self) -> BTreeMap<Key, usize> {
        fn pair(s: &Structure) -> (Kind, Vec<&str>) {
            let mut participants: Vec<_> = s.participants.iter().map(String::as_str).collect();
            participants.sort_unstable();
            (s.kind(), participants)
        }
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
            .filter_map(|a| match &a.action {
                AdjustmentAction::Omit { actor } => Some(actor.clone()),
                _ => None,
            })
            .collect()
    }
}

impl Serialize for Structure {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer
            .serialize_struct("StructureWire", 7 + usize::from(self.since().is_some()))?;
        state.serialize_field("kind", &self.kind())?;
        state.serialize_field("participants", &self.participants)?;
        state.serialize_field("initiators", &self.initiators)?;
        state.serialize_field("matter", &self.matter)?;
        state.serialize_field("shortest", &self.estimate().map(|e| e.shortest))?;
        state.serialize_field("longest", &self.estimate().map(|e| e.longest))?;
        state.serialize_field("duration_basis", &self.duration_basis())?;
        if self.since().is_some() {
            state.serialize_field("since", &self.since())?;
        }
        state.end()
    }
}

impl Serialize for Adjustment {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct(
            "AdjustmentWire",
            6 + usize::from(matches!(self.action, AdjustmentAction::Pair { .. })),
        )?;
        state.serialize_field("structure", &self.structure)?;
        state.serialize_field("actor", &self.actor())?;
        state.serialize_field(
            "action",
            &match self.action {
                AdjustmentAction::Unchanged => None,
                AdjustmentAction::Omit { .. } => Some(ActionWire::Omit),
                AdjustmentAction::Rewire { .. } => Some(ActionWire::Rewire),
                AdjustmentAction::Pair { .. } => Some(ActionWire::Pair),
            },
        )?;
        state.serialize_field("counterpart", &self.counterpart())?;
        state.serialize_field(
            "target_initiators",
            match &self.action {
                AdjustmentAction::Rewire {
                    target_initiators, ..
                } => target_initiators.as_slice(),
                _ => &[],
            },
        )?;
        state.serialize_field("reason", &self.reason)?;
        if let AdjustmentAction::Pair { matter, .. } = &self.action {
            state.serialize_field("matter", matter)?;
        }
        state.end()
    }
}
