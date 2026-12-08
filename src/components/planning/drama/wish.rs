//! Local `wish-seed-v1` triplet draw and surface selection for character wishes.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{
    ConfigChecked, DramaConfig, DramaState, pick,
    realization::{Counterpart, counterpart_weights},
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

/// Deterministically sample `(owner, facet, preferred_partner)` on the `wish-seed-v1` stream.
pub(crate) fn sample_wish_seed(
    config: &DramaConfig<ConfigChecked>,
    state: &DramaState,
    player: &str,
    seed: &str,
    turn: usize,
) -> Option<(WishSeedTarget, WishSeedTrace)> {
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
        let has_facet = config
            .facets()
            .iter()
            .any(|f| f.wish_eligible && f.characters.contains(actor));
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
        .filter(|f| f.wish_eligible && f.characters.contains(&owner))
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

    let partner_policy = config.wish_partner_selection()?;
    let mut targets: Vec<Option<Counterpart>> = config
        .characters()
        .iter()
        .filter(|actor| *actor != &owner && actor.as_str() != player)
        .cloned()
        .map(|actor| Some(Counterpart::Npc(actor)))
        .collect();
    if partner_policy.includes_player() && !player.is_empty() && owner != player {
        targets.push(Some(Counterpart::Player(player.to_owned())));
    }
    if partner_policy.allow_solo() {
        targets.push(None);
    }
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
mod tests {
    use super::super::events::{CharacterWish, WishStatus};
    use super::super::tests::intervention_fixture;
    use super::*;

    #[test]
    fn roster_player_appears_only_when_the_policy_includes_the_player() {
        for include_player in [false, true] {
            let (mut config, _, actors) = intervention_fixture();
            config.event_designer_mut().wish.enabled = true;
            config
                .facets_mut()
                .iter_mut()
                .for_each(|f| f.wish_eligible = true);
            config.event_designer_mut().wish.partner_selection =
                super::super::WishPartnerSelectionConfig::Uniform {
                    include_player,
                    allow_solo: true,
                };
            let checked = config.check(&actors).unwrap();
            let (_, trace) =
                sample_wish_seed(&checked, &DramaState::default(), "a", "seed", 1).unwrap();
            assert_eq!(
                trace
                    .partners
                    .iter()
                    .filter(|p| p.as_deref() == Some("a"))
                    .count(),
                usize::from(include_player)
            );
        }
    }

    #[test]
    fn sample_wish_seed_excludes_dormant_owners_and_uses_independent_partner_policy() {
        let (mut config, _, actors) = intervention_fixture();
        config.event_designer_mut().wish.enabled = true;
        config.event_designer_mut().wish.partner_selection =
            super::super::WishPartnerSelectionConfig::CorePartnerBias {
                partner_pairs: vec![["a".into(), "b".into()]],
                include_player: true,
                core_share: 0.25,
                allow_solo: true,
            };
        // Mark facet 0 wish_eligible = false, facet 1 & 2 wish_eligible = true.
        config.facets_mut()[0].wish_eligible = false;
        let checked = config.check(&actors).unwrap();
        let mut state = DramaState::default();
        // Give 'a' and 'b' active Dormant wishes so only 'c' can be sampled as owner.
        state.creative.wishes.push(CharacterWish {
            id: "w1".into(),
            owner: "a".into(),
            facet_id: "f1".into(),
            preferred_partner: Some("b".into()),
            wish: "wish a".into(),
            origin_turn: 1,
            status: WishStatus::Dormant,
            surfaced_turn: None,
            unperformed_attempts: 0,
            closed_reason: None,
        });
        state.creative.wishes.push(CharacterWish {
            id: "w2".into(),
            owner: "b".into(),
            facet_id: "f1".into(),
            preferred_partner: None,
            wish: "wish b".into(),
            origin_turn: 2,
            status: WishStatus::Dormant,
            surfaced_turn: None,
            unperformed_attempts: 0,
            closed_reason: None,
        });

        let (target, trace) =
            sample_wish_seed(&checked, &state, "player", "wish-test-seed", 3).unwrap();
        assert_eq!(target.owner, "c");
        assert!(target.facet.id == "f1" || target.facet.id == "f2");
        assert!(!trace.facets.contains(&"f0".to_owned()));
        // Full roster partner candidates: a, b, player, None (solo)
        assert_eq!(
            trace.partners,
            vec![
                Some("a".into()),
                Some("b".into()),
                Some("player".into()),
                None
            ]
        );

        // Giving 'c' a Dormant wish exhausts owners and yields None.
        state.creative.wishes.push(CharacterWish {
            id: "w3".into(),
            owner: "c".into(),
            facet_id: "f1".into(),
            preferred_partner: None,
            wish: "wish c".into(),
            origin_turn: 3,
            status: WishStatus::Dormant,
            surfaced_turn: None,
            unperformed_attempts: 0,
            closed_reason: None,
        });
        assert!(sample_wish_seed(&checked, &state, "player", "wish-test-seed", 4).is_none());
    }

    #[test]
    fn shared_facets_decay_wish_weights_across_owners_while_exclusive_facets_stay_isolated() {
        let (mut config, _, actors) = intervention_fixture();
        config.event_designer_mut().wish.enabled = true;
        // f0: shared across a, b, c; f1: exclusive to c; f2: exclusive to a.
        config.facets_mut()[1].characters = vec!["c".into()];
        config.facets_mut()[2].characters = vec!["a".into()];
        let checked = config.check(&actors).unwrap();
        let mut state = DramaState::default();
        // Keep only 'c' eligible as owner by giving 'a' and 'b' Dormant wishes.
        state.creative.wishes.push(CharacterWish {
            id: "w-a".into(),
            owner: "a".into(),
            facet_id: "f0".into(),
            preferred_partner: None,
            wish: "shared wish by a".into(),
            origin_turn: 1,
            status: WishStatus::Dormant,
            surfaced_turn: None,
            unperformed_attempts: 0,
            closed_reason: None,
        });
        state.creative.wishes.push(CharacterWish {
            id: "w-b".into(),
            owner: "b".into(),
            facet_id: "f2".into(),
            preferred_partner: None,
            wish: "other wish by b".into(),
            origin_turn: 2,
            status: WishStatus::Dormant,
            surfaced_turn: None,
            unperformed_attempts: 0,
            closed_reason: None,
        });
        // Another actor appeared with shared f0 in prose; f1 never appeared.
        state.appearances.push(super::super::AppearanceBatch {
            turn: 2,
            facets: vec![super::super::Appearance {
                actor: "b".into(),
                facet_id: "f0".into(),
            }],
        });

        let (_, trace) =
            sample_wish_seed(&checked, &state, "player", "wish-shared-decay", 3).unwrap();
        assert_eq!(trace.owner, "c");
        assert_eq!(trace.facets, vec!["f0".to_owned(), "f1".to_owned()]);
        // For shared f0: appeared=1 (by b, penalty 2) + wish_used=1 (by a, penalty 4) => 1000 / 7 = 142.
        // For exclusive f1: appeared=0, wish_used=0 => 1000.
        assert_eq!(trace.facet_weights, vec![142, 1000]);
    }
}

