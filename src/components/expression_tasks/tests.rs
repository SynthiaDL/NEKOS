use super::config::*;
use super::policy::*;
use super::*;
use crate::components::context::HistorySelection;

fn task() -> TaskConfig {
    TaskConfig {
        id: "arbitrary-task".into(),
        enabled: true,
        writer_model: "writer".into(),
        instructions: "classify".into(),
        question: "labels".into(),
        context: ContextConfig {
            scene: false,
            recent_turns: 1,
            include_target_narrative: true,
            world: WorldMode::None,
        },
        ruleset: RuleSet {
            version: 2,
            speakers: vec!["红豆".into(), "香草".into()],
            aliases: BTreeMap::new(),
            rules: vec![Rule {
                id: "arbitrary-rule".into(),
                enabled: true,
                actors: vec!["红豆".into(), "香草".into()],
                definition: "definition".into(),
                repair: "repair".into(),
                decision: DecisionConfig::Frequency {
                    groups: ["红豆", "香草"]
                        .into_iter()
                        .map(|actor| Group {
                            id: GroupId::Personal(actor.into()),
                            actors: vec![actor.into()],
                            horizon: HistorySelection::Full,
                            speaking_turn_window: 2,
                            minimum_samples: 0,
                            allowed_hits: 0,
                            probability_step: 0.25,
                            eligibility: Eligibility::CurrentMember,
                        })
                        .collect(),
                },
            }],
        },
    }
}
fn label(actor: &str, present: bool) -> Label {
    Label {
        rule_id: "arbitrary-rule".into(),
        actor: actor.into(),
        present,
        evidence: if present {
            "台词".into()
        } else {
            String::new()
        },
    }
}
fn group(id: &str, probability_step: f64) -> Group {
    Group {
        id: GroupId::Named(id.into()),
        horizon: HistorySelection::Full,
        actors: vec!["红豆".into(), "香草".into()],
        speaking_turn_window: 2,
        minimum_samples: 0,
        allowed_hits: 0,
        probability_step,
        eligibility: Eligibility::CurrentMember,
    }
}
fn config_scope() -> StoryContext {
    serde_json::from_value(json!({"session":{"id":"s","player_character":"嘉祥","scene_id":null,"fork_origin":null,"last_turn_id":null,"context_revision":0},"current_time":"now","scene_context":"scene","transcript":[]})).unwrap()
}
#[test]
fn speech_counts_one_actor_turn_excludes_actions_player_and_silence() {
    let mut t = task();
    t.ruleset.aliases.insert("时雨".into(), "水无月时雨".into());
    t.ruleset.speakers.push("水无月时雨".into());
    let speech = policy::speech(
        &t.ruleset,
        "红豆：*挥手*台词一\n红豆：台词二\n香草：*点头*\n时雨：别名台词\n嘉祥：台词",
        "嘉祥",
    );
    assert_eq!(speech.len(), 2);
    assert_eq!(speech["红豆"], "台词一\n台词二");
    assert_eq!(speech["水无月时雨"], "别名台词");
}
#[test]
fn all_groups_skip_silence_and_take_recent_speaking_turns() {
    let mut t = task();
    let turns: Vec<_> = ["红豆：a", "香草：b", "红豆：c", "", ""]
        .iter()
        .map(|s| speech(&t.ruleset, s, "嘉祥"))
        .collect();
    let selected = history_selection(&t, &turns);
    assert!(selected.contains_key(&0));
    assert!(selected.contains_key(&2));
    assert!(!selected.contains_key(&3));
    t.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![group("pair", 0.25)],
    };
    assert_eq!(
        history_selection(&t, &turns)
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
}
#[test]
fn group_counts_one_hit_per_turn_and_overlaps_use_max_not_sum() {
    let mut t = task();
    t.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![group("one", 0.25), group("two", 0.4)],
    };
    let history = vec![vec![label("红豆", true), label("香草", true)]];
    let candidate = vec![label("红豆", true), label("香草", false)];
    let result = decide(&t, &history, &candidate, "boundary", "嘉祥");
    assert!((result.gates[0].probability - 0.4).abs() < f64::EPSILON);
    assert!(!result.gates[1].requires_revision);
    let again = decide(&t, &history, &candidate, "boundary", "嘉祥");
    assert_eq!(
        result.gates[0].roll.to_bits(),
        again.gates[0].roll.to_bits()
    );
}
#[test]
fn eligibility_and_minimum_samples_are_scope_local() {
    let mut t = task();
    let mut g = group("pair", 1.0);
    g.eligibility = Eligibility::HistoricalOccurrence;
    t.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![g.clone()],
    };
    let history = vec![vec![label("红豆", true), label("香草", false)]];
    let d = decide(&t, &history, &[label("香草", true)], "b", "嘉祥");
    assert!(d.gates[1].probability.abs() < f64::EPSILON);
    g.eligibility = Eligibility::CurrentMember;
    g.minimum_samples = 2;
    t.ruleset.rules[0].decision = DecisionConfig::Frequency { groups: vec![g] };
    assert!(
        decide(&t, &history, &[], "b", "嘉祥").gates[0]
            .probability
            .abs()
            < f64::EPSILON
    );
}
#[test]
fn always_needs_no_history_and_preserves_gate_without_current_hit() {
    let mut t = task();
    t.ruleset.rules[0].decision = DecisionConfig::Always;
    assert!(history_selection(&t, &[BTreeMap::new()]).is_empty());
    let d = decide(
        &t,
        &[],
        &[label("红豆", true), label("香草", false)],
        "b",
        "嘉祥",
    );
    assert!(d.gates[0].requires_revision);
    assert!(!d.gates[1].requires_revision);
    assert!(d.preservation.contains("香草"));
}
#[test]
fn recognition_requires_exact_coverage_and_verbatim_actor_evidence() {
    let t = task();
    let story = config_scope();
    let scope = TurnContext::new(&story, "input", "request", "attempt");
    let request = prepare_current(&t, &scope, "红豆：台词\n香草：你好", "").unwrap();
    let output = Recognition {
        rules: vec![RuleResult {
            rule_id: "arbitrary-rule".into(),
            results: vec![
                Detection {
                    actor: "红豆".into(),
                    turn: "current".into(),
                    present: true,
                    evidence: "台词".into(),
                },
                Detection {
                    actor: "香草".into(),
                    turn: "current".into(),
                    present: false,
                    evidence: String::new(),
                },
            ],
        }],
    };
    assert_eq!(request.labels(output.clone()).unwrap().len(), 2);
    let mut bad = output.clone();
    bad.rules[0].results[0].evidence = "你好".into();
    assert!(request.labels(bad).is_err());
    let mut bad = output.clone();
    bad.rules[0].results.pop();
    assert!(request.labels(bad).is_err());
    let mut bad = output.clone();
    bad.rules[0].results[0].turn = "old".into();
    assert!(request.labels(bad).is_err());
    let mut bad = output.clone();
    bad.rules.push(output.rules[0].clone());
    assert!(request.labels(bad).is_err());
    let mut bad = output;
    bad.rules[0].results[1].evidence = "你好".into();
    assert!(request.labels(bad).is_err());
}
#[test]
fn configuration_rejects_unknown_members_duplicate_rules_and_missing_modes() {
    let t = task();
    t.validate().unwrap();
    let mut v1 = t.clone();
    v1.ruleset.version = 1;
    assert!(v1.validate().is_err());
    let mut bad = t.clone();
    bad.ruleset.rules.push(bad.ruleset.rules[0].clone());
    assert!(bad.validate().is_err());
    let mut bad = t.clone();
    let mut g = group("pair", 0.25);
    g.actors.push("不存在".into());
    bad.ruleset.rules[0].decision = DecisionConfig::Frequency { groups: vec![g] };
    assert!(bad.validate().is_err());
    let mut alias_only_roster = t.clone();
    alias_only_roster
        .ruleset
        .aliases
        .insert("小豆".into(), "红豆".into());
    assert!(
        alias_only_roster
            .validate_actors(&["小豆".into(), "香草".into()])
            .is_err()
    );
    assert!(
        alias_only_roster
            .validate_actors(&["红豆".into(), "香草".into()])
            .is_ok()
    );
    assert!(
        serde_json::from_value::<Rule>(json!({
            "id":"rule", "enabled":true, "actors":["红豆"],
            "definition":"d", "repair":"r", "decision":{"mode":"frequency","groups":[]}
        }))
        .is_err()
    );
    let mut padded_speaker = t.clone();
    padded_speaker.ruleset.speakers.push(" 时雨 ".into());
    assert!(padded_speaker.validate().is_err());
    let mut padded_alias = t.clone();
    padded_alias
        .ruleset
        .aliases
        .insert(" 小豆 ".into(), "红豆".into());
    assert!(padded_alias.validate().is_err());
    let mut disabled = t;
    disabled.enabled = false;
    disabled.writer_model = "wrong".into();
    assert!(disabled.validate_writer("writer").is_err());
}
#[test]
fn cached_candidate_does_not_survive_revision() {
    let cache = CandidateCache {
        namespace: "n".into(),
        narrative: "original".into(),
        entry: CacheEntry {
            source: "s".into(),
            labels: vec![],
        },
    };
    assert!(cache.matches("original"));
    assert!(!cache.matches("revision"));
}

#[test]
fn load_expands_personal_without_colliding_with_named_groups() {
    let mut t = task();
    let raw = json!({
        "id":"arbitrary-rule", "enabled":true, "actors":["红豆", "香草"],
        "definition":"d", "repair":"r",
        "decision":{"mode":"frequency",
            "personal":{"mode":"enabled", "horizon":3,
                "speaking_turn_window":2, "minimum_samples":0, "allowed_hits":0, "probability_step":0.25},
            "groups":[{"id":"红豆", "actors":["红豆"], "horizon":3,
                "speaking_turn_window":2, "minimum_samples":0, "allowed_hits":0, "probability_step":0.25,
                "eligibility":"current_member"}]}
    });
    t.ruleset.rules[0] = serde_json::from_value(raw.clone()).unwrap();
    t.validate().unwrap();
    let DecisionConfig::Frequency { groups } = &t.ruleset.rules[0].decision else {
        panic!()
    };
    assert_eq!(groups.len(), 3);
    assert_ne!(groups[0].id, groups[1].id);
    let turns = ["红豆：旧", "香草：a", "红豆：b", ""].map(|s| speech(&t.ruleset, s, "嘉祥"));
    assert_eq!(
        history_selection(&t, &turns)
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    let history = vec![
        vec![label("红豆", true)],
        vec![label("香草", false)],
        vec![label("红豆", false)],
        vec![],
    ];
    assert!(
        decide(&t, &history, &[], "b", "嘉祥").gates[0]
            .probability
            .abs()
            < f64::EPSILON
    );
    let mut missing = raw.clone();
    missing["decision"]["groups"][0]
        .as_object_mut()
        .unwrap()
        .remove("horizon");
    assert!(serde_json::from_value::<Rule>(missing).is_err());
    let mut legacy_horizon = raw.clone();
    legacy_horizon["decision"]["groups"][0]["horizon"] = json!({"mode": "full"});
    assert!(serde_json::from_value::<Rule>(legacy_horizon).is_err());
    let mut invalid = raw;
    invalid["decision"]["groups"][0]["minimum_samples"] = json!(3);
    t.ruleset.rules[0] = serde_json::from_value(invalid).unwrap();
    assert!(t.validate().is_err());
}
#[test]
fn non_hits_age_out_group_hits_and_eligibility_uses_selected_turns() {
    let mut t = task();
    let mut g = group("pair", 0.5);
    g.eligibility = Eligibility::HistoricalOccurrence;
    t.ruleset.rules[0].decision = DecisionConfig::Frequency { groups: vec![g] };
    let mut history = vec![vec![label("红豆", true)], vec![], vec![label("香草", true)]];
    let d = decide(&t, &history, &[], "b", "嘉祥");
    assert!((d.gates[0].probability - 1.0).abs() < f64::EPSILON);
    history.push(vec![label("红豆", false), label("香草", false)]);
    let d = decide(&t, &history, &[], "b", "嘉祥");
    assert!(d.gates[0].probability.abs() < f64::EPSILON);
    assert!((d.gates[1].probability - 0.5).abs() < f64::EPSILON);
    history.push(vec![label("香草", false)]);
    assert!(
        decide(&t, &history, &[], "b", "嘉祥")
            .gates
            .iter()
            .all(|g| g.probability.abs() < f64::EPSILON)
    );
}
#[test]
fn runtime_player_character_is_excluded_from_expression_gates_and_preservation() {
    let mut t = task();
    t.ruleset.rules[0].decision = DecisionConfig::Always;
    let decision = decide(
        &t,
        &[],
        &[label("红豆", true), label("香草", false)],
        "b",
        "红豆",
    );
    assert_eq!(decision.gates.len(), 1);
    assert_eq!(decision.gates[0].actor, "香草");
    assert!(!decision.requires_revision());
    assert!(!decision.repair.contains("红豆"));
    assert!(!decision.preservation.contains("红豆"));
    assert!(decision.preservation.contains("香草"));
}
