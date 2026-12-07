use super::support::{catalog, eligible};
use crate::common::RuntimeFixture;
use nekos::components::planning::background::BackgroundUpdate;
use nekos::components::planning::config::CheckedPlanningConfig;
use nekos::components::planning::config::file::PlanningConfigFile;
use nekos::components::planning::drama::events::{
    CharacterWish, EnvironmentGateVerdict, EnvironmentTriggerKind, FactReview, Hook,
    HookCandidate, HookStatus, RunningGag, RunningGagOrigin, RunningGagStatus, SelectedWish,
    TurnToneCategory, TurnToneVerdict, WishEvaluation, WishEvaluationVerdict, WishGateVerdict,
    WishGenerationOutput, WishStatus, WishSurfaceMode,
};
use nekos::components::planning::drama::{
    CounterpartSelectionConfig, DramaConfig, DramaState, InterventionAssessment,
    WishPartnerSelectionConfig,
};
use nekos::components::planning::output::WorldInputs;
use nekos::components::planning::proposals::{
    self, ProposalKind, ProposalRejection, RejectionRecord, RejectionScope,
};
use nekos::components::planning::state::PlanningState;
use nekos::components::planning::{
    Background, PlanningTask, Recognition, RecognitionResult, RepetitionView, WorldPlanningSession,
};
use serde_json::{Value, json};
use std::path::Path;

fn planning_settings_from(
    planning: nekos::components::planning::config::PlanningConfig,
    drama: DramaConfig,
) -> CheckedPlanningConfig {
    let chars = planning.characters.clone();
    CheckedPlanningConfig::new(planning, Some(drama.check(&chars).unwrap())).unwrap()
}

fn wish_session<'a>(
    settings: &'a CheckedPlanningConfig,
    drama: DramaState,
    foreground: Vec<String>,
    turns: u64,
    seed: &str,
) -> WorldPlanningSession<'a> {
    let mut state = PlanningState {
        drama: Some(drama),
        through_time: Some("2026-10-01T12:00:00Z".into()),
        ..Default::default()
    };
    state.background.foreground = foreground;
    WorldPlanningSession::new(
        nekos::components::planning::state::StoredPlanningState::new(state)
            .check()
            .unwrap(),
        settings,
        crate::planning_test_support::story_context(crate::planning_test_support::StoryFixture {
            session_id: "wish-session",
            player: "嘉祥",
            current_time: "2026-10-01T12:00:00Z",
            scene_context: "大家在店里客厅。",
            turns,
            set_last_turn_id: turns > 0,
            request_prefix: "wish-req",
            user_input: "继续聊会儿天",
            narrative: |n| format!("第{n}轮：大家在客厅休息。"),
        }),
        "今天天气真不错".into(),
        seed.into(),
    )
    .unwrap()
}

fn sample_wish(id: &str, owner: &str, partner: Option<&str>, origin_turn: usize) -> CharacterWish {
    CharacterWish {
        id: id.into(),
        owner: owner.into(),
        facet_id: "chocola_1".into(),
        preferred_partner: partner.map(str::to_owned),
        wish: "想拉大家一起试做草莓夹心曲奇".into(),
        origin_turn,
        status: WishStatus::Dormant,
        surfaced_turn: None,
        unperformed_attempts: 0,
        closed_reason: None,
    }
}

#[test]
fn wish_configs_are_explicit_validated_independent_and_version_gated() {
    let runtime_fixture = RuntimeFixture::new();
    let runtime_source = include_str!("../../runtime.toml");
    let planning_source = include_str!("../../planning.toml");

    let runtime = runtime_fixture
        .parse(runtime_source)
        .unwrap()
        .resolve(Path::new("runtime.toml"))
        .unwrap();
    assert!(runtime.planning().contains_key(&PlanningTask::WishGate));
    assert!(
        runtime
            .planning()
            .contains_key(&PlanningTask::WishGeneration)
    );

    // Obsolete planning version is rejected.
    let obsolete_planning = planning_source.replacen("version = 17", "version = 16", 1);
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &obsolete_planning,
            Path::new("."),
            &runtime_fixture
        )
        .is_err()
    );

    // Independent partner_selection never inherits intervention.counterpart_selection.
    let independent_uniform = planning_source.replacen(
        "[drama_designer.intervention.counterpart_selection]\nmode = \"core_partner_bias\"\npartner_pairs = [[\"巧克力\", \"香草\"], [\"红豆\", \"椰子\"], [\"枫\", \"桂\"]]\ninclude_player = true\ncore_share = 0.25",
        "[drama_designer.intervention.counterpart_selection]\nmode = \"uniform\"",
        1,
    );
    assert_ne!(independent_uniform, planning_source);
    let loaded = crate::common::config_with_source(
        "planning_config",
        &independent_uniform,
        Path::new("."),
        &runtime_fixture,
    )
    .unwrap();
    let drama = loaded.drama_designer.unwrap();
    assert!(matches!(
        drama.intervention().counterpart_selection,
        CounterpartSelectionConfig::Uniform {}
    ));
    assert!(matches!(
        drama.event_designer().wish.partner_selection,
        WishPartnerSelectionConfig::CorePartnerBias {
            include_player: true,
            allow_solo: true,
            ..
        }
    ));

    // Vice versa: wish.partner_selection = uniform while intervention stays core_partner_bias.
    let wish_uniform = planning_source.replacen(
        "[drama_designer.event_designer.wish.partner_selection]\nmode = \"core_partner_bias\"\npartner_pairs = [[\"巧克力\", \"香草\"], [\"红豆\", \"椰子\"], [\"枫\", \"桂\"]]\ninclude_player = true\ncore_share = 0.25\nallow_solo = true",
        "[drama_designer.event_designer.wish.partner_selection]\nmode = \"uniform\"\ninclude_player = false\nallow_solo = false",
        1,
    );
    assert_ne!(wish_uniform, planning_source);
    let loaded_wish_uniform = crate::common::config_with_source(
        "planning_config",
        &wish_uniform,
        Path::new("."),
        &runtime_fixture,
    )
    .unwrap();
    assert!(matches!(
        loaded_wish_uniform
            .drama_designer
            .unwrap()
            .event_designer()
            .wish
            .partner_selection,
        WishPartnerSelectionConfig::Uniform {
            include_player: false,
            allow_solo: false,
        }
    ));

    // Missing fields, unknown fields, and invalid bounds are rejected even when wish.enabled = false.
    let disabled_wish = planning_source.replace(
        "[drama_designer.event_designer.wish]\nenabled = true",
        "[drama_designer.event_designer.wish]\nenabled = false",
    );
    for bad in [
        planning_source.replace("target_pool_size = 3\n", ""),
        planning_source.replace("max_dormant_wishes = 4\n", ""),
        planning_source.replace("max_dormant_turns = 20\n", ""),
        planning_source.replace("max_unperformed_attempts = 2\n", ""),
        planning_source.replace("generation_cooldown_turns = 2\n", ""),
        planning_source.replace("surface_cooldown_turns = 2\n", ""),
        planning_source.replace("dedup_window = 12\n", ""),
        planning_source.replace("allow_solo = true\n", ""),
        planning_source.replace("target_pool_size = 3", "target_pool_size = 0"),
        planning_source.replace("max_dormant_wishes = 4", "max_dormant_wishes = 2"),
        planning_source.replace("max_dormant_turns = 20", "max_dormant_turns = 0"),
        planning_source.replace(
            "max_unperformed_attempts = 2",
            "max_unperformed_attempts = 0",
        ),
        planning_source.replace("dedup_window = 12", "dedup_window = 0"),
        disabled_wish.replace("target_pool_size = 3", "target_pool_size = 0"),
        disabled_wish.replace(
            "[drama_designer.event_designer.wish]\n",
            "[drama_designer.event_designer.wish]\nextra_key = true\n",
        ),
        planning_source.replace(
            "[\"枫\", \"桂\"]]\ninclude_player = true\ncore_share = 0.25\nallow_solo = true",
            "[\"枫\", \"未知人物\"]]\ninclude_player = true\ncore_share = 0.25\nallow_solo = true",
        ),
    ] {
        assert!(
            crate::common::config_with_source(
                "planning_config",
                &bad,
                Path::new("."),
                &runtime_fixture
            )
            .is_err(),
            "expected config rejection for mutated planning.toml"
        );
    }

    // Disabling wish skips roster partner checks and wish prompt/gate loading.
    let disabled_without_gate_prompt = disabled_wish
        .replace(
            "wish_gate = [\"prompts/nekopara-shared-sequence-guide.md\", \"prompts/planning/wish-gate.md\"]\n",
            "",
        )
        .replace("prompts/planning/wish-generation.md", "missing-wish.md")
        .replace(
            "[\"枫\", \"桂\"]]\ninclude_player = true\ncore_share = 0.25\nallow_solo = true",
            "[\"枫\", \"未知人物\"]]\ninclude_player = true\ncore_share = 0.25\nallow_solo = true",
        );
    assert!(
        crate::common::config_with_source(
            "planning_config",
            &disabled_without_gate_prompt,
            Path::new("."),
            &runtime_fixture
        )
        .is_ok()
    );

    // Missing wish_eligible in drama-facets.json is rejected.
    let mut facet_json: Vec<Value> =
        serde_json::from_str(include_str!("../../prompts/drama-facets.json")).unwrap();
    facet_json[0].as_object_mut().unwrap().remove("wish_eligible");
    let temp = tempfile::tempdir().unwrap();
    let bad_facets = temp.path().join("bad-facets.json");
    std::fs::write(&bad_facets, serde_json::to_string(&facet_json).unwrap()).unwrap();
    let with_bad_facets = planning_source.replace(
        "prompts/drama-facets.json",
        &bad_facets.display().to_string(),
    );
    assert!(PlanningConfigFile::parse(&with_bad_facets).and_then(|f| f.resolve_checked(Path::new("."))).is_err());
}

#[test]
fn wish_gate_and_generation_wire_contracts_enforce_invariants() {
    let valid_evals: WishGateVerdict = serde_json::from_value(json!({
        "evaluations": [
            { "id": "wish_1_1", "verdict": "act_now" },
            { "id": "wish_2_2", "verdict": "mention_ahead" },
            { "id": "wish_0_1", "verdict": "expired" },
            { "id": "wish_3_3", "verdict": "owner_offscreen" },
            { "id": "wish_4_4", "verdict": "busy_or_blocked" },
            { "id": "wish_5_5", "verdict": "premise_mismatch" }
        ]
    }))
    .unwrap();
    assert_eq!(valid_evals.eligible_wishes().len(), 2);
    assert_eq!(valid_evals.expired_wish_ids(), vec!["wish_0_1"]);

    let valid_empty: WishGateVerdict = serde_json::from_value(json!({
        "evaluations": [
            { "id": "wish_0_1", "verdict": "expired" }
        ]
    }))
    .unwrap();
    assert!(valid_empty.eligible_wishes().is_empty());
    assert_eq!(valid_empty.expired_wish_ids(), vec!["wish_0_1"]);

    for bad in [
        json!({"evaluations": [{"id": "w1", "verdict": "act_now"}, {"id": "w1", "verdict": "mention_ahead"}]}),
        json!({"evaluations": [{"id": "w1", "verdict": "act_now"}, {"id": "w1", "verdict": "expired"}]}),
        json!({"evaluations": [{"id": "", "verdict": "act_now"}]}),
        json!({"evaluations": [{"id": "   ", "verdict": "expired"}]}),
        json!({"evaluations": [{"id": "w1", "verdict": "unknown_verdict"}]}),
        json!({"eligible_wishes": [], "expired_wish_ids": []}),
        json!({"evaluations": [], "extra": 1}),
    ] {
        assert!(
            serde_json::from_value::<WishGateVerdict>(bad.clone()).is_err(),
            "expected WishGateVerdict error for {bad}"
        );
    }

    let ok_55: String = "字".repeat(55);
    let parsed = serde_json::from_value::<WishGenerationOutput>(json!({
        "wish": format!("  {ok_55}  ")
    }))
    .unwrap()
    .check()
    .unwrap();
    assert_eq!(parsed.wish(), ok_55);

    let too_long: String = "字".repeat(56);
    for bad in [
        json!({"wish": ""}),
        json!({"wish": "   "}),
        json!({"wish": too_long}),
        json!({"wish": "ok", "why_now": "legacy"}),
        json!({"wish": "ok", "extra": true}),
    ] {
        let checked = serde_json::from_value::<WishGenerationOutput>(bad.clone())
            .map_err(nekos::Error::from)
            .and_then(|raw| raw.check().map_err(nekos::Error::from));
        assert!(
            checked.is_err(),
            "expected WishGenerationOutput error for {bad}"
        );
    }
}

#[test]
fn wish_generation_plan_samples_deterministically_and_respects_eligibility_dedup_and_solo() {
    let runtime_fixture = RuntimeFixture::new();
    let mut cfg =
        crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let planning = cfg.planner.take().unwrap();
    let mut drama = cfg.drama_designer.take().unwrap().into_unchecked();
    drama.intervention_mut().counterpart_selection = CounterpartSelectionConfig::Uniform {};
    drama.event_designer_mut().wish.target_pool_size = 7;
    drama.event_designer_mut().wish.max_dormant_wishes = 8;
    drama.event_designer_mut().wish.generation_cooldown_turns = 2;
    drama.event_designer_mut().wish.dedup_window = 6;
    drama.event_designer_mut().wish.partner_selection = WishPartnerSelectionConfig::CorePartnerBias {
        partner_pairs: vec![["巧克力".into(), "香草".into()]],
        include_player: true,
        core_share: 0.25,
        allow_solo: true,
    };
    let settings = planning_settings_from(planning, drama);

    // 1. Deterministic sampling & exclusion of Dormant owners (while Realized/Expired do not block).
    let mut state = DramaState::default();
    for (idx, actor) in ["香草", "红豆", "椰子", "枫", "桂", "水无月时雨"]
        .iter()
        .enumerate()
    {
        state
            .creative
            .wishes
            .push(sample_wish(&format!("dormant-{idx}"), actor, None, 1));
    }
    let mut realized_chocola = sample_wish("realized-choc", "巧克力", Some("香草"), 1);
    realized_chocola.status = WishStatus::Realized;
    state.creative.wishes.push(realized_chocola);
    let mut expired_fraise = sample_wish("expired-fraise", "草莓", None, 1);
    expired_fraise.status = WishStatus::Expired;
    state.creative.wishes.push(expired_fraise);

    let session_a = wish_session(&settings, state.clone(), vec!["巧克力".into()], 2, "seed-1");
    let session_b = wish_session(&settings, state.clone(), vec!["巧克力".into()], 2, "seed-1");
    let plan_a = session_a.wish_generation_plan().unwrap().unwrap();
    let plan_b = session_b.wish_generation_plan().unwrap().unwrap();
    assert_eq!(plan_a.target, plan_b.target);
    assert!(matches!(plan_a.target.owner.as_str(), "巧克力" | "草莓"));
    // Full roster + player + None(Solo), regardless of small foreground!
    assert!(plan_a.seed_trace.partners.contains(&Some("嘉祥".into())));
    assert!(plan_a.seed_trace.partners.contains(&Some("枫".into())));
    assert!(plan_a.seed_trace.partners.contains(&None));
    // wish_eligible = false facets (e.g. maple_5, cinnamon_3, vanilla_humor) are excluded.
    let ineligible: std::collections::BTreeSet<&str> = settings
        .drama()
        .unwrap()
        .facets()
        .iter()
        .filter(|f| !f.wish_eligible)
        .map(|f| f.id.as_str())
        .collect();
    assert!(!ineligible.is_empty());
    assert!(
        plan_a
            .seed_trace
            .facets
            .iter()
            .all(|f| !ineligible.contains(f.as_str()))
    );
    // Input must not contain uncommitted current_input.
    let req_input: Value = serde_json::from_str(&plan_a.request.request.input.text()).unwrap();
    assert!(req_input.get("current_input").is_none());
    assert_eq!(req_input["target"]["owner"], plan_a.target.owner);
    assert!(!req_input["recent_wishes"].as_array().unwrap().is_empty());

    // 2. Recent wishes lower owner weight & facet weight.
    let mut heavy_state = DramaState::default();
    for i in 0..3 {
        let mut w = sample_wish(&format!("old-{i}"), "巧克力", None, i + 1);
        w.facet_id = plan_a.target.facet.id.clone();
        w.status = WishStatus::Realized;
        heavy_state.creative.wishes.push(w);
    }
    let heavy_session = wish_session(&settings, heavy_state, vec!["巧克力".into()], 4, "seed-1");
    let heavy_plan = heavy_session.wish_generation_plan().unwrap().unwrap();
    let choc_idx_base = plan_a
        .seed_trace
        .owners
        .iter()
        .position(|o| o == "巧克力")
        .unwrap();
    let choc_idx_heavy = heavy_plan
        .seed_trace
        .owners
        .iter()
        .position(|o| o == "巧克力")
        .unwrap();
    assert!(heavy_plan.seed_trace.owner_weights[choc_idx_heavy] < plan_a.seed_trace.owner_weights[choc_idx_base]);

    // 3. Generation cooldown and pool cap return None.
    let mut cd_state = DramaState::default();
    cd_state.creative.last_wish_generation_turn = Some(3);
    let cd_session = wish_session(&settings, cd_state, vec!["巧克力".into()], 3, "seed-1");
    assert!(cd_session.wish_generation_plan().unwrap().is_none());

    let mut full_state = DramaState::default();
    for (idx, actor) in ["巧克力", "香草", "红豆", "椰子", "枫", "桂", "水无月时雨"]
        .iter()
        .enumerate()
    {
        full_state
            .creative
            .wishes
            .push(sample_wish(&format!("cap-{idx}"), actor, None, 1));
    }
    let full_session = wish_session(&settings, full_state, vec!["巧克力".into()], 10, "seed-1");
    assert!(full_session.wish_generation_plan().unwrap().is_none());
}

#[test]
fn pending_wish_reserves_capacity_for_its_return() {
    let fixture = RuntimeFixture::new();
    let mut cfg = crate::common::load_config(Path::new("runtime.toml"), &fixture).unwrap();
    let mut drama = cfg.drama_designer.take().unwrap().into_unchecked();
    drama.event_designer_mut().wish.target_pool_size = 1;
    drama.event_designer_mut().wish.max_dormant_wishes = 1;
    let settings = planning_settings_from(cfg.planner.take().unwrap(), drama);

    let mut state = DramaState::default();
    let mut pending = sample_wish("pending", "巧克力", None, 1);
    pending.status = WishStatus::Surfaced;
    pending.surfaced_turn = Some(2);
    state.creative.selected_wish = Some(SelectedWish {
        wish_id: pending.id.clone(),
        surface_mode: WishSurfaceMode::ActNow,
    });
    state.creative.wishes.push(pending);
    let mut session = wish_session(&settings, state, vec!["巧克力".into()], 2, "seed");
    assert!(session.wish_generation_plan().unwrap().is_none());
    session
        .merge_prewarmed_wish(sample_wish("new", "香草", None, 3), None)
        .unwrap();
    let creative = &session.state().drama.as_ref().unwrap().creative;
    assert_eq!(creative.wishes.len(), 1);
    assert_eq!(creative.wishes[0].id, "pending");
    assert_eq!(creative.last_wish_generation_turn, None);

    let mut reconciled = creative.clone();
    reconciled
        .reconcile(
            &FactReview {
                wish_performed: Some(false),
                ..Default::default()
            },
            &[(2, "大家聊了天气")],
            "2026-10-01T12:10:00Z",
            3,
        )
        .unwrap();
    assert_eq!(reconciled.wishes.len(), 1);
    assert_eq!(reconciled.wishes[0].status, WishStatus::Dormant);
}

#[test]
fn wish_gate_skip_conditions_recognition_validation_and_foreground_checks() {
    let runtime_fixture = RuntimeFixture::new();
    let mut cfg =
        crate::common::load_config(Path::new("runtime.toml"), &runtime_fixture).unwrap();
    let planning = cfg.planner.take().unwrap();
    let mut drama = cfg.drama_designer.take().unwrap().into_unchecked();
    drama.event_designer_mut().environment.enabled = false;
    drama.event_designer_mut().reactive_comedy.enabled = false;
    drama.event_designer_mut().wish.turn_pressure = 12.0;
    drama.event_designer_mut().wish.probability_divisor = 12.0;
    let settings = planning_settings_from(planning, drama);

    // 1. Empty pool -> wish_gate_task() is None.
    let empty_session = wish_session(&settings, DramaState::default(), vec!["巧克力".into()], 1, "s");
    assert!(empty_session.wish_gate_task().unwrap().is_none());

    // 2. Active/pending RunningGag -> wish_gate_task() is None.
    let mut gag_state = DramaState::default();
    gag_state
        .creative
        .wishes
        .push(sample_wish("w1", "巧克力", Some("香草"), 1));
    gag_state.creative.running_gag = Some(RunningGag {
        id: "gag-1".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "梗".into(),
        actors: vec!["巧克力".into()],
        current_beat: 1,
        prior_beats: vec!["一".into()],
        status: RunningGagStatus::Active,
        source_turn: 1,
        pending_beat_review: false,
        pending_resolution: false,
        end_reason: None,
    });
    assert!(
        wish_session(&settings, gag_state, vec!["巧克力".into()], 2, "s")
            .wish_gate_task()
            .unwrap()
            .is_none()
    );

    // 3. Cooldown > 0 -> wish_gate_task() is None.
    let mut cd_state = DramaState::default();
    cd_state
        .creative
        .wishes
        .push(sample_wish("w1", "巧克力", Some("香草"), 1));
    cd_state.creative.wish_cooldown_remaining = 1;
    assert!(
        wish_session(&settings, cd_state, vec!["巧克力".into()], 2, "s")
            .wish_gate_task()
            .unwrap()
            .is_none()
    );

    // 3b. No dormant wish owner in foreground -> wish_gate_task() is None (local skip).
    let mut offscreen_state = DramaState::default();
    offscreen_state
        .creative
        .wishes
        .push(sample_wish("w1", "巧克力", Some("香草"), 1));
    assert!(
        wish_session(&settings, offscreen_state.clone(), vec![], 2, "s")
            .wish_gate_task()
            .unwrap()
            .is_none()
    );
    assert!(
        wish_session(&settings, offscreen_state, vec!["香草".into()], 2, "s")
            .wish_gate_task()
            .unwrap()
            .is_none()
    );

    // 4. Eligible pool -> wish_gate_task() is Some and hides facet_id / why_now.
    let mut ready_state = DramaState::default();
    ready_state
        .creative
        .wishes
        .push(sample_wish("w1", "巧克力", Some("香草"), 1));
    let mut realized = sample_wish("w-realized", "香草", None, 1);
    realized.status = WishStatus::Realized;
    ready_state.creative.wishes.push(realized);
    let session = wish_session(&settings, ready_state, vec!["巧克力".into()], 2, "s");
    let gate_req = session.wish_gate_task().unwrap().unwrap();
    let gate_input: Value = serde_json::from_str(&gate_req.request.input.text()).unwrap();
    let dormant = gate_input["dormant_wishes"].as_array().unwrap();
    assert_eq!(dormant.len(), 1);
    assert_eq!(dormant[0]["id"], "w1");
    assert!(dormant[0].get("facet_id").is_none());
    assert!(dormant[0].get("why_now").is_none());

    // 5. check_recognition rejects non-dormant, unknown, or omitted dormant IDs.
    let bg = session
        .check_background(Background::new(BackgroundUpdate {
            target_time: "2026-10-01T12:05:00Z".into(),
            foreground: settings.drama().unwrap().characters().to_vec(),
            visible: vec![],
            updates: vec![],
            offscreen_exits: vec![],
        }))
        .unwrap();
    for bad_verdict in [
        WishGateVerdict::new(vec![WishEvaluation {
            id: "w-realized".into(),
            verdict: WishEvaluationVerdict::ActNow,
        }])
        .unwrap(),
        WishGateVerdict::new(vec![WishEvaluation {
            id: "unknown-id".into(),
            verdict: WishEvaluationVerdict::Expired,
        }])
        .unwrap(),
        WishGateVerdict::new(vec![]).unwrap(),
    ] {
        assert!(
            session
                .check_recognition(Recognition::new(RecognitionResult::WishGate(bad_verdict)), &bg)
                .is_err()
        );
    }

    // 6. Foreground hard checks:
    //    - owner not in foreground -> filtered out
    //    - ActNow with off-screen NPC preferred_partner -> filtered out
    //    - ActNow with player preferred_partner when owner in foreground -> allowed
    //    - MentionAhead with off-screen NPC preferred_partner when owner in foreground -> allowed
    let checked_drama = settings.drama().unwrap();
    let all_chars = checked_drama.characters().to_vec();
    let base_assessment = InterventionAssessment {
        reviews: vec![],
        facts: FactReview::default(),
        activity_turns: vec![],
        required_actors: vec![],
        pending_requests: vec![],
        block_new_reason: None,
        eligibility: all_chars.iter().map(|a| eligible(a, true)).collect(),
    };
    let mut act_now_missing_partner_assessment = base_assessment.clone();
    // Only 巧克力 is in foreground (香草 is off-screen).
    for e in &mut act_now_missing_partner_assessment.eligibility {
        e.available = e.actor == "巧克力";
        e.present = e.actor == "巧克力";
    }

    let mut st = DramaState::default();
    st.creative
        .wishes
        .push(sample_wish("w-act-missing-partner", "巧克力", Some("香草"), 1));
    let (after_filtered, ()) = crate::planning_test_support::advance_with_gates(
        &st,
        &act_now_missing_partner_assessment,
        crate::planning_test_support::Boundary {
            config: checked_drama,
            player: "嘉祥",
            seed_material: "s",
            turn: 2,
            at: "2026-10-01T12:05:00Z",
            minutes: 5.0,
        },
        (
            None,
            None,
            Some(
                WishGateVerdict::new(vec![WishEvaluation {
                    id: "w-act-missing-partner".into(),
                    verdict: WishEvaluationVerdict::ActNow,
                }])
                .unwrap(),
            ),
        ),
        |_| (),
    )
    .unwrap();
    assert!(after_filtered.creative.selected_wish.is_none());
    assert_eq!(
        after_filtered.last_trace.as_ref().unwrap()["wish"]["skip"],
        "filtered_out_by_foreground"
    );

    // MentionAhead with off-screen NPC partner succeeds and also expires expired_wish_ids.
    let mut st_mention = DramaState::default();
    st_mention
        .creative
        .wishes
        .push(sample_wish("w-mention", "巧克力", Some("香草"), 1));
    st_mention
        .creative
        .wishes
        .push(sample_wish("w-expired", "红豆", None, 1));
    let (after_mention, ()) = crate::planning_test_support::advance_with_gates(
        &st_mention,
        &act_now_missing_partner_assessment,
        crate::planning_test_support::Boundary {
            config: checked_drama,
            player: "嘉祥",
            seed_material: "s",
            turn: 2,
            at: "2026-10-01T12:05:00Z",
            minutes: 5.0,
        },
        (
            None,
            None,
            Some(
                WishGateVerdict::new(vec![
                    WishEvaluation {
                        id: "w-mention".into(),
                        verdict: WishEvaluationVerdict::MentionAhead,
                    },
                    WishEvaluation {
                        id: "w-expired".into(),
                        verdict: WishEvaluationVerdict::Expired,
                    },
                ])
                .unwrap(),
            ),
        ),
        |_| (),
    )
    .unwrap();
    assert_eq!(
        after_mention.creative.selected_wish,
        Some(SelectedWish {
            wish_id: "w-mention".into(),
            surface_mode: WishSurfaceMode::MentionAhead,
        })
    );
    assert_eq!(
        after_mention
            .creative
            .wishes
            .iter()
            .find(|w| w.id == "w-expired")
            .unwrap()
            .status,
        WishStatus::Expired
    );

    // ActNow with preferred_partner = player succeeds when owner is in foreground.
    let mut st_player = DramaState::default();
    st_player
        .creative
        .wishes
        .push(sample_wish("w-player", "巧克力", Some("嘉祥"), 1));
    let (after_player, ()) = crate::planning_test_support::advance_with_gates(
        &st_player,
        &act_now_missing_partner_assessment,
        crate::planning_test_support::Boundary {
            config: checked_drama,
            player: "嘉祥",
            seed_material: "s",
            turn: 2,
            at: "2026-10-01T12:05:00Z",
            minutes: 5.0,
        },
        (
            None,
            None,
            Some(
                WishGateVerdict::new(vec![WishEvaluation {
                    id: "w-player".into(),
                    verdict: WishEvaluationVerdict::ActNow,
                }])
                .unwrap(),
            ),
        ),
        |_| (),
    )
    .unwrap();
    assert_eq!(
        after_player.creative.selected_wish,
        Some(SelectedWish {
            wish_id: "w-player".into(),
            surface_mode: WishSurfaceMode::ActNow,
        })
    );
}

#[test]
fn creative_target_priority_and_wish_pressure_cooldown_scheduling() {
    let mut c = catalog();
    *c.turn_pressure_mut() = 12.0;
    *c.probability_divisor_mut() = 12.0;
    c.event_designer_mut().environment.enabled = true;
    c.event_designer_mut().environment.entry_probability = 1.0;
    c.event_designer_mut().reactive_comedy.enabled = true;
    c.event_designer_mut().reactive_comedy.probability = 1.0;
    c.event_designer_mut().comedy_escalation.enabled = true;
    c.event_designer_mut().wish.enabled = true;
    c.event_designer_mut().wish.turn_pressure = 12.0;
    c.event_designer_mut().wish.minute_cap = 0.0;
    c.event_designer_mut().wish.probability_divisor = 12.0;

    let chars = ["巧克力", "香草", "红豆", "椰子", "枫", "桂", "水无月时雨", "草莓"];
    let checked = c.check(&chars.map(str::to_owned)).unwrap();
    let assessment = InterventionAssessment {
        reviews: vec![],
        facts: FactReview::default(),
        activity_turns: vec![],
        required_actors: vec![],
        pending_requests: vec![],
        block_new_reason: None,
        eligibility: chars.iter().map(|a| eligible(a, true)).collect(),
    };
    let wish_gate = Some(
        WishGateVerdict::new(vec![WishEvaluation {
            id: "w-prio".into(),
            verdict: WishEvaluationVerdict::ActNow,
        }])
        .unwrap(),
    );
    let boundary = crate::planning_test_support::Boundary {
        config: &checked,
        player: "嘉祥",
        seed_material: "prio-seed",
        turn: 2,
        at: "2026-10-01T12:05:00Z",
        minutes: 5.0,
    };

    // 1. Payoff > WishSurface (when ordinary draw is not in high-pressure preemption)
    let mut s_payoff = DramaState::default();
    s_payoff.cooldown_remaining = 1;
    s_payoff
        .creative
        .wishes
        .push(sample_wish("w-prio", "巧克力", Some("香草"), 1));
    s_payoff.creative.hooks.push(Hook {
        id: "hook-ready".into(),
        proposal: HookCandidate {
            detail: "detail".into(),
            existing_evidence: None,
            earliest_time: None,
        },
        status: HookStatus::Ready,
        evidence: vec![],
        ready_since: Some(1),
        payoff_miss_count: 0,
        payoff_backoff_until_turn: None,
        created_turn: 1,
        created_at: "2026-10-01T12:00:00Z".into(),
    });
    let (after_payoff, ()) = crate::planning_test_support::advance_with_gates(
        &s_payoff,
        &assessment,
        boundary,
        (None, None, wish_gate.clone()),
        |_| (),
    )
    .unwrap();
    assert!(after_payoff.creative.selected_wish.is_none());
    assert_eq!(
        after_payoff.last_trace.as_ref().unwrap()["wish"]["skip"],
        "ready_payoff_priority"
    );

    // 2. ComedyEscalation > WishSurface
    let mut s_esc = DramaState::default();
    s_esc
        .creative
        .wishes
        .push(sample_wish("w-prio", "巧克力", Some("香草"), 1));
    s_esc.creative.running_gag = Some(RunningGag {
        id: "gag-1".into(),
        origin: RunningGagOrigin::ReactiveComedy,
        premise: "gag".into(),
        actors: vec!["巧克力".into()],
        current_beat: 1,
        prior_beats: vec!["b1".into()],
        status: RunningGagStatus::Active,
        source_turn: 1,
        pending_beat_review: false,
        pending_resolution: false,
        end_reason: None,
    });
    let (after_esc, ()) = crate::planning_test_support::advance_with_gates(
        &s_esc,
        &assessment,
        boundary,
        (None, None, wish_gate.clone()),
        |_| (),
    )
    .unwrap();
    assert!(after_esc.creative.selected_wish.is_none());
    assert_eq!(
        after_esc.last_trace.as_ref().unwrap()["wish"]["skip"],
        "comedy_escalation_priority"
    );

    // 3. Environment > WishSurface
    let mut s_env = DramaState::default();
    s_env
        .creative
        .wishes
        .push(sample_wish("w-prio", "巧克力", Some("香草"), 1));
    let (after_env, ()) = crate::planning_test_support::advance_with_gates(
        &s_env,
        &assessment,
        boundary,
        (
            None,
            Some(EnvironmentGateVerdict {
                trigger_kind: EnvironmentTriggerKind::Entry,
            }),
            wish_gate.clone(),
        ),
        |_| (),
    )
    .unwrap();
    assert!(after_env.creative.selected_wish.is_none());
    assert_eq!(
        after_env.last_trace.as_ref().unwrap()["wish"]["skip"],
        "environment_priority"
    );

    // 4a. ReactiveComedy > WishSurface
    let mut s_react = DramaState::default();
    s_react.pressure = 3.5;
    s_react.cooldown_remaining = 1;
    s_react
        .creative
        .wishes
        .push(sample_wish("w-prio", "巧克力", Some("香草"), 1));
    let (after_react, ()) = crate::planning_test_support::advance_with_gates(
        &s_react,
        &assessment,
        boundary,
        (
            Some(TurnToneVerdict {
                tone_category: TurnToneCategory::Riffable,
            }),
            None,
            wish_gate.clone(),
        ),
        |_| (),
    )
    .unwrap();
    assert!(after_react.creative.selected_wish.is_none());
    assert_eq!(
        after_react.last_trace.as_ref().unwrap()["wish"]["skip"],
        "reactive_comedy_priority"
    );
    assert_eq!(
        after_react.last_trace.as_ref().unwrap()["skip"],
        "reactive comedy takes priority"
    );

    // 4a-bis. TurnTone deterministically blocks Environment & Wish on RomanticIntimacy / SeriousCoordination / LightBanter / Riffable,
    // while QuietComfort allows Wish without triggering ReactiveComedy.
    for blocking_tone in [
        TurnToneCategory::RomanticIntimacy,
        TurnToneCategory::SeriousCoordination,
        TurnToneCategory::LightBanter,
    ] {
        let mut s_tone = DramaState::default();
        s_tone.cooldown_remaining = 1;
        s_tone
            .creative
            .wishes
            .push(sample_wish("w-prio", "巧克力", Some("香草"), 1));
        let (after_tone, ()) = crate::planning_test_support::advance_with_gates(
            &s_tone,
            &assessment,
            boundary,
            (
                Some(TurnToneVerdict {
                    tone_category: blocking_tone,
                }),
                Some(EnvironmentGateVerdict {
                    trigger_kind: EnvironmentTriggerKind::Entry,
                }),
                wish_gate.clone(),
            ),
            |_| (),
        )
        .unwrap();
        assert!(after_tone.creative.selected_environment.is_none());
        assert!(after_tone.creative.selected_wish.is_none());
        let tr = after_tone.last_trace.as_ref().unwrap();
        assert_eq!(tr["environment"]["skip"], "turn_tone_blocked");
        assert_eq!(tr["wish"]["skip"], "turn_tone_blocked");
        assert_eq!(tr["reactive_comedy"]["skip"], "turn_tone_blocked");
        assert!(after_tone.creative.environment_pressure.abs() < f64::EPSILON);
        assert!(after_tone.creative.wish_pressure.abs() < f64::EPSILON);
    }

    // QuietComfort blocks ReactiveComedy but allows Wish to surface.
    let mut s_comfort = DramaState::default();
    s_comfort.cooldown_remaining = 1;
    s_comfort
        .creative
        .wishes
        .push(sample_wish("w-prio", "巧克力", Some("香草"), 1));
    let (after_comfort, ()) = crate::planning_test_support::advance_with_gates(
        &s_comfort,
        &assessment,
        boundary,
        (
            Some(TurnToneVerdict {
                tone_category: TurnToneCategory::QuietComfort,
            }),
            None,
            wish_gate.clone(),
        ),
        |_| (),
    )
    .unwrap();
    assert!(after_comfort.creative.selected_wish.is_some());
    assert_eq!(
        after_comfort.last_trace.as_ref().unwrap()["reactive_comedy"]["skip"],
        "turn_tone_blocked"
    );

    // 4b. WishSurface > Ordinary Direction (skips draw_ordinary, preserves ordinary pressure/cooldown)
    let mut s_wish = DramaState::default();
    s_wish.pressure = 3.5;
    s_wish.cooldown_remaining = 1;
    s_wish
        .creative
        .wishes
        .push(sample_wish("w-prio", "巧克力", Some("香草"), 1));
    let (after_wish, ()) = crate::planning_test_support::advance_with_gates(
        &s_wish,
        &assessment,
        boundary,
        (None, None, wish_gate.clone()),
        |_| (),
    )
    .unwrap();
    assert_eq!(
        after_wish.creative.selected_wish,
        Some(SelectedWish {
            wish_id: "w-prio".into(),
            surface_mode: WishSurfaceMode::ActNow,
        })
    );
    assert!(after_wish.directions.is_empty());
    assert!((after_wish.pressure - 3.5).abs() < f64::EPSILON);
    assert_eq!(after_wish.cooldown_remaining, 1);
    assert_eq!(
        after_wish.last_trace.as_ref().unwrap()["skip"],
        "character wish takes priority"
    );

    // 5. Cooldown decrements without adding pressure; failed probability roll adds pressure.
    let mut s_cd = DramaState::default();
    s_cd.creative.wish_cooldown_remaining = 2;
    s_cd.creative.wish_pressure = 1.5;
    s_cd.creative
        .wishes
        .push(sample_wish("w-prio", "巧克力", Some("香草"), 1));
    let (after_cd, ()) = crate::planning_test_support::advance_with_gates(
        &s_cd,
        &assessment,
        boundary,
        (None, None, wish_gate),
        |_| (),
    )
    .unwrap();
    assert_eq!(after_cd.creative.wish_cooldown_remaining, 1);
    assert!((after_cd.creative.wish_pressure - 1.5).abs() < f64::EPSILON);
    assert_eq!(
        after_cd.last_trace.as_ref().unwrap()["wish"]["skip"],
        "wish_cooldown"
    );
}

#[test]
fn wish_projection_catalog_rejection_and_t1_reconciliation() {
    // 1. WritingView, ReviewView, OptionsWorldView, ProposalCatalog & RepetitionView.
    let mut drama = DramaState::default();
    let mut wish = sample_wish("wish_3_1", "巧克力", Some("香草"), 2);
    wish.status = WishStatus::Surfaced;
    wish.surfaced_turn = Some(3);
    drama.creative.wishes.push(wish);
    drama.creative.selected_wish = Some(SelectedWish {
        wish_id: "wish_3_1".into(),
        surface_mode: WishSurfaceMode::ActNow,
    });

    let world = PlanningState {
        drama: Some(drama.clone()),
        ..Default::default()
    };
    let inputs = WorldInputs::from_background(BackgroundUpdate {
        target_time: "2026-10-01T12:05:00Z".into(),
        foreground: vec!["巧克力".into(), "香草".into()],
        updates: vec![],
        visible: vec![],
        offscreen_exits: vec![],
    });
    let wish_contracts: nekos::components::planning::drama::events::WishWriterContracts =
        serde_json::from_str(include_str!("../../prompts/planning/wish-writer-contracts.json"))
            .unwrap();
    let writer_contracts = nekos::components::planning::WriterContracts {
        drama: None,
        environment: None,
        wish: Some(wish_contracts),
        relationship: None,
    };
    let writing_json = serde_json::to_value(
        inputs
            .writing_view(Some(&world), 3, &writer_contracts)
            .unwrap(),
    )
    .unwrap();
    let w_prop = &writing_json["wish_proposal"];
    assert_eq!(w_prop["owner"], "巧克力");
    assert_eq!(w_prop["preferred_partner"], "香草");
    assert_eq!(w_prop["surface_mode"], "act_now");
    assert!(w_prop.get("id").is_none());
    assert!(w_prop.get("facet_id").is_none());
    assert!(w_prop.get("why_now").is_none());

    let review_json = serde_json::to_value(world.review_view(3, &[])).unwrap();
    assert!(review_json.get("wish_proposal").is_none());

    let options_json = serde_json::to_string(&world.options_view()).unwrap();
    assert!(!options_json.contains("wish_3_1"));
    assert!(!options_json.contains("草莓夹心曲奇"));

    let catalog_items = proposals::catalog(&drama, 3);
    assert_eq!(catalog_items.len(), 1);
    assert_eq!(catalog_items[0].reference, "wish:wish_3_1:turn-3");
    assert_eq!(catalog_items[0].kind(), ProposalKind::Wish);
    let feedback_json = serde_json::to_value(proposals::review_feedback_view(
        &catalog_items,
        &drama.creative.proposal_rejections,
        Some(&world),
        3,
    ))
    .unwrap();
    let r_prop = &feedback_json["proposal_catalog"][0]["content"];
    assert_eq!(r_prop["owner"], "巧克力");
    assert_eq!(r_prop["preferred_partner"], "香草");
    assert_eq!(r_prop["surface_mode"], "act_now");
    assert!(r_prop.get("id").is_none());
    assert!(r_prop.get("facet_id").is_none());
    assert!(r_prop.get("why_now").is_none());
    assert!(r_prop.get("contract").is_none());
    let rep_view = RepetitionView {
        writing: world.repetition_writing_view(3),
        proposals: catalog_items
            .iter()
            .map(proposals::Proposal::reference_view)
            .collect(),
        active_running_gag: None,
    };
    assert_eq!(
        rep_view.pending_opening_references(),
        vec!["wish:wish_3_1:turn-3"]
    );

    // 2. CurrentProposal rejection returns wish to Dormant; FuturePlan rejection marks Expired.
    let mut current_rej_state = drama.clone();
    current_rej_state.reject_proposals(
        &[RejectionRecord {
            turn: 3,
            sources: vec!["audit".into()],
            rejection: ProposalRejection {
                proposal_ref: "wish:wish_3_1:turn-3".into(),
                scope: RejectionScope::CurrentProposal,
                faulty_premise: "此时正在招呼客人".into(),
                basis: "前文刚来客人".into(),
            },
            original: catalog_items[0].clone(),
        }],
        &[3, 6, 12],
    );
    assert!(current_rej_state.creative.selected_wish.is_none());
    assert_eq!(
        current_rej_state.creative.wishes[0].status,
        WishStatus::Dormant
    );
    assert!(current_rej_state.creative.wishes[0].surfaced_turn.is_none());

    let mut future_rej_state = drama.clone();
    future_rej_state.reject_proposals(
        &[RejectionRecord {
            turn: 3,
            sources: vec!["audit".into()],
            rejection: ProposalRejection {
                proposal_ref: "wish:wish_3_1:turn-3".into(),
                scope: RejectionScope::FuturePlan {
                    impact: "模具早已送人".into(),
                },
                faulty_premise: "模具并不在店内".into(),
                basis: "第1轮已写模具送出".into(),
            },
            original: catalog_items[0].clone(),
        }],
        &[3, 6, 12],
    );
    assert!(future_rej_state.creative.selected_wish.is_none());
    assert_eq!(
        future_rej_state.creative.wishes[0].status,
        WishStatus::Expired
    );
    assert!(future_rej_state.creative.wishes[0].closed_reason.is_some());

    // 3. T+1 reconciliation: missing wish_performed fails; true -> Realized + cooldown; false -> Dormant -> Expired at max_unperformed_attempts.
    let mut creative_t1 = drama.creative.clone();
    creative_t1.wish_pressure = 8.0;
    assert!(
        creative_t1
            .clone()
            .reconcile_with(
                &FactReview {
                    wish_performed: None,
                    ..Default::default()
                },
                &[(3, "text")],
                "2026-10-01T12:10:00Z",
                4,
                5,
                2,
                8,
            )
            .is_err()
    );

    let mut realized = creative_t1.clone();
    realized
        .reconcile_with(
            &FactReview {
                wish_performed: Some(true),
                ..Default::default()
            },
            &[(3, "text")],
            "2026-10-01T12:10:00Z",
            4,
            5,
            2,
            8,
        )
        .unwrap();
    assert!(realized.selected_wish.is_none());
    assert_eq!(realized.wishes[0].status, WishStatus::Realized);
    assert!(realized.wish_pressure.abs() < f64::EPSILON);
    assert_eq!(realized.wish_cooldown_remaining, 2);

    // Providing wish_performed = Some(...) when selected_wish is None fails.
    assert!(
        realized
            .clone()
            .reconcile_with(
                &FactReview {
                    wish_performed: Some(true),
                    ..Default::default()
                },
                &[(4, "text")],
                "2026-10-01T12:15:00Z",
                5,
                5,
                2,
                8,
            )
            .is_err()
    );

    // False on attempt 1 (< 2) returns to Dormant without resetting pressure; attempt 2 (>= 2) expires.
    let mut unperf_1 = creative_t1;
    unperf_1
        .reconcile_with(
            &FactReview {
                wish_performed: Some(false),
                ..Default::default()
            },
            &[(3, "text")],
            "2026-10-01T12:10:00Z",
            4,
            5,
            2,
            8,
        )
        .unwrap();
    assert_eq!(unperf_1.wishes[0].status, WishStatus::Dormant);
    assert_eq!(unperf_1.wishes[0].unperformed_attempts, 1);
    assert!((unperf_1.wish_pressure - 8.0).abs() < f64::EPSILON);
    assert_eq!(unperf_1.wish_cooldown_remaining, 0);

    let mut unperf_2 = unperf_1;
    unperf_2.wishes[0].status = WishStatus::Surfaced;
    unperf_2.wishes[0].surfaced_turn = Some(4);
    unperf_2.selected_wish = Some(SelectedWish {
        wish_id: "wish_3_1".into(),
        surface_mode: WishSurfaceMode::ActNow,
    });
    unperf_2
        .reconcile_with(
            &FactReview {
                wish_performed: Some(false),
                ..Default::default()
            },
            &[(4, "text")],
            "2026-10-01T12:15:00Z",
            5,
            5,
            2,
            8,
        )
        .unwrap();
    assert_eq!(unperf_2.wishes[0].status, WishStatus::Expired);
    assert_eq!(unperf_2.wishes[0].unperformed_attempts, 2);

    // 4. max_dormant_turns expires aged Dormant wish during advance.
    let mut cfg =
        crate::common::load_config(Path::new("runtime.toml"), &RuntimeFixture::new()).unwrap();
    let mut dcfg = cfg.drama_designer.take().unwrap().into_unchecked();
    dcfg.event_designer_mut().wish.max_dormant_turns = 5;
    let chars = cfg.planner.take().unwrap().characters.clone();
    let checked = dcfg.check(&chars).unwrap();
    let mut aged_state = DramaState::default();
    aged_state
        .creative
        .wishes
        .push(sample_wish("w-aged", "巧克力", None, 1));
    let assessment = InterventionAssessment {
        reviews: vec![],
        facts: FactReview::default(),
        activity_turns: vec![],
        required_actors: vec![],
        pending_requests: vec![],
        block_new_reason: None,
        eligibility: chars.iter().map(|a| eligible(a, true)).collect(),
    };
    let (after_age, ()) = crate::planning_test_support::advance_with_gates(
        &aged_state,
        &assessment,
        crate::planning_test_support::Boundary {
            config: &checked,
            player: "嘉祥",
            seed_material: "age",
            turn: 6,
            at: "2026-10-01T12:20:00Z",
            minutes: 5.0,
        },
        (None, None, None),
        |_| (),
    )
    .unwrap();
    assert_eq!(after_age.creative.wishes[0].status, WishStatus::Expired);
}
