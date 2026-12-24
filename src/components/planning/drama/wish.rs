//! Local `wish-seed-v1` triplet draw and surface selection for character wishes.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{
    ConfigChecked, DramaConfig, DramaState, Facet, WishPartnerSelection, pick,
    realization::{Counterpart, Target, counterpart_weights},
};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WishSeedFacet {
    pub id: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WishSeedTarget {
    pub owner: String,
    pub facet: WishSeedFacet,
    pub preferred_partner: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct WishSeedTrace {
    pub seed: String,
    pub owners: Vec<String>,
    pub owner_weights: Vec<u64>,
    pub owner_roll: u64,
    pub owner: String,
    pub facets: Vec<String>,
    pub facet_weights: Vec<u64>,
    pub facet_roll: u64,
    pub facet_id: String,
    pub partners: Vec<Option<String>>,
    pub partner_weights: Vec<u64>,
    pub partner_roll: u64,
    pub preferred_partner: Option<String>,
}

pub(crate) struct ReadyWish {
    pub(crate) wish: super::events::CharacterWish,
    pub(crate) seed_trace: WishSeedTrace,
}

fn wish_partner_targets(
    facet: &Facet,
    owner: &str,
    characters: &[String],
    player: &str,
    partner_policy: &WishPartnerSelection,
) -> Vec<Option<Counterpart>> {
    let mut npcs = BTreeSet::new();
    let mut allow_player = false;
    let mut allow_solo = false;
    for profile in &facet.profiles {
        if !profile.required {
            allow_solo = true;
        }
        match &profile.target {
            Target::Player => {
                allow_player = true;
            }
            Target::SceneParticipant => {
                for actor in characters {
                    if actor != owner && actor != player {
                        npcs.insert(actor.as_str());
                    }
                }
                allow_player = true;
            }
            Target::SceneNpc => {
                for actor in characters {
                    if actor != owner && actor != player {
                        npcs.insert(actor.as_str());
                    }
                }
            }
            Target::Specific(name) => {
                if name == player {
                    if name != owner {
                        allow_player = true;
                    }
                } else if name != owner && characters.iter().any(|c| c == name) {
                    npcs.insert(name.as_str());
                }
            }
        }
    }
    let mut targets: Vec<Option<Counterpart>> = characters
        .iter()
        .filter(|actor| npcs.contains(actor.as_str()))
        .cloned()
        .map(|actor| Some(Counterpart::Npc(actor)))
        .collect();
    if allow_player && partner_policy.includes_player() && !player.is_empty() && owner != player {
        targets.push(Some(Counterpart::Player(player.to_owned())));
    }
    if allow_solo && partner_policy.allow_solo() {
        targets.push(None);
    }
    targets
}

/// Deterministically sample `(owner, facet, preferred_partner)` on the `wish-seed-v1` stream.
pub(crate) fn sample_wish_seed(
    config: &DramaConfig<ConfigChecked>,
    state: &DramaState,
    player: &str,
    seed: &str,
    turn: usize,
) -> Option<(WishSeedTarget, WishSeedTrace)> {
    let partner_policy = config.wish_partner_selection()?;
    let wish_cfg = &config.event_designer().wish;
    let dormant_owners: BTreeSet<&str> = state
        .creative
        .wishes
        .iter()
        .filter(|w| w.status == super::events::WishStatus::Dormant)
        .map(|w| w.owner.as_str())
        .collect();
    let mut owners = Vec::new();
    let mut owner_weights = Vec::new();
    for actor in config.characters() {
        if actor == player || dormant_owners.contains(actor.as_str()) {
            continue;
        }
        let has_facet = config.facets().iter().any(|f| {
            f.wish_eligible
                && f.characters.contains(actor)
                && !wish_partner_targets(f, actor, config.characters(), player, partner_policy)
                    .is_empty()
        });
        if !has_facet {
            continue;
        }
        let recent_count = u64::try_from(
            state
                .creative
                .wishes
                .iter()
                .rev()
                .take(wish_cfg.dedup_window)
                .filter(|w| w.owner == *actor)
                .count(),
        )
        .unwrap_or(u64::MAX);
        let dedup_window = u64::try_from(wish_cfg.dedup_window).unwrap_or(u64::MAX);
        let age = state
            .creative
            .wishes
            .iter()
            .filter(|w| w.owner == *actor)
            .map(|w| w.origin_turn)
            .max()
            .map_or(dedup_window.saturating_add(1), |last| {
                u64::try_from(turn.saturating_sub(last))
                    .unwrap_or(u64::MAX)
                    .min(dedup_window)
            });
        let base = (1000 / 1u64.saturating_add(recent_count.saturating_mul(2))).max(1);
        let weight = base.saturating_add(age.saturating_mul(100));
        owners.push(actor.clone());
        owner_weights.push(weight);
    }
    if owners.is_empty() {
        return None;
    }
    let (owner_idx, owner_roll) = pick(seed, "wish-seed-v1:owner", &owner_weights);
    let owner = owners[owner_idx].clone();

    let d = &config.intervention().diversity;
    let eligible_facets: Vec<_> = config
        .facets()
        .iter()
        .filter(|f| {
            f.wish_eligible
                && f.characters.contains(&owner)
                && !wish_partner_targets(f, &owner, config.characters(), player, partner_policy)
                    .is_empty()
        })
        .collect();
    if eligible_facets.is_empty() {
        return None;
    }
    let mut facet_ids = Vec::with_capacity(eligible_facets.len());
    let mut facet_weights = Vec::with_capacity(eligible_facets.len());
    for f in &eligible_facets {
        let shared = f.characters.len() > 1;
        let appeared = state.recent_facet_appearances(d.appearance_window, f, &owner);
        let wish_used = u64::try_from(
            state
                .creative
                .wishes
                .iter()
                .rev()
                .take(wish_cfg.dedup_window)
                .filter(|w| w.facet_id == f.id && (shared || w.owner == owner))
                .count(),
        )
        .unwrap_or(u64::MAX);
        let penalty = appeared
            .saturating_mul(d.appearance_penalty)
            .saturating_add(wish_used.saturating_mul(d.appearance_penalty.saturating_mul(2)));
        let weight = (1000 / 1u64.saturating_add(penalty)).max(1);
        facet_ids.push(f.id.clone());
        facet_weights.push(weight);
    }
    let (chosen_facet_index, facet_roll) = pick(seed, "wish-seed-v1:facet", &facet_weights);
    let chosen_facet = eligible_facets[chosen_facet_index];

    let targets = wish_partner_targets(
        chosen_facet,
        &owner,
        config.characters(),
        player,
        partner_policy,
    );
    if targets.is_empty() {
        return None;
    }
    let partner_weights = counterpart_weights(partner_policy.policy(), &owner, player, &targets);
    let (partner_idx, partner_roll) = pick(seed, "wish-seed-v1:partner", &partner_weights);
    let partners: Vec<Option<String>> = targets
        .iter()
        .map(|target| target.as_ref().map(|cp| cp.name().to_owned()))
        .collect();
    let preferred_partner = partners[partner_idx].clone();

    let target = WishSeedTarget {
        owner: owner.clone(),
        facet: WishSeedFacet {
            id: chosen_facet.id.clone(),
            description: chosen_facet.description.clone(),
        },
        preferred_partner: preferred_partner.clone(),
    };
    let trace = WishSeedTrace {
        seed: seed.to_owned(),
        owners,
        owner_weights,
        owner_roll,
        owner,
        facets: facet_ids,
        facet_weights,
        facet_roll,
        facet_id: chosen_facet.id.clone(),
        partners,
        partner_weights,
        partner_roll,
        preferred_partner,
    };
    Some((target, trace))
}

#[cfg(test)]
#[path = "wish_tests.rs"]
mod tests;
