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
    fn name(&self) -> &String {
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
    pub(crate) fn targets<'a>(
        &self,
        actor: &str,
        eligible: &'a [Candidate],
        player: &'a str,
    ) -> Vec<&'a str> {
        match &self.target {
            Target::Player => vec![player],
            Target::SceneParticipant => {
                let mut targets: Vec<_> = eligible
                    .iter()
                    .filter(|e| {
                        e.approachable() && e.facts().actor != actor && e.facts().actor != player
                    })
                    .map(|e| e.facts().actor.as_str())
                    .collect();
                if !player.is_empty() && player != actor {
                    targets.push(player);
                }
                targets
            }
            Target::SceneNpc => eligible
                .iter()
                .filter(|e| e.approachable() && e.facts().actor != actor)
                .map(|e| e.facts().actor.as_str())
                .collect(),
            Target::Specific(name) => eligible
                .iter()
                .filter(|e| {
                    e.approachable() && &e.facts().actor == name && e.facts().actor != actor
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
    f.profiles
        .iter()
        .filter(|p| {
            (f.impact != crate::components::planning::drama::Impact::MultiBeatOnly
                || p.scale == Scale::MultiBeat)
                && (!p.required || !p.targets(actor, eligible, player).is_empty())
        })
        .collect()
}

/// Scale named targets by `busy[name]` per mille (others keep 1000). Unchanged when no
/// target is busy, so draws without busy candidates keep their existing streams.
pub(crate) fn busy_weights(
    targets: &[Option<&str>],
    weights: Vec<u64>,
    busy: &BTreeMap<String, u64>,
) -> Vec<u64> {
    if !targets
        .iter()
        .flatten()
        .any(|name| busy.contains_key(*name))
    {
        return weights;
    }
    weights
        .into_iter()
        .zip(targets)
        .map(|(weight, target)| {
            weight
                * target
                    .and_then(|name| busy.get(name))
                    .copied()
                    .unwrap_or(1000)
        })
        .collect()
}

/// Give a legal sister half of named counterpart draws, sharing the other half
/// equally. Preserve optional no-counterpart probability and single targets.
pub(crate) fn counterpart_weights(actor: &str, targets: &[Option<&str>]) -> Vec<u64> {
    let sister = match actor {
        "巧克力" => "香草",
        "香草" => "巧克力",
        "红豆" => "椰子",
        "椰子" => "红豆",
        "枫" => "桂",
        "桂" => "枫",
        _ => return vec![1; targets.len()],
    };
    let named = targets.iter().filter(|target| target.is_some()).count() as u64;
    if named < 2 || !targets.contains(&Some(sister)) {
        return vec![1; targets.len()];
    }
    targets
        .iter()
        .map(|target| match target {
            Some(name) if *name == sister => named * (named - 1),
            Some(_) => named,
            None => 2 * (named - 1),
        })
        .collect()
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
    let profiles = legal_profiles(f, actor, eligible, player);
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
    let options: Vec<_> = profiles.iter().filter(|p| p.scale == scale).collect();
    let (index, _) = pick(
        seed,
        &format!("relation-{actor}"),
        &options
            .iter()
            .map(|p| u64::from(p.relation_weight))
            .collect::<Vec<_>>(),
    );
    let p = options[index];
    let mut targets: Vec<Option<&str>> = p
        .targets(actor, eligible, player)
        .into_iter()
        .map(Some)
        .collect();
    if !p.required {
        targets.push(None);
    }
    let (index, _) = pick(
        seed,
        &format!("counterpart-{actor}"),
        &busy_weights(
            &targets.iter().map(Option::as_deref).collect::<Vec<_>>(),
            counterpart_weights(
                actor,
                &targets.iter().map(Option::as_deref).collect::<Vec<_>>(),
            ),
            busy,
        ),
    );
    let counterpart = targets[index];
    let relationship = match counterpart {
        None => Relationship::Solo,
        Some(name) => {
            let counterpart = if name == player {
                Counterpart::Player(name.to_owned())
            } else {
                Counterpart::Npc(name.to_owned())
            };
            if p.required {
                Relationship::Required {
                    relation: p.relation,
                    counterpart,
                }
            } else {
                Relationship::Optional {
                    relation: p.relation,
                    counterpart,
                }
            }
        }
    };
    Realization {
        scale,
        relationship,
    }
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
