use super::super::events::{CharacterWish, WishStatus};
use super::super::tests::intervention_fixture;
use super::*;

#[test]
fn roster_player_appears_only_when_the_policy_includes_the_player() {
    for include_player in [false, true] {
        let (mut config, _, actors) = intervention_fixture();
        config.event_designer_mut().wish.enabled = true;
        config.facets_mut().iter_mut().for_each(|f| {
            f.wish_eligible = true;
            f.profiles
                .iter_mut()
                .for_each(|p| p.target = Target::SceneParticipant);
        });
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
    config.facets_mut().iter_mut().for_each(|f| {
        f.profiles
            .iter_mut()
            .for_each(|p| p.target = Target::SceneParticipant);
    });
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

#[test]
fn sample_wish_seed_restricts_partners_to_facet_profile_targets_and_required_flag() {
    // 1. Target::Player with required=true only allows player (never NPCs or solo).
    {
        let (mut config, _, actors) = intervention_fixture();
        config.event_designer_mut().wish.enabled = true;
        config.event_designer_mut().wish.partner_selection =
            super::super::WishPartnerSelectionConfig::Uniform {
                include_player: true,
                allow_solo: true,
            };
        config.facets_mut().iter_mut().for_each(|f| {
            f.wish_eligible = f.id == "f0";
            f.profiles.iter_mut().for_each(|p| {
                p.target = Target::Player;
                p.required = true;
            });
        });
        let checked = config.check(&actors).unwrap();
        let (target, trace) =
            sample_wish_seed(&checked, &DramaState::default(), "player", "seed-player", 1).unwrap();
        assert_eq!(trace.partners, vec![Some("player".into())]);
        assert_eq!(target.preferred_partner.as_deref(), Some("player"));
    }

    // 2. Target::Player with required=true and include_player=false yields no eligible facet.
    {
        let (mut config, _, actors) = intervention_fixture();
        config.event_designer_mut().wish.enabled = true;
        config.event_designer_mut().wish.partner_selection =
            super::super::WishPartnerSelectionConfig::Uniform {
                include_player: false,
                allow_solo: true,
            };
        config.facets_mut().iter_mut().for_each(|f| {
            f.wish_eligible = f.id == "f0";
            f.profiles.iter_mut().for_each(|p| {
                p.target = Target::Player;
                p.required = true;
            });
        });
        let checked = config.check(&actors).unwrap();
        assert!(
            sample_wish_seed(&checked, &DramaState::default(), "player", "seed-no-player", 1)
                .is_none()
        );
    }

    // 3. Target::Specific("b") with required=true restricts owner "a" to ONLY "b" (no solo).
    {
        let (mut config, _, actors) = intervention_fixture();
        config.event_designer_mut().wish.enabled = true;
        config.event_designer_mut().wish.partner_selection =
            super::super::WishPartnerSelectionConfig::Uniform {
                include_player: true,
                allow_solo: true,
            };
        config.facets_mut().iter_mut().for_each(|f| {
            f.wish_eligible = f.id == "f0";
            f.characters = vec!["a".into()];
            f.profiles.iter_mut().for_each(|p| {
                p.target = Target::Specific("b".into());
                p.required = true;
            });
        });
        let checked = config.check(&actors).unwrap();
        let (target, trace) =
            sample_wish_seed(&checked, &DramaState::default(), "player", "seed-spec", 1).unwrap();
        assert_eq!(target.owner, "a");
        assert_eq!(trace.partners, vec![Some("b".into())]);
        assert_eq!(target.preferred_partner.as_deref(), Some("b"));
    }

    // 4. Target::SceneNpc excludes player even when include_player=true, and keeps solo only if optional.
    {
        let (mut config, _, actors) = intervention_fixture();
        config.event_designer_mut().wish.enabled = true;
        config.event_designer_mut().wish.partner_selection =
            super::super::WishPartnerSelectionConfig::Uniform {
                include_player: true,
                allow_solo: true,
            };
        config.facets_mut().iter_mut().for_each(|f| {
            f.wish_eligible = f.id == "f0";
            f.characters = vec!["c".into()];
            f.profiles.iter_mut().for_each(|p| {
                p.target = Target::SceneNpc;
                p.required = false;
            });
        });
        let checked = config.check(&actors).unwrap();
        let (_, trace) =
            sample_wish_seed(&checked, &DramaState::default(), "player", "seed-npc", 1).unwrap();
        assert_eq!(trace.partners, vec![Some("a".into()), Some("b".into()), None]);
    }
}
