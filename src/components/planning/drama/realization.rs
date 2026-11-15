//! Explicit realization profiles. Scale and counterpart relation are independent axes.
use crate::components::planning::drama::Candidate;
use crate::components::planning::drama::Facet;
use crate::components::planning::drama::pick;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use strum::VariantArray;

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
pub enum Scale {
    SingleBeat,
    MultiBeat,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    Participation,
    Interaction,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    SceneNpc,
    SceneParticipant,
    Player,
    Specific(String),
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub scale: Scale,
    pub scale_weight: u32,
    pub relation_weight: u32,
    pub required: bool,
    pub relation: Relation,
    pub target: Target,
}
#[derive(Debug, Clone, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(try_from = "RealizationWire")]
#[schemars(with = "RealizationWire")]
pub struct Realization {
    pub scale: Scale,
    pub relationship: Relationship,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relationship {
    Solo,
    Optional {
        relation: Relation,
        counterpart: Counterpart,
    },
    Required {
        relation: Relation,
        counterpart: Counterpart,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Counterpart {
    Npc(String),
    Player(String),
}
impl Counterpart {
    pub fn name(&self) -> &String {
        match self {
            Self::Npc(name) | Self::Player(name) => name,
        }
    }
}
impl Realization {
    pub fn required(&self) -> bool {
        matches!(self.relationship, Relationship::Required { .. })
    }
    pub fn counterpart(&self) -> Option<&String> {
        match &self.relationship {
            Relationship::Solo => None,
            Relationship::Optional { counterpart, .. }
            | Relationship::Required { counterpart, .. } => Some(counterpart.name()),
        }
    }
    pub fn required_counterpart(&self) -> Option<&str> {
        match &self.relationship {
            Relationship::Required { counterpart, .. } => Some(counterpart.name()),
            Relationship::Solo | Relationship::Optional { .. } => None,
        }
    }
    pub fn relation(&self) -> Option<Relation> {
        match self.relationship {
            Relationship::Solo => None,
            Relationship::Optional { relation, .. } | Relationship::Required { relation, .. } => {
                Some(relation)
            }
        }
    }
    pub fn player_dependent(&self) -> bool {
        matches!(
            self.relationship,
            Relationship::Optional {
                counterpart: Counterpart::Player(_),
                ..
            } | Relationship::Required {
                counterpart: Counterpart::Player(_),
                ..
            }
        )
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "Realization")]
struct RealizationWire {
    scale: Scale,
    required: bool,
    relation: Option<Relation>,
    counterpart: Option<String>,
    player_dependent: bool,
}
impl TryFrom<RealizationWire> for Realization {
    type Error = String;
    fn try_from(w: RealizationWire) -> Result<Self, Self::Error> {
        let relationship = match (w.relation, w.counterpart) {
            (None, None) if !w.required && !w.player_dependent => Relationship::Solo,
            (Some(relation), Some(name)) if !name.trim().is_empty() => {
                let counterpart = if w.player_dependent { Counterpart::Player(name) } else { Counterpart::Npc(name) };
                if w.required { Relationship::Required { relation, counterpart } } else { Relationship::Optional { relation, counterpart } }
            }
            _ => return Err("realization requires a complete counterpart relation; solo cannot require a counterpart or depend on the player".into()),
        };
        Ok(Self {
            scale: w.scale,
            relationship,
        })
    }
}

pub fn default_profiles() -> Vec<Profile> {
    Scale::VARIANTS
        .iter()
        .copied()
        .map(|scale| Profile {
            scale,
            scale_weight: 1,
            relation_weight: 1,
            required: false,
            relation: Relation::Participation,
            target: Target::SceneNpc,
        })
        .collect()
}
impl Profile {
    pub(crate) fn targets_in_scene<'a>(
        &self,
        actor: &str,
        eligible: &'a [Candidate],
        player: &'a str,
        scene_participants: Option<&[String]>,
    ) -> Vec<&'a str> {
        let in_scene = |name: &str| {
            scene_participants.is_none_or(|participants| participants.iter().any(|p| p == name))
        };
        match &self.target {
            Target::Player => {
                if in_scene(player) {
                    vec![player]
                } else {
                    vec![]
                }
            }
            Target::SceneParticipant => {
                let mut targets: Vec<_> = eligible
                    .iter()
                    .filter(|e| {
                        e.approachable()
                            && e.facts().actor != actor
                            && e.facts().actor != player
                            && in_scene(&e.facts().actor)
                    })
                    .map(|e| e.facts().actor.as_str())
                    .collect();
                if !player.is_empty() && player != actor && in_scene(player) {
                    targets.push(player);
                }
                targets
            }
            Target::SceneNpc => eligible
                .iter()
                .filter(|e| {
                    e.approachable() && e.facts().actor != actor && in_scene(&e.facts().actor)
                })
                .map(|e| e.facts().actor.as_str())
                .collect(),
            Target::Specific(name) => eligible
                .iter()
                .filter(|e| {
                    e.approachable()
                        && &e.facts().actor == name
                        && e.facts().actor != actor
                        && in_scene(&e.facts().actor)
                })
                .map(|e| e.facts().actor.as_str())
                .collect(),
        }
    }
}
pub fn legal_profiles<'a>(
    f: &'a Facet,
    actor: &str,
    eligible: &[Candidate],
    player: &str,
) -> Vec<&'a Profile> {
    legal_profiles_in_scene(f, actor, eligible, player, None)
}

pub(crate) fn legal_profiles_in_scene<'a>(
    f: &'a Facet,
    actor: &str,
    eligible: &[Candidate],
    player: &str,
    scene_participants: Option<&[String]>,
) -> Vec<&'a Profile> {
    f.profiles
        .iter()
        .filter(|p| {
            (f.impact != crate::components::planning::drama::Impact::MultiBeatOnly
                || p.scale == Scale::MultiBeat)
                && (!p.required
                    || !p
                        .targets_in_scene(actor, eligible, player, scene_participants)
                        .is_empty())
        })
        .collect()
}

/// Scale named targets by `busy[name]` per mille (others keep 1000). Unchanged when no
/// target is busy, so draws without busy candidates keep their existing streams.
pub(crate) fn busy_weights(
    targets: &[Option<Counterpart>],
    weights: Vec<u64>,
    busy: &BTreeMap<String, u64>,
) -> Vec<u64> {
    if !targets
        .iter()
        .flatten()
        .any(|cp| busy.contains_key(cp.name().as_str()))
    {
        return weights;
    }
    weights
        .into_iter()
        .zip(targets)
        .map(|(weight, target)| {
            weight
                * target
                    .as_ref()
                    .and_then(|cp| busy.get(cp.name().as_str()))
                    .copied()
                    .unwrap_or(1000)
        })
        .collect()
}

pub(crate) fn paired_sister(actor: &str) -> Option<&'static str> {
    match actor {
        "巧克力" => Some("香草"),
        "香草" => Some("巧克力"),
        "红豆" => Some("椰子"),
        "椰子" => Some("红豆"),
        "枫" => Some("桂"),
        "桂" => Some("枫"),
        _ => None,
    }
}

/// Give each core partner present (paired sister and non-self player) 25% of named weight
/// when at least 5 named counterparts are legal and non-core targets exist; preserve optional
/// no-counterpart probability `1 / (named + 1)` and fall back to uniform weights otherwise.
pub(crate) fn counterpart_weights(
    actor: &str,
    player: &str,
    targets: &[Option<Counterpart>],
) -> Vec<u64> {
    let sister = paired_sister(actor);
    let is_core = |target: &Counterpart| match target {
        Counterpart::Npc(name) => sister == Some(name.as_str()),
        Counterpart::Player(name) => !player.is_empty() && actor != player && name == player,
    };
    let named_count = targets.iter().flatten().count();
    let core_count = targets.iter().flatten().filter(|t| is_core(t)).count();
    let other_count = named_count - core_count;
    if named_count <= 4 || core_count == 0 || other_count == 0 {
        return vec![1; targets.len()];
    }
    let named = u64::try_from(named_count).expect("counterpart count fits in u64");
    let k = u64::try_from(core_count).expect("core partner count fits in u64");
    let others = u64::try_from(other_count).expect("other counterpart count fits in u64");
    targets
        .iter()
        .map(|target| match target {
            Some(cp) if is_core(cp) => others * named,
            Some(_) => (4 - k) * named,
            None => 4 * others,
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedSlot {
    pub scale: Scale,
    pub required: bool,
    pub relation: Relation,
    pub target: Target,
    pub options: Vec<Option<Counterpart>>,
    pub weights: Vec<u64>,
}

impl PreparedSlot {
    pub(crate) fn into_realization(self, chosen_index: usize) -> Realization {
        let relationship = match self.options[chosen_index].clone() {
            None => Relationship::Solo,
            Some(counterpart) => {
                if self.required {
                    Relationship::Required {
                        relation: self.relation,
                        counterpart,
                    }
                } else {
                    Relationship::Optional {
                        relation: self.relation,
                        counterpart,
                    }
                }
            }
        };
        Realization {
            scale: self.scale,
            relationship,
        }
    }
}

pub(crate) fn prepare_slot(
    f: &Facet,
    actor: &str,
    eligible: &[Candidate],
    player: &str,
    seed: &str,
    busy: &BTreeMap<String, u64>,
    scene_participants: Option<&[String]>,
) -> Option<PreparedSlot> {
    let profiles = legal_profiles_in_scene(f, actor, eligible, player, scene_participants);
    if profiles.is_empty() {
        return None;
    }
    let mut scales = std::collections::BTreeMap::new();
    for p in &profiles {
        scales.insert(p.scale, u64::from(p.scale_weight));
    }
    let scales: Vec<_> = scales.into_iter().collect();
    let (index, _) = pick(
        seed,
        &format!("scale-{actor}"),
        &scales.iter().map(|(_, w)| *w).collect::<Vec<_>>(),
    );
    let scale = scales[index].0;
    let profile_options: Vec<_> = profiles.iter().filter(|p| p.scale == scale).collect();
    let (index, _) = pick(
        seed,
        &format!("relation-{actor}"),
        &profile_options
            .iter()
            .map(|p| u64::from(p.relation_weight))
            .collect::<Vec<_>>(),
    );
    let p = profile_options[index];
    let mut options: Vec<Option<Counterpart>> = p
        .targets_in_scene(actor, eligible, player, scene_participants)
        .into_iter()
        .map(|name| {
            Some(if name == player {
                Counterpart::Player(name.to_owned())
            } else {
                Counterpart::Npc(name.to_owned())
            })
        })
        .collect();
    if !p.required {
        options.push(None);
    }
    let weights = busy_weights(&options, counterpart_weights(actor, player, &options), busy);
    Some(PreparedSlot {
        scale,
        required: p.required,
        relation: p.relation,
        target: p.target.clone(),
        options,
        weights,
    })
}

pub fn sample(
    f: &Facet,
    actor: &str,
    eligible: &[Candidate],
    player: &str,
    seed: &str,
) -> Realization {
    sample_weighted(f, actor, eligible, player, seed, &BTreeMap::new())
}

/// Like [`sample`], multiplying each named counterpart's weight by `busy[name]`, per mille;
/// absent names, the player and the optional no-counterpart choice keep 1000.
pub fn sample_weighted(
    f: &Facet,
    actor: &str,
    eligible: &[Candidate],
    player: &str,
    seed: &str,
    busy: &BTreeMap<String, u64>,
) -> Realization {
    let slot = prepare_slot(f, actor, eligible, player, seed, busy, None)
        .expect("facet must have at least one legal realization profile");
    let (index, _) = pick(seed, &format!("counterpart-{actor}"), &slot.weights);
    slot.into_realization(index)
}

impl Serialize for Realization {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("RealizationWire", 5)?;
        state.serialize_field("scale", &self.scale)?;
        state.serialize_field("required", &self.required())?;
        state.serialize_field("relation", &self.relation())?;
        state.serialize_field("counterpart", &self.counterpart())?;
        state.serialize_field("player_dependent", &self.player_dependent())?;
        state.end()
    }
}
