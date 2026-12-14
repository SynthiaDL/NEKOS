use super::config::*;
use super::policy::*;
use super::*;
use crate::components::context::StoryContext;
use serde_json::json;

fn request(
    task: &TaskConfig<TaskChecked>,
    scope: &TurnContext<'_>,
    narrative: &str,
    world: &str,
    expected: BTreeMap<String, BTreeSet<String>>,
    target: RequestTarget,
) -> Result<Request> {
    let speech = policy::speech(
        &task.ruleset,
        narrative,
        &scope.context.session.player_character,
    );
    let source = compute_source_fingerprint(task, scope, narrative, world, &speech, &target);
    build_request(
        task,
        scope,
        RequestInputs {
            narrative,
            world,
            speech,
            expected,
            target,
            source,
            instructions: None,
        },
    )
}

fn task() -> TaskConfig {
    TaskConfig::new(TaskConfigData {
        id: "arbitrary-task".into(),
        enabled: true,
        writer_model: "writer".into(),
        history: HistoryPolicy::compact(55_000, 5).unwrap(),
        instructions: "classify".into(),
        preservation_note: "PRESERVE_EXPRESSION".into(),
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
                            horizon: Horizon::full(),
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
    Label::checked(
        "arbitrary-rule".into(),
        actor.into(),
        present,
        if present {
            "台词".into()
        } else {
            String::new()
        },
    )
    .unwrap()
}
fn group(id: &str, probability_step: f64) -> Group {
    Group {
        id: GroupId::Named(id.into()),
        horizon: Horizon::full(),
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
        nekos_inference::CompactionPolicy::compact(55_000, 5).unwrap()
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
    t1.history = HistoryPolicy::compact(55_000, 5).unwrap();
    let checked_compact = t1.clone().check().unwrap();
    t1.history = HistoryPolicy::full();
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
    too_small.history = HistoryPolicy::compact(55_000, 4).unwrap();
    let err = too_small.check().unwrap_err().to_string();
    assert!(err.contains("expression_tasks.context.recent_turns"), "{err}");

    assert!(HistoryPolicy::compact(512, 5).is_err());

    let mut zero_recent = task();
    zero_recent.context.recent_turns = 0;
    zero_recent.history = HistoryPolicy::compact(55_000, 1).unwrap();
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
            .contains("[arbitrary-task / arbitrary-rule] 香草（PRESERVE_EXPRESSION）：definition")
    );
}
#[test]
fn recognition_requires_exact_coverage_and_verbatim_actor_evidence() {
    let t = task().check().unwrap();
    let story = config_scope();
    let scope = TurnContext::new(&story, "input", "request", "attempt");
    let make_req = || prepare_current(&t, &scope, "红豆：台词\n香草：你好", "").unwrap();
    let output = json!({
        "rules": [{
            "rule_id": "arbitrary-rule",
            "results": [
                {"actor": "红豆", "turn": "current", "present": true, "evidence": "台词"},
                {"actor": "香草", "turn": "current", "present": false, "evidence": ""}
            ]
        }]
    });
    assert_eq!(
        make_req()
            .decode_and_accept(output.clone())
            .unwrap()
            .labels()
            .len(),
        2
    );
    let mut bad = output.clone();
    bad["rules"][0]["results"][0]["evidence"] = json!("你好");
    assert!(make_req().decode_and_accept(bad).is_err());
    let mut bad = output.clone();
    bad["rules"][0]["results"].as_array_mut().unwrap().pop();
    assert!(make_req().decode_and_accept(bad).is_err());
    let mut bad = output.clone();
    bad["rules"][0]["results"][0]["turn"] = json!("old");
    assert!(make_req().decode_and_accept(bad).is_err());
    let mut bad = output.clone();
    let dup = bad["rules"][0].clone();
    bad["rules"].as_array_mut().unwrap().push(dup);
    assert!(make_req().decode_and_accept(bad).is_err());
    let mut bad = output.clone();
    bad["rules"][0]["results"][1]["evidence"] = json!("你好");
    assert!(make_req().decode_and_accept(bad).is_err());
    let mut extra_field = output;
    extra_field["unexpected"] = json!(true);
    assert!(make_req().decode_and_accept(extra_field).is_err());
}

#[test]
fn horizon_enforces_valid_bounds_at_construction_and_deserialization() {
    assert_eq!(Horizon::full().turns(), None);
    assert_eq!(Horizon::recent(1).unwrap().turns(), Some(1));
    assert_eq!(Horizon::recent(1000).unwrap().turns(), Some(1000));
    assert!(Horizon::recent(0).is_err());
    assert!(Horizon::recent(1001).is_err());
    assert_eq!(
        serde_json::from_value::<Horizon>(json!("full")).unwrap(),
        Horizon::full()
    );
    assert_eq!(
        serde_json::from_value::<Horizon>(json!(12)).unwrap(),
        Horizon::recent(12).unwrap()
    );
    for invalid in [
        json!(0),
        json!(1001),
        json!(-1),
        json!("recent"),
        json!({"mode": "full"}),
    ] {
        assert!(
            serde_json::from_value::<Horizon>(invalid.clone()).is_err(),
            "{invalid}"
        );
    }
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
        entry: CacheEntry::new("s".into(), vec![]).check().unwrap(),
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

#[test]
fn lazy_tail_selection_bounds_speech_parsing_and_matches_full_selection() {
    // 1. Bounded Horizon::Recent never inspects turns older than its lookback cutoff, even under silence.
    let mut recent_task = task();
    recent_task.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![Group {
            id: GroupId::Named("pair".into()),
            actors: vec!["红豆".into(), "香草".into()],
            horizon: Horizon::recent(3).unwrap(),
            speaking_turn_window: 2,
            minimum_samples: 0,
            allowed_hits: 0,
            probability_step: 0.25,
            eligibility: Eligibility::CurrentMember,
        }],
    };
    let recent_checked = recent_task.check().unwrap();
    let mut silent_tail = vec!["红豆：旧台词"; 20];
    silent_tail[17] = "";
    silent_tail[18] = "";
    silent_tail[19] = "";
    let full_speeches: Vec<_> = silent_tail
        .iter()
        .map(|text| speech(&recent_checked.ruleset, text, "嘉祥"))
        .collect();
    let mut visited = Vec::new();
    let (lazy_sel, lazy_speeches) = select_history_lazy(&recent_checked, silent_tail.len(), |i| {
        visited.push(i);
        speech(&recent_checked.ruleset, silent_tail[i], "嘉祥")
    });
    assert_eq!(visited, vec![19, 18, 17]);
    assert!(lazy_sel.is_empty());
    assert!(lazy_speeches.is_empty());
    assert_eq!(lazy_sel, history_selection(&recent_checked, &full_speeches));

    // 2. Horizon::Full also stops early as soon as every group fills speaking_turn_window.
    let mut full_task = task();
    full_task.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![group("pair", 0.25)],
    };
    let full_checked = full_task.check().unwrap();
    let all_speaking = vec!["红豆：台词"; 20];
    let mut visited_full = Vec::new();
    let (sel_full, speeches_full) = select_history_lazy(&full_checked, all_speaking.len(), |i| {
        visited_full.push(i);
        speech(&full_checked.ruleset, all_speaking[i], "嘉祥")
    });
    assert_eq!(visited_full, vec![19, 18]);
    assert_eq!(sel_full.keys().copied().collect::<Vec<_>>(), vec![18, 19]);
    assert_eq!(
        speeches_full.keys().copied().collect::<Vec<_>>(),
        vec![18, 19]
    );

    // 3. Mixed Horizon::Recent + Horizon::Full + multi-group overlap + silence matches history_selection.
    let mut mixed_task = task();
    mixed_task.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![
            Group {
                id: GroupId::Named("recent_azuki".into()),
                actors: vec!["红豆".into()],
                horizon: Horizon::recent(4).unwrap(),
                speaking_turn_window: 2,
                minimum_samples: 0,
                allowed_hits: 0,
                probability_step: 0.25,
                eligibility: Eligibility::CurrentMember,
            },
            Group {
                id: GroupId::Named("full_vanilla".into()),
                actors: vec!["香草".into()],
                horizon: Horizon::full(),
                speaking_turn_window: 2,
                minimum_samples: 0,
                allowed_hits: 0,
                probability_step: 0.25,
                eligibility: Eligibility::CurrentMember,
            },
            Group {
                id: GroupId::Named("pair_overlap".into()),
                actors: vec!["红豆".into(), "香草".into()],
                horizon: Horizon::recent(5).unwrap(),
                speaking_turn_window: 3,
                minimum_samples: 0,
                allowed_hits: 0,
                probability_step: 0.25,
                eligibility: Eligibility::CurrentMember,
            },
        ],
    };
    let mixed_checked = mixed_task.check().unwrap();
    let mixed_turns = [
        "香草：很早1",
        "红豆：很早2",
        "香草：早3",
        "",
        "红豆：中4",
        "",
        "红豆：近6\n香草：近6",
        "",
        "红豆：近8",
        "",
    ];
    let full_mixed: Vec<_> = mixed_turns
        .iter()
        .map(|s| speech(&mixed_checked.ruleset, s, "嘉祥"))
        .collect();
    let mut visited_mixed = Vec::new();
    let (lazy_mixed, lazy_mixed_speeches) =
        select_history_lazy(&mixed_checked, mixed_turns.len(), |i| {
            visited_mixed.push(i);
            speech(&mixed_checked.ruleset, mixed_turns[i], "嘉祥")
        });
    assert_eq!(lazy_mixed, history_selection(&mixed_checked, &full_mixed));
    // Stopped at index 2 once full_vanilla got its 2nd turn (indices 6 and 2) and recent groups finished.
    assert_eq!(visited_mixed, vec![9, 8, 7, 6, 5, 4, 3, 2]);
    for &idx in lazy_mixed.keys() {
        assert_eq!(lazy_mixed_speeches[&idx], full_mixed[idx]);
    }
}

#[derive(Clone)]
struct StubClient {
    backend: &'static str,
    model: &'static str,
    identity: Option<&'static str>,
}

impl nekos_inference::types::StructuredClient for StubClient {
    fn cache_identity(&self) -> Option<String> {
        self.identity.map(str::to_owned)
    }
    fn model_name(&self) -> &str {
        self.model
    }
    fn backend_name(&self) -> &'static str {
        self.backend
    }
    fn complete(
        &self,
        _: nekos_inference::types::StructuredRequest,
    ) -> nekos_inference::types::CacheFuture<'_, ModelOutput<serde_json::Value>> {
        unreachable!("stub client is not invoked in unit tests")
    }
}

#[test]
fn task_namespace_precomputes_task_fingerprint_and_invalidates_exact_fields() {
    let base_client = StubClient {
        backend: "openai",
        model: "m1",
        identity: Some("id-1"),
    };
    let checked = task().check().unwrap();
    let base_ns = task_namespace(&checked, &base_client);
    assert_eq!(base_ns, task_namespace(&checked, &base_client));

    // Invariant fields: compaction history policy, repair text, and decision thresholds.
    let mut same_cfg = checked.clone().into_unchecked();
    same_cfg.history = HistoryPolicy::full();
    same_cfg.ruleset.rules[0].repair = "different repair".into();
    same_cfg.ruleset.rules[0].decision = DecisionConfig::Always;
    let same_checked = same_cfg.check().unwrap();
    assert_eq!(base_ns, task_namespace(&same_checked, &base_client));

    // Task-side mutations must update the precomputed fingerprint when re-checked.
    let mut edited_instructions = checked.clone().into_unchecked();
    edited_instructions.instructions = "different instructions".into();
    assert_ne!(
        base_ns,
        task_namespace(&edited_instructions.check().unwrap(), &base_client)
    );

    let mut edited_context = checked.clone().into_unchecked();
    edited_context.context.scene = true;
    assert_ne!(
        base_ns,
        task_namespace(&edited_context.check().unwrap(), &base_client)
    );

    let mut edited_rule = checked.clone().into_unchecked();
    edited_rule.ruleset.rules[0].definition = "changed definition".into();
    assert_ne!(
        base_ns,
        task_namespace(&edited_rule.check().unwrap(), &base_client)
    );

    // Client-side mutations must also isolate namespace.
    assert_ne!(
        base_ns,
        task_namespace(
            &checked,
            &StubClient {
                identity: Some("id-2"),
                ..base_client
            }
        )
    );
    assert_ne!(
        base_ns,
        task_namespace(
            &checked,
            &StubClient {
                model: "m2",
                ..base_client
            }
        )
    );
    assert_ne!(
        base_ns,
        task_namespace(
            &checked,
            &StubClient {
                backend: "gemini",
                ..base_client
            }
        )
    );
}

#[tokio::test]
async fn prepared_new_batches_cache_hits_and_historical_review_worlds() {
    use crate::components::context::TranscriptTurn;
    use crate::components::planning::{
        persistence::planning_document,
        state::StoredPlanningState,
    };
    use nekos_contracts::persistence::{
        ArchivedTurn, AttemptKind, CheckedGenerationAttempt, CommitBatch,
    };

    let storage = Storage::open_in_memory().await.unwrap();
    let state_at = |time: &str| {
        let mut s = StoredPlanningState::initial().into_state();
        s.through_time = Some(time.into());
        StoredPlanningState::new(s).check().unwrap()
    };
    let s_init = state_at("2026-09-03T12:00:00+09:00");
    let s_t2 = state_at("2026-09-03T12:02:00+09:00");
    let s_t4 = state_at("2026-09-03T12:04:00+09:00");

    let session = storage
        .create_session_with_documents(
            "2026-09-03T12:00:00+09:00",
            "嘉祥",
            vec![planning_document(&s_init).unwrap()],
        )
        .await
        .unwrap();

    let narratives = [
        "红豆：远古一轮",
        "",
        "红豆：第三轮台词",
        "红豆：第四轮台词",
        "",
    ];
    let mut transcript = Vec::new();
    for (idx, narrative) in narratives.iter().enumerate() {
        let seq = u64::try_from(idx + 1).unwrap();
        let turn_id = format!("t{seq}");
        let end_time = format!("2026-09-03T12:{seq:02}:00+09:00");
        let expected = storage.boundary(&session.id).await.unwrap();
        let attempt_id = format!("att-{turn_id}");
        let request_id = format!("req-{turn_id}");
        storage
            .start_attempt(CheckedGenerationAttempt::running(
                attempt_id.clone(),
                session.id.clone(),
                request_id.clone(),
                expected.head.clone(),
                AttemptKind::Turn,
            ))
            .await
            .unwrap();
        let docs = match seq {
            2 => vec![planning_document(&s_t2).unwrap()],
            4 => vec![planning_document(&s_t4).unwrap()],
            _ => vec![],
        };
        let receipt = storage
            .commit_batch(CommitBatch {
                expected,
                turn_id,
                request_id,
                turn_sequence: seq,
                user_input: format!("u{seq}"),
                end_time,
                usage: vec![],
                attempt_id,
                documents: docs,
            })
            .await
            .unwrap();
        transcript.push(TranscriptTurn {
            turn: ArchivedTurn {
                id: receipt.turn.id,
                session_id: receipt.turn.session_id,
                parent_turn_id: receipt.turn.parent_turn_id,
                request_id: receipt.turn.request_id,
                turn_sequence: receipt.turn.turn_sequence,
                user_input: receipt.turn.user_input,
                end_time: receipt.turn.end_time,
            },
            narrative: (*narrative).to_owned(),
        });
    }

    let latest_session = storage.get_session(&session.id).await.unwrap();
    let story = StoryContext {
        session: latest_session,
        scene_context: "scene".into(),
        current_time: "2026-09-03T12:06:00+09:00".into(),
        transcript,
    };
    let scope = TurnContext::new(&story, "u6", "req-6", "att-6");

    let mut cfg = task();
    cfg.context.world = WorldMode::Review;
    cfg.ruleset.rules[0].decision = DecisionConfig::Frequency {
        groups: vec![Group {
            id: GroupId::Personal("红豆".into()),
            actors: vec!["红豆".into()],
            horizon: Horizon::recent(4).unwrap(),
            speaking_turn_window: 2,
            minimum_samples: 0,
            allowed_hits: 0,
            probability_step: 0.5,
            eligibility: Eligibility::CurrentMember,
        }],
    };
    let checked = cfg.check().unwrap();
    let client = StubClient {
        backend: "fixture",
        model: "m1",
        identity: Some("stub-v1"),
    };
    let current_world = serde_json::to_string(&s_t4.review_view(6, &[])).unwrap();

    // Cold run: t3 (inherits s_t2) and t4 (writes s_t4) miss cache; t1 is outside Horizon::recent(4).
    let mut cold = Prepared::new(
        &checked,
        &client,
        &storage,
        &scope,
        "红豆：当前候选",
        &current_world,
    )
    .await
    .unwrap();
    let cold_requests = cold.take_requests();
    let cold_targets: Vec<_> = cold_requests.iter().map(|r| r.target.clone()).collect();
    assert_eq!(
        cold_targets,
        vec![
            RequestTarget::Historical {
                turn_id: "t3".into(),
                history_index: 2,
            },
            RequestTarget::Historical {
                turn_id: "t4".into(),
                history_index: 3,
            },
            RequestTarget::Candidate,
        ]
    );
    let t3_meta = parse_task_metadata(&cold_requests[0].context.input.text());
    let t4_meta = parse_task_metadata(&cold_requests[1].context.input.text());
    assert_eq!(
        t3_meta["world"].as_str().unwrap(),
        serde_json::to_string(&s_t2.review_view(3, &[])).unwrap()
    );
    assert_eq!(
        t4_meta["world"].as_str().unwrap(),
        serde_json::to_string(&s_t4.review_view(4, &[])).unwrap()
    );

    let accept_response = |req: Request, present: bool, evidence: &str| {
        req.decode_and_accept(json!({
            "rules": [{
                "rule_id": "arbitrary-rule",
                "results": [{
                    "actor": "红豆",
                    "turn": "current",
                    "present": present,
                    "evidence": evidence
                }]
            }]
        }))
        .unwrap()
    };
    let mut cold_iter = cold_requests.into_iter();
    let r_t3 = accept_response(cold_iter.next().unwrap(), true, "第三轮台词");
    let r_t4 = accept_response(cold_iter.next().unwrap(), false, "");
    let r_cand = accept_response(cold_iter.next().unwrap(), true, "当前候选");
    cold.accept(&storage, r_t3).await.unwrap();
    cold.accept(&storage, r_t4).await.unwrap();
    cold.accept(&storage, r_cand).await.unwrap();
    let (cold_decision, _) = cold.finish(&checked, "boundary-6", "嘉祥");

    // Warm run: both historical turns hit the batched SQLite cache; only Candidate is requested.
    let mut warm = Prepared::new(
        &checked,
        &client,
        &storage,
        &scope,
        "红豆：当前候选",
        &current_world,
    )
    .await
    .unwrap();
    let warm_requests = warm.take_requests();
    assert_eq!(warm_requests.len(), 1);
    assert_eq!(warm_requests[0].target, RequestTarget::Candidate);
    let warm_cand = accept_response(warm_requests.into_iter().next().unwrap(), true, "当前候选");
    warm.accept(&storage, warm_cand).await.unwrap();
    let (warm_decision, _) = warm.finish(&checked, "boundary-6", "嘉祥");
    assert_eq!(warm_decision.gates.len(), cold_decision.gates.len());
    assert!(
        (warm_decision.gates[0].probability - cold_decision.gates[0].probability).abs()
            < f64::EPSILON
    );
    assert_eq!(
        warm_decision.gates[0].disallowed,
        cold_decision.gates[0].disallowed
    );

    // Stale source fingerprint on t3 invalidates only t3 while t4 still hits cache.
    let stale = CacheEntry::new("stale-source".into(), vec![]).check().unwrap();
    persistence::save(&storage, &task_namespace(&checked, &client), "t3", &stale)
        .await
        .unwrap();
    let mut partial = Prepared::new(
        &checked,
        &client,
        &storage,
        &scope,
        "红豆：当前候选",
        &current_world,
    )
    .await
    .unwrap();
    let partial_targets: Vec<_> = partial
        .take_requests()
        .into_iter()
        .map(|r| r.target)
        .collect();
    assert_eq!(
        partial_targets,
        vec![
            RequestTarget::Historical {
                turn_id: "t3".into(),
                history_index: 2,
            },
            RequestTarget::Candidate,
        ]
    );
}
