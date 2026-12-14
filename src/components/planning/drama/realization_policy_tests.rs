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
