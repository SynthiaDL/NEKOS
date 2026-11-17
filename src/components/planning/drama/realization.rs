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

/// Each configured core target gets its configured share of named weight in large pools.
/// Small pools and pools without both core and other targets remain uniform.
pub(crate) fn counterpart_weights(
    policy: &super::CounterpartSelection,
    actor: &str,
    player: &str,
    targets: &[Option<Counterpart>],
) -> Vec<u64> {
    let Some((numerator, denominator)) = policy.ratio() else {
        return vec![1; targets.len()];
    };
    let is_core = |target: &Counterpart| {
        matches!(
            weight_source(policy, actor, player, Some(target)),
            CounterpartWeightSource::ConfiguredPartner | CounterpartWeightSource::CurrentPlayer
        )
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
            Some(cp) if is_core(cp) => numerator * others * named,
            Some(_) => (denominator - k * numerator) * named,
            None => denominator * others,
        })
        .collect()
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum CounterpartWeightSource {
    ConfiguredPartner,
    CurrentPlayer,
    Ordinary,
    Solo,
}

fn weight_source(
    policy: &super::CounterpartSelection,
    actor: &str,
    player: &str,
    target: Option<&Counterpart>,
) -> CounterpartWeightSource {
    match target {
        None => CounterpartWeightSource::Solo,
        Some(Counterpart::Npc(name)) if policy.partner(actor) == Some(name.as_str()) => {
            CounterpartWeightSource::ConfiguredPartner
        }
        Some(Counterpart::Player(name))
            if policy.includes_player()
                && actor != player
                && name == player
                && !player.is_empty() =>
        {
            CounterpartWeightSource::CurrentPlayer
        }
        Some(_) => CounterpartWeightSource::Ordinary,
    }
}

pub(super) fn weights_trace(
    policy: &super::CounterpartSelection,
    actor: &str,
    player: &str,
    slot: &PreparedSlot,
    busy: &BTreeMap<String, u64>,
) -> super::trace::CounterpartWeightsTrace {
    let base_weights = counterpart_weights(policy, actor, player, &slot.options);
    super::trace::CounterpartWeightsTrace {
        actor: actor.to_owned(),
        targets: slot
            .options
            .iter()
            .map(|cp| cp.as_ref().map(|cp| cp.name().clone()))
            .collect(),
        weight_sources: slot
            .options
            .iter()
            .map(|cp| weight_source(policy, actor, player, cp.as_ref()))
            .collect(),
        bias_applied: base_weights.iter().any(|w| *w != 1),
        base_weights,
        busy_multipliers: slot
            .options
            .iter()
            .map(|cp| {
                cp.as_ref()
                    .and_then(|cp| busy.get(cp.name()))
                    .copied()
                    .unwrap_or(1000)
            })
            .collect(),
        weights: slot.weights.clone(),
    }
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

#[expect(
    clippy::too_many_arguments,
    reason = "explicit sampling policy and scene constraints"
)]
pub(crate) fn prepare_slot(
    policy: &super::CounterpartSelection,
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
    let weights = busy_weights(
        &options,
        counterpart_weights(policy, actor, player, &options),
        busy,
    );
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
    policy: &super::CounterpartSelection,
    f: &Facet,
    actor: &str,
    eligible: &[Candidate],
    player: &str,
    seed: &str,
) -> Realization {
    sample_weighted(policy, f, actor, eligible, player, seed, &BTreeMap::new())
}

/// Like [`sample`], multiplying each named counterpart's weight by `busy[name]`, per mille;
/// absent names, the player and the optional no-counterpart choice keep 1000.
pub fn sample_weighted(
    policy: &super::CounterpartSelection,
    f: &Facet,
    actor: &str,
    eligible: &[Candidate],
    player: &str,
    seed: &str,
    busy: &BTreeMap<String, u64>,
) -> Realization {
    let slot = prepare_slot(policy, f, actor, eligible, player, seed, busy, None)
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

#[cfg(test)]
mod policy_tests {
    use super::*;
    use crate::components::planning::drama::{CounterpartSelection, CounterpartSelectionConfig};
    fn policy(include_player: bool, share: f64) -> CounterpartSelection {
        CounterpartSelectionConfig::CorePartnerBias {
            partner_pairs: vec![["甲".into(), "乙".into()]],
            include_player,
            core_share: share,
        }
        .check(&["甲".into(), "乙".into()])
        .unwrap()
    }
    fn targets() -> Vec<Option<Counterpart>> {
        vec![
            Some(Counterpart::Npc("乙".into())),
            Some(Counterpart::Npc("丙".into())),
            Some(Counterpart::Npc("丁".into())),
            Some(Counterpart::Npc("戊".into())),
            Some(Counterpart::Player("会话玩家".into())),
            None,
        ]
    }
    #[test]
    fn arbitrary_names_player_switch_and_missing_partners() {
        let targets = targets();
        assert_eq!(
            counterpart_weights(&policy(true, 0.25), "甲", "会话玩家", &targets),
            [15, 10, 10, 10, 15, 12]
        );
        assert_eq!(
            counterpart_weights(&policy(false, 0.25), "甲", "会话玩家", &targets),
            [20, 15, 15, 15, 15, 16]
        );
        assert_eq!(
            counterpart_weights(&policy(true, 0.25), "甲", "另一玩家", &targets),
            [20, 15, 15, 15, 15, 16]
        );
        assert_eq!(
            counterpart_weights(&policy(true, 0.25), "甲", "甲", &targets),
            [20, 15, 15, 15, 15, 16]
        );
        assert_eq!(
            counterpart_weights(&policy(true, 0.25), "丙", "会话玩家", &targets),
            [15, 15, 15, 15, 20, 16]
        );
        assert_eq!(
            counterpart_weights(&policy(false, 0.25), "丙", "会话玩家", &targets),
            [1; 6]
        );
        let reverse = vec![
            Some(Counterpart::Npc("甲".into())),
            targets[1].clone(),
            targets[2].clone(),
            targets[3].clone(),
            targets[4].clone(),
            None,
        ];
        assert_eq!(
            counterpart_weights(&policy(true, 0.25), "乙", "会话玩家", &reverse),
            [15, 10, 10, 10, 15, 12]
        );
        for options in [&targets[..4], &targets[4..], &[]] {
            assert_eq!(
                counterpart_weights(&policy(true, 0.25), "甲", "会话玩家", options),
                vec![1; options.len()]
            );
        }
        let uniform = CounterpartSelectionConfig::Uniform {}.check(&[]).unwrap();
        assert_eq!(
            counterpart_weights(&uniform, "甲", "会话玩家", &targets),
            [1; 6]
        );
    }
    #[test]
    fn configurable_shares_preserve_solo_mass_before_busy_scaling() {
        let targets = targets();
        for (share, expected) in [
            (0.1, vec![15, 40, 40, 40, 15, 30]),
            (0.3, vec![45, 20, 20, 20, 45, 30]),
        ] {
            let weights = counterpart_weights(&policy(true, share), "甲", "会话玩家", &targets);
            assert_eq!(weights, expected);
            assert_eq!(weights[5] * 6, weights.iter().sum::<u64>());
            let busy = BTreeMap::from([("乙".into(), 200)]);
            let scaled = busy_weights(&targets, weights.clone(), &busy);
            for (index, w) in weights.iter().enumerate() {
                assert_eq!(scaled[index], w * if index == 0 { 200 } else { 1000 });
            }
        }
    }
    #[test]
    fn quarter_share_preserves_legacy_integer_weights_and_seeded_draws() {
        let policy = policy(true, 0.25);
        for named in 0..12usize {
            for partner in [false, true] {
                for player in [false, true] {
                    for solo in [false, true] {
                        let mut targets = (0..named)
                            .map(|n| Some(Counterpart::Npc(format!("other{n}"))))
                            .collect::<Vec<_>>();
                        if partner && named > 0 {
                            targets[0] = Some(Counterpart::Npc("乙".into()));
                        }
                        if player && named > 1 {
                            targets[1] = Some(Counterpart::Player("会话玩家".into()));
                        }
                        if solo {
                            targets.push(None);
                        }
                        let core = targets
                            .iter()
                            .flatten()
                            .filter(|cp| {
                                matches!(cp,Counterpart::Npc(n) if n=="乙")
                                    || matches!(cp,Counterpart::Player(n) if n=="会话玩家")
                            })
                            .count();
                        let others = named - core;
                        let legacy = if named <= 4 || core == 0 || others == 0 {
                            vec![1; targets.len()]
                        } else {
                            targets
                                .iter()
                                .map(|cp| match cp {
                                    Some(Counterpart::Npc(n)) if n == "乙" => {
                                        (others * named) as u64
                                    }
                                    Some(Counterpart::Player(n)) if n == "会话玩家" => {
                                        (others * named) as u64
                                    }
                                    Some(_) => ((4 - core) * named) as u64,
                                    None => (4 * others) as u64,
                                })
                                .collect::<Vec<_>>()
                        };
                        let current = counterpart_weights(&policy, "甲", "会话玩家", &targets);
                        assert_eq!(current, legacy);
                        if !targets.is_empty() {
                            for seed in 0..50 {
                                assert_eq!(
                                    pick(&seed.to_string(), "counterpart-甲", &current),
                                    pick(&seed.to_string(), "counterpart-甲", &legacy)
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
