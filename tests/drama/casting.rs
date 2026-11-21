use super::support::{catalog, eligible as facts};
use nekos::components::planning::drama::Candidate;

fn eligible(actor: &str, available: bool) -> Candidate {
    Candidate::from_projection(&facts(actor, available))
}
use nekos::components::planning::drama::Impact;
use nekos::components::planning::drama::realization::Profile;
use nekos::components::planning::drama::realization::Relation;
use nekos::components::planning::drama::realization::Scale;
use nekos::components::planning::drama::realization::Target;
use nekos::components::planning::drama::realization::legal_profiles;

fn policy() -> &'static nekos::components::planning::drama::CounterpartSelection {
    static POLICY: std::sync::OnceLock<nekos::components::planning::drama::CounterpartSelection> =
        std::sync::OnceLock::new();
    POLICY.get_or_init(|| {
        nekos::components::planning::config::file::PlanningConfigFile::load(std::path::Path::new(
            "planning.toml",
        ))
        .unwrap()
        .resolve_checked(std::path::Path::new("."))
        .unwrap()
        .unwrap()
        .drama()
        .unwrap()
        .counterpart_selection()
        .clone()
    })
}

fn sample(
    f: &nekos::components::planning::drama::Facet,
    actor: &str,
    pool: &[Candidate],
    player: &str,
    seed: &str,
) -> nekos::components::planning::drama::realization::Realization {
    nekos::components::planning::drama::realization::sample(policy(), f, actor, pool, player, seed)
}
fn sample_weighted(
    f: &nekos::components::planning::drama::Facet,
    actor: &str,
    pool: &[Candidate],
    player: &str,
    seed: &str,
    busy: &std::collections::BTreeMap<String, u64>,
) -> nekos::components::planning::drama::realization::Realization {
    nekos::components::planning::drama::realization::sample_weighted(
        policy(),
        f,
        actor,
        pool,
        player,
        seed,
        busy,
    )
}

#[test]
fn profiles_require_actual_counterparts_and_never_summon_offscreen_family() {
    let c = catalog();
    let f = c.facets().iter().find(|f| f.id == "vanilla_3").unwrap();
    let pool = vec![eligible("香草", true), eligible("巧克力", false)];
    assert!(legal_profiles(f, "香草", &pool, "嘉祥").is_empty());
    let pool = vec![eligible("香草", true), eligible("巧克力", true)];
    for seed in 0..100 {
        let s = sample(f, "香草", &pool, "嘉祥", &seed.to_string());
        assert_eq!(s.counterpart().map(String::as_str), Some("巧克力"));
        assert!(!s.player_dependent());
    }
}

#[test]
fn independent_personal_profiles_allow_solo_and_player_only_when_explicit() {
    let c = catalog();
    let pool = vec![eligible("红豆", true)];
    let mut f = c
        .facets()
        .iter()
        .find(|f| f.id == "azuki_2")
        .unwrap()
        .clone();
    for p in &mut f.profiles {
        p.target = Target::SceneNpc;
    }
    for n in 0..100 {
        let s = sample(&f, "红豆", &pool, "嘉祥", &n.to_string());
        assert!(s.counterpart().is_none());
    }
    let f = c.facets().iter().find(|f| f.id == "azuki_3").unwrap();
    let s = sample(f, "红豆", &pool, "嘉祥", "one");
    assert_eq!(s.counterpart().map(String::as_str), Some("嘉祥"));
    assert!(s.player_dependent());
}

#[test]
fn scene_participant_adds_player_without_changing_profile_draws() {
    let c = catalog();
    let f = c
        .facets()
        .iter()
        .find(|f| f.id == "vanilla_preference")
        .unwrap();
    let mut npc_only = f.clone();
    for p in &mut npc_only.profiles {
        p.target = Target::SceneNpc;
    }
    let pool = vec![
        eligible("香草", true),
        eligible("巧克力", true),
        eligible("枫", true),
        eligible("椰子", false),
    ];
    let mut saw_player = false;
    let mut saw_npc = false;
    let mut saw_solo = false;
    for n in 0..256 {
        let seed = n.to_string();
        let before = sample(&npc_only, "香草", &pool, "嘉祥", &seed);
        let after = sample(f, "香草", &pool, "嘉祥", &seed);
        assert_eq!(before.scale, after.scale);
        assert_eq!(before.required(), after.required());
        if before.relation().is_some() && after.relation().is_some() {
            assert_eq!(before.relation(), after.relation());
        }
        assert_eq!(
            after.player_dependent(),
            after.counterpart().map(String::as_str) == Some("嘉祥")
        );
        match after.counterpart().map(String::as_str) {
            Some("嘉祥") => saw_player = true,
            Some("巧克力" | "枫") => saw_npc = true,
            None => {
                assert!(!after.required());
                saw_solo = true;
            }
            other => panic!("unexpected counterpart: {other:?}"),
        }
    }
    assert!(saw_player && saw_npc && saw_solo);
    // The player remains available when no NPC counterpart is available.
    let solo_pool = vec![eligible("香草", true)];
    assert_eq!(
        legal_profiles(f, "香草", &solo_pool, "嘉祥").len(),
        f.profiles.len()
    );
}

#[test]
fn production_targets_preserve_specific_relationships_and_reach_characterizations() {
    let c = catalog();
    for (id, target) in [
        ("maple_3", Target::Player),
        ("maple_6", Target::Player),
        ("shigure_3", Target::SceneNpc),
        ("vanilla_3", Target::Specific("巧克力".into())),
        ("vanilla_5", Target::Specific("巧克力".into())),
        ("chocola_5", Target::Specific("香草".into())),
        ("coconut_5", Target::Specific("红豆".into())),
        ("cinnamon_4", Target::Specific("枫".into())),
    ] {
        let f = c.facets().iter().find(|f| f.id == id).unwrap();
        assert!(f.profiles.iter().all(|p| p.target == target), "{id}");
    }
    let pool: Vec<_> = [
        "巧克力",
        "香草",
        "红豆",
        "椰子",
        "枫",
        "桂",
        "水无月时雨",
        "草莓",
    ]
    .into_iter()
    .map(|name| eligible(name, true))
    .collect();
    for candidate in &c.characterizations().candidates {
        let f = c
            .facets()
            .iter()
            .find(|f| f.id == candidate.facet_id)
            .unwrap();
        assert!(
            (0..256).any(|n| {
                sample(f, &candidate.actor, &pool, "嘉祥", &n.to_string())
                    .counterpart()
                    .map(String::as_str)
                    == Some(candidate.counterpart.as_str())
            }),
            "unreachable characterization: {}",
            candidate.id
        );
    }
}

#[test]
fn configured_partner_counterparts_keep_legacy_distribution_in_both_directions() {
    let c = catalog();
    let mut f = c.facets()[0].clone();
    f.impact = Impact::SingleOrMultiBeat;
    f.profiles = vec![Profile {
        scale: Scale::SingleBeat,
        scale_weight: 1,
        relation_weight: 1,
        required: true,
        relation: Relation::Interaction,
        target: Target::SceneNpc,
    }];
    let names = ["巧克力", "香草", "红豆", "椰子", "枫", "桂"];
    let pool: Vec<_> = names.iter().map(|name| eligible(name, true)).collect();
    for (actor, partner) in [
        ("巧克力", "香草"),
        ("香草", "巧克力"),
        ("红豆", "椰子"),
        ("椰子", "红豆"),
        ("枫", "桂"),
        ("桂", "枫"),
    ] {
        let mut counts = std::collections::BTreeMap::new();
        for seed in 0..4000 {
            let s = sample(&f, actor, &pool, "嘉祥", &seed.to_string());
            let target = s.counterpart().cloned().unwrap();
            assert_ne!(target, actor);
            *counts.entry(target).or_insert(0) += 1;
        }
        assert_eq!(counts.len(), 5);
        assert!(
            (850..1150).contains(&counts[partner]),
            "{actor}: {counts:?}"
        );
        for (name, count) in &counts {
            if name != partner {
                assert!((620..880).contains(count), "{actor}: {counts:?}");
            }
        }
    }

    // Optional profiles retain their original 1/(named targets + 1) solo rate.
    f.profiles[0].required = false;
    let mut solo = 0;
    let mut partner = 0;
    for seed in 0..6000 {
        match sample(&f, "香草", &pool, "嘉祥", &seed.to_string())
            .counterpart()
            .map(String::as_str)
        {
            None => solo += 1,
            Some("巧克力") => partner += 1,
            Some(_) => {}
        }
    }
    assert!((850..1150).contains(&solo));
    assert!((1100..1400).contains(&partner));

    // An unavailable partner gets no draw; remaining candidates stay uniform.
    f.profiles[0].required = true;
    let mut pool = pool;
    *pool
        .iter_mut()
        .find(|e| e.facts().actor == "巧克力")
        .unwrap() = eligible("巧克力", false);
    let mut counts = std::collections::BTreeMap::new();
    for seed in 0..4000 {
        let s = sample(&f, "香草", &pool, "嘉祥", &seed.to_string());
        *counts.entry(s.counterpart().cloned().unwrap()).or_insert(0) += 1;
    }
    assert_eq!(counts.len(), 4);
    assert!(counts.values().all(|count| (850..1150).contains(count)));
}

#[test]
fn profile_scale_is_not_weighted_by_number_of_relation_options() {
    let c = catalog();
    let f = c.facets().iter().find(|f| f.id == "chocola_1").unwrap();
    let pool = vec![eligible("巧克力", true), eligible("香草", true)];
    let mut counts = [0; 2];
    for n in 0..3000 {
        let s = sample(f, "巧克力", &pool, "嘉祥", &n.to_string());
        counts[match s.scale {
            Scale::SingleBeat => 0,
            Scale::MultiBeat => 1,
        }] += 1;
        assert_eq!(s, sample(f, "巧克力", &pool, "嘉祥", &n.to_string()));
    }
    assert!(counts.iter().all(|n| (1300..1700).contains(n)));
}

#[test]
fn ordinary_counterparts_busy_elsewhere_are_drawn_less_often_and_idle_streams_are_unchanged() {
    let c = catalog();
    let f = c.facets().iter().find(|f| f.id == "shared_play").unwrap();
    let pool = vec![
        eligible("巧克力", true),
        eligible("红豆", true),
        eligible("椰子", true),
    ];
    let idle = std::collections::BTreeMap::new();
    let busy = std::collections::BTreeMap::from([("红豆".to_string(), 150)]);
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for seed in 0..2000 {
        let seed = seed.to_string();
        assert_eq!(
            sample_weighted(f, "巧克力", &pool, "嘉祥", &seed, &idle),
            sample(f, "巧克力", &pool, "嘉祥", &seed)
        );
        let s = sample_weighted(f, "巧克力", &pool, "嘉祥", &seed, &busy);
        if let Some(name) = s.counterpart().cloned() {
            *counts.entry(name).or_default() += 1;
        }
    }
    assert!(counts["红豆"] > 0);
    assert!(counts["椰子"] > 4 * counts["红豆"]);
}

#[test]
fn core_counterpart_weights_give_configured_partner_and_player_25_percent_each_when_five_plus_named()
 {
    let c = catalog();
    let mut facet = c.facets()[0].clone();
    facet.impact = Impact::SingleOrMultiBeat;
    facet.profiles = vec![Profile {
        scale: Scale::SingleBeat,
        scale_weight: 1,
        relation_weight: 1,
        required: true,
        relation: Relation::Interaction,
        target: Target::SceneParticipant,
    }];

    // Named = 5 with both paired partner and player present: 25% partner + 25% player + 50% others.
    let pool_five: Vec<_> = ["巧克力", "香草", "红豆", "椰子", "枫"]
        .into_iter()
        .map(|name| eligible(name, true))
        .collect();
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for seed in 0..8000 {
        let s = sample(&facet, "巧克力", &pool_five, "嘉祥", &seed.to_string());
        *counts.entry(s.counterpart().cloned().unwrap()).or_default() += 1;
    }
    assert_eq!(counts.len(), 5);
    assert!((1800..2200).contains(&counts["香草"]), "{counts:?}");
    assert!((1800..2200).contains(&counts["嘉祥"]), "{counts:?}");
    for other in ["红豆", "椰子", "枫"] {
        assert!((1150..1520).contains(&counts[other]), "{other}: {counts:?}");
    }

    // Optional profile strictly preserves 1 / (named + 1) Solo rate alongside 25% + 25% + 50%.
    facet.profiles[0].required = false;
    let mut solo = 0usize;
    let mut opt_counts = std::collections::BTreeMap::<String, usize>::new();
    for seed in 0..6000 {
        let s = sample(&facet, "巧克力", &pool_five, "嘉祥", &seed.to_string());
        match s.counterpart().cloned() {
            None => solo += 1,
            Some(cp) => *opt_counts.entry(cp).or_default() += 1,
        }
    }
    assert!((850..1150).contains(&solo), "solo={solo}");
    assert!((1100..1400).contains(&opt_counts["香草"]), "{opt_counts:?}");
    assert!((1100..1400).contains(&opt_counts["嘉祥"]), "{opt_counts:?}");
    for other in ["红豆", "椰子", "枫"] {
        assert!(
            (700..970).contains(&opt_counts[other]),
            "{other}: {opt_counts:?}"
        );
    }

    // Single core partner (草莓 has no paired partner, SceneParticipant adds player): 25% + 75%.
    facet.profiles[0].required = true;
    let pool_single_core: Vec<_> = ["草莓", "巧克力", "香草", "红豆", "椰子"]
        .into_iter()
        .map(|name| eligible(name, true))
        .collect();
    let mut single_counts = std::collections::BTreeMap::<String, usize>::new();
    for seed in 0..8000 {
        let s = sample(&facet, "草莓", &pool_single_core, "嘉祥", &seed.to_string());
        *single_counts
            .entry(s.counterpart().cloned().unwrap())
            .or_default() += 1;
    }
    assert_eq!(single_counts.len(), 5);
    assert!(
        (1800..2200).contains(&single_counts["嘉祥"]),
        "{single_counts:?}"
    );
    for other in ["巧克力", "香草", "红豆", "椰子"] {
        assert!(
            (1320..1680).contains(&single_counts[other]),
            "{other}: {single_counts:?}"
        );
    }

    // Below 5 named targets (named = 4 and named = 3): uniform weights even with core partners.
    let pool_four: Vec<_> = ["巧克力", "香草", "红豆", "椰子"]
        .into_iter()
        .map(|name| eligible(name, true))
        .collect();
    let mut four_counts = std::collections::BTreeMap::<String, usize>::new();
    for seed in 0..4000 {
        let s = sample(&facet, "巧克力", &pool_four, "嘉祥", &seed.to_string());
        *four_counts
            .entry(s.counterpart().cloned().unwrap())
            .or_default() += 1;
    }
    assert_eq!(four_counts.len(), 4);
    assert!(
        four_counts.values().all(|n| (850..1150).contains(n)),
        "{four_counts:?}"
    );

    let pool_three: Vec<_> = ["巧克力", "香草", "红豆"]
        .into_iter()
        .map(|name| eligible(name, true))
        .collect();
    let mut three_counts = std::collections::BTreeMap::<String, usize>::new();
    for seed in 0..3000 {
        let s = sample(&facet, "巧克力", &pool_three, "嘉祥", &seed.to_string());
        *three_counts
            .entry(s.counterpart().cloned().unwrap())
            .or_default() += 1;
    }
    assert_eq!(three_counts.len(), 3);
    assert!(
        three_counts.values().all(|n| (850..1150).contains(n)),
        "{three_counts:?}"
    );
}
