//! Explicit realization profiles. Scale and counterpart relation are independent axes.
use crate::drama::{Eligibility, Facet, pick};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(
    Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq, PartialOrd, Ord,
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
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Realization {
    pub scale: Scale,
    pub required: bool,
    pub relation: Option<Relation>,
    pub counterpart: Option<String>,
    pub player_dependent: bool,
}
pub fn default_profiles() -> Vec<Profile> {
    [Scale::SingleBeat, Scale::MultiBeat]
        .into_iter()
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
    pub(crate) fn targets(
        &self,
        actor: &str,
        eligible: &[Eligibility],
        player: &str,
    ) -> Vec<String> {
        match &self.target {
            Target::Player => vec![player.into()],
            Target::SceneNpc => eligible
                .iter()
                .filter(|e| e.available && e.actor != actor)
                .map(|e| e.actor.clone())
                .collect(),
            Target::Specific(name) => eligible
                .iter()
                .filter(|e| e.available && &e.actor == name && e.actor != actor)
                .map(|e| e.actor.clone())
                .collect(),
        }
    }
}
pub fn legal_profiles(
    f: &Facet,
    actor: &str,
    eligible: &[Eligibility],
    player: &str,
) -> Vec<Profile> {
    f.profiles
        .iter()
        .filter(|p| {
            (f.impact != crate::drama::Impact::MultiBeatOnly || p.scale == Scale::MultiBeat)
                && (!p.required || !p.targets(actor, eligible, player).is_empty())
        })
        .cloned()
        .collect()
}
pub fn sample(
    f: &Facet,
    actor: &str,
    eligible: &[Eligibility],
    player: &str,
    seed: &str,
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
    let mut targets: Vec<Option<String>> = p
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
        &vec![1; targets.len()],
    );
    let counterpart = targets[index].clone();
    Realization {
        scale,
        required: p.required,
        relation: counterpart.as_ref().map(|_| p.relation),
        player_dependent: counterpart.as_deref() == Some(player),
        counterpart,
    }
}
