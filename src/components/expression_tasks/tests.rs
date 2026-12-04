use super::config::*;
use super::policy::*;
use super::*;
use crate::components::context::StoryContext;

fn task() -> TaskConfig {
    TaskConfig::new(TaskConfigData {
        id: "arbitrary-task".into(),
        enabled: true,
        writer_model: "writer".into(),
        history: HistoryPolicy::Compact {
            compaction_limit: 55_000,
            retain_turns: 5,
        },
        instructions: "classify".into(),
        preservation_note: include_str!("../../../prompts/review/expression-preservation-note.md")
            .trim()
            .into(),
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
                            horizon: Horizon::Full,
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
    })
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
        horizon: Horizon::Full,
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
fn parse_task_metadata(input: &str) -> serde_json::Value {
    let rest = input
        .strip_prefix("## task\n")
        .expect("expression task input must start with ## task");
    let json_line = rest.lines().next().expect("compact JSON metadata line");
    serde_json::from_str(json_line).expect("valid task metadata JSON")
}

#[test]
fn historical_request_uses_the_sample_boundary_and_only_its_preceding_window() {
    let mut story = config_scope();
    story.transcript = (1..=4)
        .map(|n| {
            serde_json::from_value(json!({
        "turn": {"id":format!("t{n}"), "session_id":"s", "parent_turn_id":null,
            "request_id":format!("r{n}"), "turn_sequence":n, "user_input":format!("input{n}"),
            "end_time":format!("time{n}")},
        "narrative":format!("红豆：第{n}轮")
    })).unwrap()
        })
        .collect();
    story.session.last_turn_id = Some("t4".into());
    let checked = task().check().unwrap();
    let scope = TurnContext::new(&story, "next", "request", "attempt");
    let req = request(
        &checked,
        &scope,
        &story.transcript[2].narrative,
        "",
        BTreeMap::new(),
        RequestTarget::Historical {
            turn_id: "t3".into(),
            history_index: 2,
        },
    )
    .unwrap();
    let authority = req.context.authority.unwrap();
    assert_eq!(authority.parent_turn_id.as_deref(), Some("t3"));
    assert_eq!(authority.committed_turn_ids, ["t1", "t2", "t3"]);
    assert_eq!(
        req.context.kind,
        ContextKind::Snapshot {
            isolation: SnapshotIsolation::Strict
        }
    );
    assert_eq!(req.context.prefix_scope, PrefixScope::Private);
    assert_eq!(
        req.context.compaction,
        nekos_inference::CompactionPolicy::Compact {
            limit_tokens: 55_000,
            retain_turns: 5,
        }
    );
    assert_eq!(req.context.required_from_entry_id.as_deref(), Some("t2"));
    assert_eq!(req.context.fixed.len(), 1);
    let fixed_text = req.context.fixed[0].parts[0]["text"].as_str().unwrap();
    assert_eq!(fixed_text, "## history\n");
    assert!(!fixed_text.contains("scene"));
    assert_eq!(
        req.context
            .history
            .iter()
            .map(|entry| entry.id.as_str())
            .collect::<Vec<_>>(),
        ["t1", "t2"]
    );
    let entry2_text = req.context.history[1].messages[0].parts[0]["text"]
        .as_str()
        .unwrap();
    assert!(entry2_text.contains("Turn 2 | 时间：time2"));
    assert!(entry2_text.contains("input2"));
    assert!(entry2_text.contains("红豆：第2轮"));
    let raw = req.context.input.text();
    let meta = parse_task_metadata(&raw);
    assert!(meta.get("target").is_none());
    assert!(meta.get("player").is_none());
    assert!(meta.get("scene").is_none());
    assert!(meta.get("world").is_none());
    assert!(meta.get("rules").is_none());
    assert_eq!(meta["time"], "time3");
    assert!(meta["speech"].as_object().unwrap().is_empty());
    assert!(!raw.contains("## scene"));
    assert!(!raw.contains("## history"));
    assert!(!raw.contains("红豆：第2轮"));
    let (_, current_section) = raw.split_once("\n\n## current\n\n").unwrap();
    assert!(!raw.contains("\"turn_id\""));
    assert_eq!(current_section, "[input]\ninput3\n\n[candidate]\n红豆：第3轮");
    assert!(req.instructions.contains("## 启用的分类规则定义"));
    assert!(req.instructions.contains("\"id\":\"arbitrary-rule\""));

    let mut only_azuki = BTreeMap::new();
    only_azuki.insert("arbitrary-rule".into(), BTreeSet::from(["红豆".into()]));
    let filtered = request(
        &checked,
        &scope,
        "红豆：\"台词一\"\n香草：台词二",
        "",
        only_azuki,
        RequestTarget::Candidate,
    )
    .unwrap();
    let filtered_raw = filtered.context.input.text();
    let filtered_meta = parse_task_metadata(&filtered_raw);
    assert!(filtered_meta.get("rules").is_none());
    assert_eq!(filtered.instructions, req.instructions);
    assert_eq!(filtered_meta["speech"]["红豆"], "\"台词一\"");
    assert!(filtered_meta["speech"].get("香草").is_none());
    assert!(filtered_raw.contains("[candidate]\n红豆：\"台词一\"\n香草：台词二"));
    assert!(!filtered_raw.contains("红豆：\\\"台词一\\\"\\n香草：台词二"));
    assert_eq!(
        filtered.context.required_from_entry_id.as_deref(),
        Some("t4")
    );
    assert_eq!(filtered.context.history.len(), 4);
}

#[test]
fn markdown_sections_handle_scene_world_and_omitted_candidate() {
    let mut t = task();
    t.context.scene = true;
    t.context.world = WorldMode::Review;
    t.context.include_target_narrative = false;
    let checked = t.check().unwrap();
    let mut story = config_scope();
    story.scene_context = "第一行场景\n\"引号\"第二行".into();
    let scope = TurnContext::new(&story, "玩家输入\n续行", "request", "attempt");
    let req = prepare_current(&checked, &scope, "红豆：你好", "{\"ok\":true}").unwrap();
    let fixed_text = req.context.fixed[0].parts[0]["text"].as_str().unwrap();
    assert_eq!(fixed_text, "## scene\n\n第一行场景\n\"引号\"第二行\n\n## history\n");
    assert!(req.context.history.is_empty());
    assert_eq!(req.context.required_from_entry_id, None);
    let raw = req.context.input.text();
    let meta = parse_task_metadata(&raw);
    assert_eq!(meta["world"], "{\"ok\":true}");
    assert_eq!(meta["classify"], json!({"arbitrary-rule": ["红豆"]}));
    assert_eq!(meta["speech"], json!({"红豆": "你好"}));
    assert!(!raw.contains("## scene"));
    assert!(!raw.contains("## history"));
    assert!(raw.contains("\n\n## current\n\n[input]\n玩家输入\n续行"));
    assert!(!raw.contains("[candidate]"));
}

#[test]
fn source_fingerprint_is_invariant_to_earlier_turns_and_history_compaction_policy() {
    let make_story = |earlier_text: Option<&str>| {
        let mut story = config_scope();
        story.scene_context = "secret-scene-should-not-leak".into();
        let mut turns = Vec::new();
        if let Some(text) = earlier_text {
            turns.push(
                serde_json::from_value(json!({
                    "turn": {"id":"t1", "session_id":"s", "parent_turn_id":null,
                        "request_id":"r1", "turn_sequence":1, "user_input":"old-input",
                        "end_time":"time1"},
                    "narrative": text
                }))
                .unwrap(),
            );
        }
        turns.push(
            serde_json::from_value(json!({
                "turn": {"id":"t2", "session_id":"s", "parent_turn_id":null,
                    "request_id":"r2", "turn_sequence":2, "user_input":"recent-input",
                    "end_time":"time2"},
                "narrative": "红豆：最近一轮"
            }))
            .unwrap(),
        );
        story.transcript = turns;
        story.session.last_turn_id = Some("t2".into());
        story
    };

    let mut t1 = task();
    t1.context.recent_turns = 1;
    t1.history = HistoryPolicy::Compact {
        compaction_limit: 55_000,
        retain_turns: 5,
    };
    let checked_compact = t1.clone().check().unwrap();
    t1.history = HistoryPolicy::Full;
    let checked_full = t1.check().unwrap();

    let story_without_earlier = make_story(None);
    let story_with_earlier_a = make_story(Some("红豆：更早内容A"));
    let story_with_earlier_b = make_story(Some("红豆：更早内容B"));

    let req_without = prepare_current(
        &checked_compact,
        &TurnContext::new(&story_without_earlier, "当前输入", "req", "att"),
        "红豆：候选台词",
        "",
    )
    .unwrap();
    let req_a = prepare_current(
        &checked_compact,
        &TurnContext::new(&story_with_earlier_a, "当前输入", "req", "att"),
        "红豆：候选台词",
        "",
    )
    .unwrap();
    let req_b = prepare_current(
        &checked_full,
        &TurnContext::new(&story_with_earlier_b, "当前输入", "req", "att"),
        "红豆：候选台词",
        "",
    )
    .unwrap();

    assert_eq!(req_without.source, req_a.source);
    assert_eq!(req_a.source, req_b.source);
    assert_eq!(req_a.context.history.len(), 2);
    assert_eq!(req_a.context.required_from_entry_id.as_deref(), Some("t2"));
    assert!(
        !req_a.context.fixed[0].parts[0]["text"]
            .as_str()
            .unwrap()
            .contains("secret-scene-should-not-leak")
    );
    assert!(!req_a.context.input.text().contains("secret-scene-should-not-leak"));

    // Changing a turn INSIDE recent_turns must still change SourceFingerprint.
    let mut story_recent_changed = story_with_earlier_a;
    story_recent_changed.transcript[1].narrative = "红豆：最近一轮已改".into();
    let req_changed = prepare_current(
        &checked_compact,
        &TurnContext::new(&story_recent_changed, "当前输入", "req", "att"),
        "红豆：候选台词",
        "",
    )
    .unwrap();
    assert_ne!(req_a.source, req_changed.source);
}

#[test]
fn expression_task_history_validation_and_zero_recent_turns_isolation() {
    let mut too_small = task();
    too_small.context.recent_turns = 5;
    too_small.history = HistoryPolicy::Compact {
        compaction_limit: 55_000,
        retain_turns: 4,
    };
    let err = too_small.check().unwrap_err().to_string();
    assert!(err.contains("expression_tasks.context.recent_turns"), "{err}");

    let mut invalid_limit = task();
    invalid_limit.history = HistoryPolicy::Compact {
        compaction_limit: 512,
        retain_turns: 5,
    };
    assert!(invalid_limit.check().is_err());

    let mut zero_recent = task();
    zero_recent.context.recent_turns = 0;
    zero_recent.history = HistoryPolicy::Compact {
        compaction_limit: 55_000,
        retain_turns: 1,
    };
    let checked = zero_recent.check().unwrap();
    let mut story = config_scope();
    story.transcript.push(
        serde_json::from_value(json!({
            "turn": {"id":"t1", "session_id":"s", "parent_turn_id":null,
                "request_id":"r1", "turn_sequence":1, "user_input":"u1", "end_time":"time1"},
            "narrative": "红豆：第一轮"
        }))
        .unwrap(),
    );
    let req = prepare_current(
        &checked,
        &TurnContext::new(&story, "input", "req", "att"),
        "红豆：第二轮",
        "",
    )
    .unwrap();
    assert!(req.context.fixed.is_empty());
    assert!(req.context.history.is_empty());
    assert_eq!(req.context.required_from_entry_id, None);
}

#[test]
fn static_rules_in_instructions_exclude_disabled_rules_and_runtime_player() {
    let mut t = task();
    t.ruleset.aliases.insert("时雨".into(), "水无月时雨".into());
    t.ruleset.speakers.push("水无月时雨".into());
    t.ruleset.rules[0].actors.push("水无月时雨".into());
    t.ruleset.rules[0].definition = "对 {{PLAYER_CHARACTER}} 的定义".into();
    t.ruleset.rules.push(Rule {
        id: "disabled-rule".into(),
        enabled: false,
        actors: vec!["香草".into()],
        definition: "不应出现".into(),
        repair: "repair".into(),
        decision: DecisionConfig::Always,
    });
    t.ruleset.rules.push(Rule {
        id: "player-only-rule".into(),
        enabled: true,
        actors: vec!["水无月时雨".into()],
        definition: "仅玩家规则".into(),
        repair: "repair".into(),
        decision: DecisionConfig::Always,
    });
    let checked = t.check().unwrap();
    let mut story = config_scope();
    story.session.player_character = "时雨".into();
    let scope = TurnContext::new(&story, "input", "request", "attempt");
    let req = prepare_current(&checked, &scope, "香草：你好", "").unwrap();
    let (_, rules_json) = req
        .instructions
        .split_once("## 启用的分类规则定义\n\n")
        .unwrap();
    let rules: serde_json::Value = serde_json::from_str(rules_json).unwrap();
    assert_eq!(
        rules,
        json!([{
            "id": "arbitrary-rule",
            "actors": ["红豆", "香草"],
            "definition": "对 时雨 的定义"
        }])
    );
    let raw = req.context.input.text();
    let meta = parse_task_metadata(&raw);
    assert!(meta.get("rules").is_none());
    assert_eq!(meta["classify"], json!({"arbitrary-rule": ["香草"]}));
    assert!(!raw.contains("## history"));
    assert!(req.context.history.is_empty());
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
    let checked = t.clone().check().unwrap();
    let selected = history_selection(&checked, &turns);
    assert!(selected.contains_key(&0));
    assert!(selected.contains_key(&2));
    assert!(!selected.contains_key(&3));
    t.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![group("pair", 0.25)],
    };
    let checked = t.check().unwrap();
    assert_eq!(
        history_selection(&checked, &turns)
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
    let checked = t.check().unwrap();
    let history = vec![vec![label("红豆", true), label("香草", true)]];
    let candidate = vec![label("红豆", true), label("香草", false)];
    let result = decide(&checked, &history, &candidate, "boundary", "嘉祥");
    assert!((result.gates[0].probability - 0.4).abs() < f64::EPSILON);
    assert!(!result.gates[1].requires_revision);
    let again = decide(&checked, &history, &candidate, "boundary", "嘉祥");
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
    let d = decide(
        &t.clone().check().unwrap(),
        &history,
        &[label("香草", true)],
        "b",
        "嘉祥",
    );
    assert!(d.gates[1].probability.abs() < f64::EPSILON);
    g.eligibility = Eligibility::CurrentMember;
    g.minimum_samples = 2;
    t.ruleset.rules[0].decision = DecisionConfig::Frequency { groups: vec![g] };
    assert!(
        decide(&t.check().unwrap(), &history, &[], "b", "嘉祥").gates[0]
            .probability
            .abs()
            < f64::EPSILON
    );
}
#[test]
fn always_needs_no_history_and_preserves_gate_without_current_hit() {
    let mut t = task();
    t.ruleset.rules[0].decision = DecisionConfig::Always;
    let checked = t.check().unwrap();
    assert!(history_selection(&checked, &[BTreeMap::new()]).is_empty());
    let d = decide(
        &checked,
        &[],
        &[label("红豆", true), label("香草", false)],
        "b",
        "嘉祥",
    );
    assert!(d.gates[0].requires_revision);
    assert!(!d.gates[1].requires_revision);
    assert!(
        d.preservation
            .contains("[arbitrary-task / arbitrary-rule] 香草（返修其他问题时不新增以下表达）：definition")
    );
}
#[test]
fn recognition_requires_exact_coverage_and_verbatim_actor_evidence() {
    let t = task().check().unwrap();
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
    t.clone().check().unwrap();
    let mut v1 = t.clone();
    v1.ruleset.version = 1;
    assert!(v1.check().is_err());
    let mut bad = t.clone();
    let duplicate = bad.ruleset.rules[0].clone();
    bad.ruleset.rules.push(duplicate);
    assert!(bad.check().is_err());
    let mut bad = t.clone();
    let mut g = group("pair", 0.25);
    g.actors.push("不存在".into());
    bad.ruleset.rules[0].decision = DecisionConfig::Frequency { groups: vec![g] };
    assert!(bad.check().is_err());
    assert!(
        serde_json::from_value::<Rule>(json!({
            "id":"rule", "enabled":true, "actors":["红豆"],
            "definition":"d", "repair":"r", "decision":{"mode":"frequency","groups":[]}
        }))
        .is_err()
    );
    let mut padded_speaker = t.clone();
    padded_speaker.ruleset.speakers.push(" 时雨 ".into());
    assert!(padded_speaker.check().is_err());
    let mut blank_preservation = t.clone();
    blank_preservation.preservation_note = "   ".into();
    assert!(blank_preservation.check().is_err());
    let mut disabled_blank_preservation = t.clone();
    disabled_blank_preservation.enabled = false;
    disabled_blank_preservation.preservation_note = String::new();
    disabled_blank_preservation.check().unwrap();
    let mut padded_alias = t;
    padded_alias
        .ruleset
        .aliases
        .insert(" 小豆 ".into(), "红豆".into());
    assert!(padded_alias.check().is_err());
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
    let checked = t.clone().check().unwrap();
    let DecisionConfig::Frequency { groups } = &checked.ruleset.rules[0].decision else {
        panic!()
    };
    assert_eq!(groups.len(), 3);
    assert_ne!(groups[0].id, groups[1].id);
    let turns = ["红豆：旧", "香草：a", "红豆：b", ""].map(|s| speech(&checked.ruleset, s, "嘉祥"));
    assert_eq!(
        history_selection(&checked, &turns)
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
        decide(&checked, &history, &[], "b", "嘉祥").gates[0]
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
    assert!(t.check().is_err());
}
#[test]
fn non_hits_age_out_group_hits_and_eligibility_uses_selected_turns() {
    let mut t = task();
    let mut g = group("pair", 0.5);
    g.eligibility = Eligibility::HistoricalOccurrence;
    t.ruleset.rules[0].decision = DecisionConfig::Frequency { groups: vec![g] };
    let checked = t.check().unwrap();
    let mut history = vec![vec![label("红豆", true)], vec![], vec![label("香草", true)]];
    let d = decide(&checked, &history, &[], "b", "嘉祥");
    assert!((d.gates[0].probability - 1.0).abs() < f64::EPSILON);
    history.push(vec![label("红豆", false), label("香草", false)]);
    let d = decide(&checked, &history, &[], "b", "嘉祥");
    assert!(d.gates[0].probability.abs() < f64::EPSILON);
    assert!((d.gates[1].probability - 0.5).abs() < f64::EPSILON);
    history.push(vec![label("香草", false)]);
    assert!(
        decide(&checked, &history, &[], "b", "嘉祥")
            .gates
            .iter()
            .all(|g| g.probability.abs() < f64::EPSILON)
    );
}
#[test]
fn runtime_player_character_is_excluded_from_expression_gates_and_preservation() {
    let mut t = task();
    t.ruleset.rules[0].decision = DecisionConfig::Always;
    let checked = t.check().unwrap();
    let decision = decide(
        &checked,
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
