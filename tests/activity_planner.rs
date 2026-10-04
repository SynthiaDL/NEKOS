use nekos::{
    activities::*,
    activity_planner::*,
    runtime_types::{ContextDraft, Session},
};

fn at(hour: u8) -> String {
    format!("2026-09-06T{hour:02}:00:00+09:00")
}

#[test]
fn v10_single_endpoint_call_atomic_retry_and_private_writer_view() {
    use nekos::background::*;
    use nekos::drama::DiversityConfig;
    let mut c = intervention_config();
    c.intervention.as_mut().unwrap().diversity = Some(DiversityConfig::default());
    c.turn_pressure = 12.0;
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context(6),
        "两小时后".into(),
        "seed".into(),
    )
    .unwrap();
    m.configure_drama(c.clone()).unwrap();
    let request = m.request().unwrap().unwrap();
    assert!(request.contains("background-v10"));
    assert!(!request.contains("next_check_at"));
    assert!(!request.contains("ordinary_life"));
    let assessment = intervention_view().drama_v2.unwrap();
    let mut result:PlannerOutput=serde_json::from_value(serde_json::json!({"background_pipeline":BackgroundOutput {
        background: BackgroundUpdate {target_time:at(8),foreground:vec!["香草".into()],updates:vec![],visible:vec![]},
        drama:Some(assessment),appearances:vec![]
    }})).unwrap();
    // Incomplete endpoint is rejected without advancing state/pressure/call count.
    assert!(m.accept(&result).is_err());
    assert_eq!(m.request().unwrap().unwrap(), request);
    result
        .background_pipeline
        .as_mut()
        .unwrap()
        .background
        .updates
        .push(BackgroundAction {
            actor: "巧克力".into(),
            location: "厨房".into(),
            action: "PRIVATE 正在为自己的新点心挑配料".into(),
        });
    let mut retry = m.clone();
    assert!(m.accept(&result).unwrap().is_empty());
    retry.accept(&result).unwrap();
    assert_eq!(
        serde_json::to_value(&m.state).unwrap(),
        serde_json::to_value(&retry.state).unwrap()
    );
    assert!(m.request().unwrap().is_none());
    assert!(m.state.draws.is_empty());
    assert!(m.state.activities.is_empty());
    assert_eq!(m.state.drama_v2.as_ref().unwrap().history.len(), 1);
    let writer = m.writer_input().unwrap();
    assert!(writer.contains("drama_directions"));
    assert!(!writer.contains("PRIVATE"));
    assert!(!writer.contains("diversity_weights"));
    assert!(!writer.contains("foreground_candidates"));

    let legacy = ActivityState {
        background: None,
        ..Default::default()
    };
    let mut old =
        PlannerMachine::new_bounded(legacy, catalog(), context(6), String::new(), "s".into())
            .unwrap();
    assert!(old.configure_drama(c).is_err());
}

#[test]
fn v10_disabled_drama_still_authors_background_without_focus() {
    use nekos::drama::DiversityConfig;
    let mut c = intervention_config();
    c.enabled = false;
    c.intervention.as_mut().unwrap().diversity = Some(DiversityConfig::default());
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context(6),
        String::new(),
        "s".into(),
    )
    .unwrap();
    m.configure_drama(c).unwrap();
    let output: PlannerOutput = serde_json::from_value(serde_json::json!({"background_pipeline":{
        "background":{"target_time":at(6),"foreground":["香草","巧克力"],"updates":[],"visible":[]},
        "drama":null,"appearances":[]
    }}))
    .unwrap();
    m.accept(&output).unwrap();
    assert!(m.state.drama_v2.is_none());
    assert!(m.selected_foreground().is_none());
    assert!(m.request().unwrap().is_none());
}

fn drama_config() -> nekos::drama::DramaConfig {
    let mut c = nekos::prompt_config::PromptConfig::load(std::path::Path::new("prompts.toml"))
        .unwrap()
        .drama_designer
        .unwrap();
    let actors = catalog().characters;
    for f in &mut c.facets {
        f.characters.retain(|a| actors.contains(a));
    }
    c.facets.retain(|f| !f.characters.is_empty());
    c.turn_pressure = 10.0;
    c.intervention = None;
    c.probability_divisor = 10.0;
    c.max_probability = 1.0;
    c
}

fn drama_view() -> WriterView {
    let mut v = view(6);
    v.response_obligations = vec!["先回应嘉祥对巧克力的提问".into()];
    v.drama = Some(nekos::drama::Assessment {
        review: None,
        eligibility: catalog()
            .characters
            .iter()
            .map(|a| nekos::drama::Eligibility {
                actor: a.clone(),
                available: a == "香草",
                perception_basis: "同处卧室，可短暂回应".into(),
                exclusions: vec![],
            })
            .collect(),
        block_new_reason: None,
    });
    v
}

fn intervention_config() -> nekos::drama::DramaConfig {
    let mut c = drama_config();
    c.intervention = Some(nekos::drama::InterventionConfig::default());
    c
}

fn intervention_view() -> WriterView {
    use nekos::drama::{InterventionAssessment, Mode, ModeEligibility};
    let mut v = drama_view();
    let old = v.drama.take().unwrap();
    v.drama_v2 = Some(InterventionAssessment {
        metrics: None,
        reviews: vec![],
        eligibility: old.eligibility,
        modes: [
            Mode::Branch,
            Mode::Insert,
            Mode::Interrupt,
            Mode::NaturalTransition,
        ]
        .map(|mode| ModeEligibility {
            mode,
            available: mode != Mode::NaturalTransition,
            exclusion_reason: (mode == Mode::NaturalTransition)
                .then(|| "unresolved player choice".into()),
        })
        .to_vec(),
        block_new_reason: None,
    });
    v
}

#[test]
fn v9_one_update_writer_privacy_direct_reply_and_disabled_compatibility() {
    let state = ActivityState {
        through_time: Some(at(6)),
        activities: vec![activity("巧克力", "c", 9), activity("香草", "v", 9)],
        ..Default::default()
    };
    for enabled in [true, false] {
        let mut c = intervention_config();
        c.enabled = enabled;
        let mut m = PlannerMachine::new_bounded(
            state.clone(),
            catalog(),
            context(6),
            "巧克力？".into(),
            "seed".into(),
        )
        .unwrap();
        m.configure_drama(c).unwrap();
        let request: serde_json::Value =
            serde_json::from_str(&m.request().unwrap().unwrap()).unwrap();
        assert_eq!(request["drama_designer"]["metrics_ready"], false);
        assert_eq!(
            request["drama_designer"]["metric_window"],
            serde_json::json!([])
        );
        assert_eq!(
            request["drama_designer"]["config"]["intervention"]["window"],
            8
        );
        let mut o = output(Phase::Update, 6, vec![], &[]);
        o.target_time = Some(at(6));
        o.view = Some(intervention_view());
        if !enabled {
            o.view.as_mut().unwrap().drama_v2 = None;
        }
        m.accept(&o).unwrap();
        assert!(m.request().unwrap().is_none());
        let input = m.writer_input().unwrap();
        for excluded in [
            "mostly_repeating",
            "filtered_eligibility",
            "mode_weights",
            "metrics",
            "foreground_candidates",
            "selected_foreground",
            "pressure",
        ] {
            assert!(!input.contains(excluded), "{excluded}");
        }
        assert!(input.contains("先回应嘉祥对巧克力"));
        assert!(m.state.drama.is_none());
        assert!(m.selected_foreground().is_none());
        if enabled {
            assert_eq!(m.state.drama_v2.as_ref().unwrap().history.len(), 1);
            assert!(input.contains("new_direction"));
        } else {
            assert!(m.state.drama_v2.is_none());
        }
    }
    let mut legacy = state;
    legacy.drama_v2 = None;
    let mut m =
        PlannerMachine::new_bounded(legacy, catalog(), context(6), String::new(), "s".into())
            .unwrap();
    assert!(m.configure_drama(intervention_config()).is_err());
}

#[test]
fn v9_jump_samples_only_at_final_view() {
    let state = ActivityState {
        through_time: Some(at(6)),
        activities: vec![activity("巧克力", "c", 7), activity("香草", "v", 7)],
        ..Default::default()
    };
    let mut m =
        PlannerMachine::new_bounded(state, catalog(), context(6), "两小时后".into(), "s".into())
            .unwrap();
    m.configure_drama(intervention_config()).unwrap();
    let mut update = output(Phase::Update, 6, vec![], &[]);
    update.target_time = Some(at(8));
    m.accept(&update).unwrap();
    assert!(m.state.drama_v2.as_ref().unwrap().history.is_empty());
    m.accept(&output(
        Phase::Tick,
        7,
        vec![activity("巧克力", "c", 9), activity("香草", "v", 9)],
        &[],
    ))
    .unwrap();
    assert!(m.state.drama_v2.as_ref().unwrap().history.is_empty());
    let mut arrival = output(Phase::Arrive, 8, vec![], &[]);
    let mut view = intervention_view();
    view.current_time = at(8);
    arrival.view = Some(view);
    m.accept(&arrival).unwrap();
    let state = m.state.drama_v2.as_ref().unwrap();
    assert_eq!(state.history.len(), 1);
    assert_eq!(state.last_trace.as_ref().unwrap()["increment"], 16.0);
}

#[test]
fn v9_metric_window_only_last_eight_committed_narratives_and_fingerprint() {
    use nekos::runtime_types::{ArchivedTurn, TranscriptTurn};
    let mut context = context(6);
    context.transcript = (1..=12)
        .map(|n| TranscriptTurn {
            turn: ArchivedTurn {
                id: format!("turn-{n}"),
                session_id: context.session.id.clone(),
                parent_turn_id: None,
                request_id: format!("r{n}"),
                turn_sequence: n,
                user_input: "old input".into(),
                end_time: at(6),
            },
            narrative: format!("committed-{n}"),
        })
        .collect();
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context,
        "UNCOMMITTED".into(),
        "s".into(),
    )
    .unwrap();
    let mut c = intervention_config();
    m.configure_drama(c.clone()).unwrap();
    let first = m.request().unwrap().unwrap();
    let request: serde_json::Value = serde_json::from_str(&first).unwrap();
    let window = &request["drama_designer"]["metric_window"];
    assert_eq!(window.as_array().unwrap().len(), 8);
    assert_eq!(window[0]["turn"], 5);
    assert_eq!(window[7]["turn"], 12);
    assert!(!window.to_string().contains("UNCOMMITTED"));
    assert_eq!(request["drama_designer"]["metrics_ready"], true);
    c.intervention.as_mut().unwrap().cooldown_turns = 3;
    m.configure_drama(c).unwrap();
    assert_ne!(m.request().unwrap().unwrap(), first);
}

#[test]
fn v8_final_view_draws_once_without_legacy_focus_and_keeps_direct_reply() {
    let state = ActivityState {
        through_time: Some(at(6)),
        activities: vec![activity("巧克力", "c", 9), activity("香草", "v", 9)],
        ..ActivityState::default()
    };
    let mut m = PlannerMachine::new_bounded(
        state,
        catalog(),
        context(6),
        "巧克力？".into(),
        "seed".into(),
    )
    .unwrap();
    m.configure_drama(drama_config()).unwrap();
    let request: serde_json::Value = serde_json::from_str(&m.request().unwrap().unwrap()).unwrap();
    assert!(request.get("focus_policy").is_none());
    let mut o = output(Phase::Update, 6, vec![], &[]);
    o.target_time = Some(at(6));
    o.view = Some(drama_view());
    m.accept(&o).unwrap();
    assert!(m.request().unwrap().is_none());
    assert!(m.state.focus_history.is_empty());
    assert_eq!(m.state.drama.as_ref().unwrap().history.len(), 1);
    let input = m.writer_input().unwrap();
    assert!(!input.contains("selected_foreground"));
    assert!(!input.contains("foreground_candidates"));
    assert!(!input.contains("actor_weights"));
    assert!(input.contains("先回应嘉祥对巧克力"));
    assert!(input.contains("drama_combination"));
}

#[test]
fn disabled_v8_does_not_restore_legacy_focus_and_old_state_is_rejected() {
    let state = ActivityState {
        through_time: Some(at(6)),
        activities: vec![activity("巧克力", "c", 9), activity("香草", "v", 9)],
        ..ActivityState::default()
    };
    let mut legacy = state.clone();
    legacy.drama = None;
    let mut m =
        PlannerMachine::new_bounded(legacy, catalog(), context(6), String::new(), "s".into())
            .unwrap();
    assert!(m.configure_drama(drama_config()).is_err());
    let mut config = drama_config();
    config.enabled = false;
    let mut m =
        PlannerMachine::new_bounded(state, catalog(), context(6), String::new(), "s".into())
            .unwrap();
    m.configure_drama(config).unwrap();
    let mut o = output(Phase::Update, 6, vec![], &[]);
    o.target_time = Some(at(6));
    o.view = Some(view(6));
    m.accept(&o).unwrap();
    assert!(m.state.drama.is_none());
    assert!(m.selected_foreground().is_none());
    assert!(!m.writer_input().unwrap().contains("selected_foreground"));
}

#[test]
fn v8_registers_writer_started_activity_only_with_committed_quote() {
    use nekos::runtime_types::{ArchivedTurn, TranscriptTurn};
    let state = ActivityState {
        through_time: Some(at(6)),
        activities: vec![activity("巧克力", "c", 9), activity("香草", "v", 9)],
        ..ActivityState::default()
    };
    let mut ctx = context(6);
    ctx.transcript.push(TranscriptTurn {
        turn: ArchivedTurn {
            id: "t1".into(),
            session_id: "s".into(),
            parent_turn_id: None,
            request_id: "r".into(),
            turn_sequence: 1,
            user_input: String::new(),
            end_time: at(6),
        },
        narrative: "香草放下早餐，开始玩球。".into(),
    });
    let mut m =
        PlannerMachine::new_bounded(state, catalog(), ctx, String::new(), "s".into()).unwrap();
    m.configure_drama(drama_config()).unwrap();
    let mut old = activity("香草", "v", 9);
    old.status = ActivityStatus::Interrupted;
    let mut new = activity("香草", "play", 9);
    new.goal = "玩球".into();
    new.phase = "玩球".into();
    let mut o = output(Phase::Update, 6, vec![old, new], &[]);
    o.target_time = Some(at(6));
    o.view = Some(drama_view());
    assert!(m.accept(&o).is_err());
    assert_eq!(m.state.activities.len(), 2);
    o.observed_activities = vec![ObservedActivity {
        activity_id: "play".into(),
        turn: 1,
        quote: "不存在的内容".into(),
    }];
    assert!(m.accept(&o).is_err());
    o.observed_activities[0].quote = "香草放下早餐，开始玩球。".into();
    m.accept(&o).unwrap();
    assert_eq!(m.state.activities.len(), 3);
    assert!(m.state.draws.is_empty());
}

#[test]
fn v8_jump_only_allocates_at_final_arrival() {
    let state = ActivityState {
        through_time: Some(at(6)),
        activities: vec![activity("巧克力", "c", 7), activity("香草", "v", 7)],
        ..ActivityState::default()
    };
    let mut m =
        PlannerMachine::new_bounded(state, catalog(), context(6), "两小时后".into(), "s".into())
            .unwrap();
    m.configure_drama(drama_config()).unwrap();
    let mut update = output(Phase::Update, 6, vec![], &[]);
    update.target_time = Some(at(8));
    m.accept(&update).unwrap();
    assert!(m.state.drama.as_ref().unwrap().current.is_none());
    let mut c = activity("巧克力", "c", 9);
    let mut v = activity("香草", "v", 9);
    c.phase = "已醒，休息".into();
    v.phase = "已醒，休息".into();
    m.accept(&output(Phase::Tick, 7, vec![c, v], &[])).unwrap();
    assert!(m.state.drama.as_ref().unwrap().history.is_empty());
    assert_eq!(*m.phase(), Phase::Arrive);
    let mut arrival = output(Phase::Arrive, 8, vec![], &[]);
    let mut final_view = drama_view();
    final_view.current_time = at(8);
    arrival.view = Some(final_view);
    m.accept(&arrival).unwrap();
    let state = m.state.drama.as_ref().unwrap();
    assert_eq!(state.history.len(), 1);
    assert_eq!(
        state.last_trace.as_ref().unwrap()["pressure"],
        serde_json::json!(16.0)
    );
}

fn view(hour: u8) -> WriterView {
    WriterView {
        drama_v2: None,
        drama: None,
        current_time: at(hour),
        visible_activities: vec![],
        visible_event_ids: vec![],
        opportunities: vec![],
        player_boundary: "不代写玩家".into(),
        response_obligations: vec![],
        foreground_candidates: vec![],
    }
}

#[test]
fn normal_update_advances_short_offscreen_phase_before_old_checkpoint_without_redraw() {
    use rand::SeedableRng;
    let now = "2026-09-06T06:03:00+09:00".to_owned();
    let c = catalog();
    let draw = c
        .draw(
            "巧克力",
            &["ordinary_life".into()],
            "existing-draw".into(),
            &mut rand::rngs::StdRng::seed_from_u64(1),
        )
        .unwrap();
    let mut chocola = activity("巧克力", "fetch-and-play", 7);
    chocola.goal = "取球后去向阳处玩".into();
    chocola.phase = "准备从附近柜子取球".into();
    chocola.participants[0].draw_id = Some(draw.id.clone());
    let vanilla = activity("香草", "rest", 9);
    let state = ActivityState {
        through_time: Some(at(6)),
        activities: vec![chocola.clone(), vanilla.clone()],
        draws: vec![draw.clone()],
        ..ActivityState::default()
    };
    let mut ctx = context(6);
    ctx.current_time = now.clone();
    ctx.scene_context = "嘉祥在向阳处揉香草，巧克力的毛线球在附近柜子".into();
    let mut m =
        PlannerMachine::new_bounded(state, c, ctx, "继续揉香草".into(), "s".into()).unwrap();
    let request: serde_json::Value = serde_json::from_str(&m.request().unwrap().unwrap()).unwrap();
    assert_eq!(
        request["phase_progress"]["elapsed_seconds_since_settlement"],
        180
    );
    assert_eq!(
        request["phase_progress"]["ongoing_activities"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        request["phase_progress"]["ongoing_activities"][0]["checkpoint_due"],
        false
    );

    chocola.phase = "已拿到球，走到向阳处开始玩".into();
    chocola.location = "向阳处".into();
    chocola.next_check_at = "2026-09-06T06:20:00+09:00".into();
    let mut update = output(Phase::Update, 6, vec![chocola], &[]);
    update.target_time = Some(now.clone());
    update.delta.as_mut().unwrap().at = now.clone();
    let mut scene = view(6);
    scene.current_time = now;
    scene.visible_activities.push(VisibleActivity {
        activity_id: "fetch-and-play".into(),
        observation: "巧克力拿球来到向阳处".into(),
        perception_basis: "已走到嘉祥近旁，可以看见她和球".into(),
    });
    update.view = Some(scene);
    assert!(m.accept(&update).unwrap().is_empty());
    assert!(m.request().unwrap().is_none()); // one update, no plan/tick/view calls
    assert_eq!(m.state.draws, vec![draw]);
    assert_eq!(m.state.activities[0].id, "fetch-and-play");
    assert_eq!(m.state.activities[1], vanilla); // unchanged rest need not advance or redraw
    assert!(m.selected_foreground().is_none());
    assert!(m.writer_input().unwrap().contains("巧克力拿球来到向阳处"));
}

fn foreground(actor: &str, id: &str) -> ForegroundCandidate {
    ForegroundCandidate {
        actor: actor.into(),
        targets: vec![],
        activity_id: Some(id.into()),
        intent: "亲自试出未知事物".into(),
        appraisal: "这值得自己试一次".into(),
        action: "从旁观转为亲自尝试".into(),
        topology_change: "评论者变为尝试者".into(),
        perception_basis: "同处现场并已看见".into(),
    }
}

#[test]
fn focus_penalty_targets_initiative_and_repeated_pairings() {
    let candidate = foreground("香草", "v");
    let baseline = focus_weight(&[], &candidate);
    let other = vec![FocusAllocation {
        actor: "巧克力".into(),
        targets: vec![],
    }];
    assert_eq!(focus_weight(&other, &candidate), baseline);
    let same = vec![FocusAllocation {
        actor: "香草".into(),
        targets: vec![],
    }];
    assert!(focus_weight(&same, &candidate) < baseline);
    let mut changed = candidate.clone();
    changed.targets = vec!["巧克力".into()];
    assert!(focus_weight(&same, &changed) > focus_weight(&same, &candidate));
    assert!(focus_weight(&vec![same[0].clone(); 6], &candidate) > 0);
}

#[test]
fn focus_selection_is_replayable_keeps_replies_and_hands_off_intentions() {
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context(6),
        "问巧克力".into(),
        "seed".into(),
    )
    .unwrap();
    let mut update = output(
        Phase::Update,
        6,
        vec![activity("香草", "v", 7), activity("巧克力", "c", 8)],
        &[],
    );
    update.target_time = Some(at(6));
    let mut scene = view(6);
    scene.response_obligations = vec!["巧克力先回答玩家".into()];
    scene.foreground_candidates = vec![foreground("香草", "v"), foreground("巧克力", "c")];
    update.view = Some(scene);
    let mut replay = m.clone();
    m.accept(&update).unwrap();
    replay.accept(&update).unwrap();
    assert_eq!(m.writer_input().unwrap(), replay.writer_input().unwrap());
    assert_eq!(m.state.focus_history.len(), 1);
    let input = m.writer_input().unwrap();
    let json: serde_json::Value = serde_json::from_str(input.lines().last().unwrap()).unwrap();
    assert_eq!(json["view"]["response_obligations"][0], "巧克力先回答玩家");
    assert!(json["view"].get("foreground_candidates").is_none());
    assert!(json["selected_foreground"].is_object());
    assert_eq!(json["author_only_intentions"].as_array().unwrap().len(), 1);
    let saved: ActivityState =
        serde_json::from_str(&serde_json::to_string(&m.state).unwrap()).unwrap();
    assert_eq!(saved.focus_history, m.state.focus_history);
}

#[test]
fn invalid_focus_is_atomic_and_does_not_consume_allocation() {
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context(6),
        String::new(),
        "s".into(),
    )
    .unwrap();
    let mut update = output(
        Phase::Update,
        6,
        vec![activity("香草", "v", 7), activity("巧克力", "c", 8)],
        &[],
    );
    update.target_time = Some(at(6));
    let mut scene = view(6);
    scene.foreground_candidates = vec![foreground("香草", "c")]; // wrong participant
    update.view = Some(scene);
    let before = m.state.clone();
    assert!(m.accept(&update).is_err());
    assert_eq!(m.state, before);
    update.view.as_mut().unwrap().foreground_candidates.clear();
    m.accept(&update).unwrap();
    assert!(m.state.focus_history.is_empty());
    assert!(m.selected_foreground().is_none());
}

#[test]
fn focus_history_is_bounded_without_forcing_a_different_actor() {
    let state = ActivityState {
        focus_history: vec![
            FocusAllocation {
                actor: "香草".into(),
                targets: vec![]
            };
            6
        ],
        ..ActivityState::default()
    };
    let mut m =
        PlannerMachine::new_bounded(state, catalog(), context(6), String::new(), "s".into())
            .unwrap();
    let mut update = output(
        Phase::Update,
        6,
        vec![activity("香草", "v", 7), activity("巧克力", "c", 8)],
        &[],
    );
    update.target_time = Some(at(6));
    let mut scene = view(6);
    scene.foreground_candidates = vec![foreground("香草", "v")];
    update.view = Some(scene);
    m.accept(&update).unwrap();
    assert_eq!(m.state.focus_history.len(), 6);
    assert_eq!(m.selected_foreground().unwrap().actor, "香草");
}

#[test]
fn bounded_normal_turn_finishes_in_one_update() {
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context(6),
        String::new(),
        "s".into(),
    )
    .unwrap();
    let mut update = output(
        Phase::Update,
        6,
        vec![activity("香草", "v", 7), activity("巧克力", "c", 8)],
        &[],
    );
    update.target_time = Some(at(6));
    update.view = Some(view(6));
    m.accept(&update).unwrap();
    assert!(m.request().unwrap().is_none());
}

#[test]
fn bounded_jump_without_checkpoints_finishes_in_arrive_with_view() {
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context(6),
        "一小时后".into(),
        "s".into(),
    )
    .unwrap();
    let mut update = output(
        Phase::Update,
        6,
        vec![activity("香草", "v", 9), activity("巧克力", "c", 9)],
        &[],
    );
    update.target_time = Some(at(7));
    m.accept(&update).unwrap();
    assert_eq!(*m.phase(), Phase::Arrive);
    let mut arrive = output(Phase::Arrive, 7, vec![], &[]);
    arrive.view = Some(view(7));
    m.accept(&arrive).unwrap();
    assert!(m.request().unwrap().is_none());
}

#[test]
fn bounded_update_handles_overdue_state_without_separate_catchup_calls() {
    let state = ActivityState {
        through_time: Some(at(6)),
        activities: vec![activity("香草", "v", 7), activity("巧克力", "c", 9)],
        ..ActivityState::default()
    };
    let mut m =
        PlannerMachine::new_bounded(state, catalog(), context(8), String::new(), "s".into())
            .unwrap();
    assert_eq!(*m.phase(), Phase::Update);
    let mut a = m.state.activities[0].clone();
    a.next_check_at = at(9);
    let mut update = output(Phase::Update, 8, vec![a], &[]);
    update.target_time = Some(at(8));
    update.view = Some(view(8));
    m.accept(&update).unwrap();
    assert!(m.request().unwrap().is_none());
}

#[test]
fn bounded_normal_draw_finishes_with_plan_view() {
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context(6),
        String::new(),
        "s".into(),
    )
    .unwrap();
    let mut update = output(
        Phase::Update,
        6,
        vec![activity("巧克力", "c", 8)],
        &["香草"],
    );
    update.target_time = Some(at(6));
    let draws = m.accept(&update).unwrap();
    assert_eq!(*m.phase(), Phase::Plan);
    let mut a = activity("香草", "v", 7);
    a.participants[0].draw_id = Some(draws[0].id.clone());
    let mut plan = output(Phase::Plan, 6, vec![a], &[]);
    assert!(m.accept(&plan).is_err()); // final view is mandatory
    plan.view = Some(view(6));
    m.accept(&plan).unwrap();
    assert!(m.request().unwrap().is_none());
}

#[test]
fn bounded_waiting_ticks_stop_at_global_budget_and_settle() {
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context(6),
        "晚上".into(),
        "s".into(),
    )
    .unwrap();
    let mut a = activity("香草", "v", 7);
    a.player_dependency = Some("等待嘉祥回应".into());
    let mut update = output(Phase::Update, 6, vec![a, activity("巧克力", "c", 23)], &[]);
    update.target_time = Some(at(22));
    m.accept(&update).unwrap();
    for hour in 7..14 {
        assert_eq!(*m.phase(), Phase::Tick);
        let mut a = m.state.activities[0].clone();
        a.next_check_at = at(hour + 1);
        m.accept(&output(Phase::Tick, hour, vec![a], &[])).unwrap();
    }
    assert_eq!(*m.phase(), Phase::Settle);
    let mut a = m.state.activities[0].clone();
    a.next_check_at = at(23);
    a.status = ActivityStatus::Completed;
    let mut settle = output(Phase::Settle, 22, vec![a], &[]);
    settle.view = Some(view(22));
    assert!(m.accept(&settle).is_err()); // time alone cannot supply player consent
    settle.delta.as_mut().unwrap().changes[0].activity.status = ActivityStatus::Waiting;
    m.accept(&settle).unwrap();
    assert!(m.request().unwrap().is_none());
    assert!(m.state.draws.is_empty());
}

#[test]
fn bounded_actor_limit_settles_without_third_draw_or_stretching_last_activity() {
    let mut m = PlannerMachine::new_bounded(
        ActivityState::default(),
        catalog(),
        context(6),
        "晚上".into(),
        "s".into(),
    )
    .unwrap();
    let mut update = output(
        Phase::Update,
        6,
        vec![activity("香草", "v", 7), activity("巧克力", "c", 23)],
        &[],
    );
    update.target_time = Some(at(22));
    m.accept(&update).unwrap();
    for hour in 7..10 {
        let mut old = m
            .state
            .activities
            .iter()
            .find(|a| a.status.ongoing() && a.participants[0].actor == "香草")
            .unwrap()
            .clone();
        old.status = ActivityStatus::Completed;
        let draws = m
            .accept(&output(Phase::Tick, hour, vec![old], &["香草"]))
            .unwrap();
        if hour == 9 {
            assert!(draws.is_empty());
            break;
        }
        let mut a = activity("香草", &format!("v-{hour}"), hour + 1);
        a.started_at = at(hour);
        a.participants[0].draw_id = Some(draws[0].id.clone());
        m.accept(&output(Phase::Plan, hour, vec![a], &[])).unwrap();
    }
    assert_eq!(m.state.draws.len(), 2);
    assert_eq!(*m.phase(), Phase::Settle);
    let mut background = activity("香草", "background", 23);
    background.started_at = at(22);
    background.goal = "休息日晚间的普通休息；中间生活未详细展开".into();
    let mut settle = output(Phase::Settle, 22, vec![background], &[]);
    settle.view = Some(view(22));
    m.accept(&settle).unwrap();
    assert!(m.request().unwrap().is_none());
    assert_eq!(m.state.draws.len(), 2);
    assert_eq!(
        m.state
            .activities
            .iter()
            .filter(|a| a.status == ActivityStatus::Completed)
            .count(),
        3
    );
}
fn catalog() -> ActivityCatalog {
    ActivityCatalog {
        version: 1,
        characters: vec!["香草".into(), "巧克力".into()],
        motives: vec![Motive {
            id: "ordinary_life".into(),
            characters: vec![],
            weight: 1,
            description: "普通生活".into(),
            eligibility: "始终允许".into(),
        }],
    }
}
fn context(hour: u8) -> ContextDraft {
    ContextDraft {
        session: Session {
            id: "s".into(),
            player_character: "嘉祥".into(),
            scene_id: None,
            parent_session_id: None,
            parent_session_last_turn_id: None,
            last_turn_id: None,
            context_revision: 0,
        },
        current_time: at(hour),
        scene_context: "两只猫在卧室睡觉".into(),
        character_canon: String::new(),
        transcript: vec![],
    }
}
fn activity(actor: &str, id: &str, due: u8) -> Activity {
    Activity {
        id: id.into(),
        participants: vec![Participation {
            actor: actor.into(),
            draw_id: None,
            released_at: None,
        }],
        status: ActivityStatus::Active,
        location: "卧室".into(),
        goal: "休息".into(),
        phase: "睡觉".into(),
        started_at: at(6),
        next_check_at: at(due),
        completion_condition: "醒来".into(),
        interruption_condition: "被唤醒".into(),
        player_dependency: None,
        continuation: "醒后自行活动".into(),
    }
}
fn output(phase: Phase, hour: u8, actions: Vec<Activity>, free: &[&str]) -> PlannerOutput {
    PlannerOutput {
        background_pipeline: None,
        observed_activities: vec![],
        phase,
        reason: "按当前事实推进".into(),
        target_time: None,
        delta: Some(ActivityDelta {
            at: at(hour),
            changes: actions
                .into_iter()
                .map(|activity| ActivityChange {
                    activity,
                    reason: "状态变化".into(),
                })
                .collect(),
            events: vec![],
        }),
        eligibility: free
            .iter()
            .map(|actor| Eligibility {
                actor: (*actor).into(),
                motive_ids: vec!["ordinary_life".into()],
                reason: "空闲".into(),
            })
            .collect(),
        view: None,
    }
}

#[test]
fn time_jump_wakes_one_npc_and_plans_offscreen_activity_without_waking_everyone() {
    let mut m = PlannerMachine::new(
        ActivityState::default(),
        catalog(),
        context(6),
        "两小时后".into(),
        "seed".into(),
    )
    .unwrap();
    let mut initial = output(
        Phase::Reconcile,
        6,
        vec![activity("香草", "v", 7), activity("巧克力", "c", 8)],
        &[],
    );
    initial.target_time = Some(at(8));
    m.accept(&initial).unwrap();
    assert_eq!(*m.phase(), Phase::Tick);
    let request: serde_json::Value = serde_json::from_str(&m.request().unwrap().unwrap()).unwrap();
    assert_eq!(request["at"], at(7));
    assert_eq!(request["current_input"], ""); // cannot use future player actions
    let mut woke = m.state.activities[0].clone();
    woke.status = ActivityStatus::Completed;
    let mut tick = output(Phase::Tick, 7, vec![woke], &["香草"]);
    tick.delta.as_mut().unwrap().events.push(WorldEvent {
        id: "wake".into(),
        at: at(7),
        activity_id: Some("v".into()),
        fact: "香草醒来".into(),
        known_by: vec!["香草".into()],
        observable_cue: None,
    });
    let draws = m.accept(&tick).unwrap();
    assert_eq!(draws.len(), 1);
    assert_eq!(*m.phase(), Phase::Plan);
    let mut breakfast = activity("香草", "breakfast", 9);
    breakfast.started_at = at(7);
    breakfast.goal = "自己找早餐".into();
    breakfast.location = "厨房".into();
    breakfast.participants[0].draw_id = Some(draws[0].id.clone());
    m.accept(&output(Phase::Plan, 7, vec![breakfast], &[]))
        .unwrap();
    let mut sleeping = m.state.activities[1].clone();
    sleeping.next_check_at = at(9); // Chocola still asleep after the two-hour jump
    m.accept(&output(Phase::Tick, 8, vec![sleeping], &[]))
        .unwrap();
    assert_eq!(*m.phase(), Phase::Arrive);
    m.accept(&output(Phase::Arrive, 8, vec![], &[])).unwrap();
    let mut view = output(Phase::View, 8, vec![], &[]);
    view.delta = None;
    view.view = Some(WriterView {
        drama_v2: None,
        drama: None,
        current_time: at(8),
        visible_activities: vec![VisibleActivity {
            activity_id: "c".into(),
            observation: "巧克力还在睡".into(),
            perception_basis: "同处卧室".into(),
        }],
        visible_event_ids: vec![],
        opportunities: vec![],
        player_boundary: "不代写嘉祥".into(),
        response_obligations: vec![],
        foreground_candidates: vec![],
    });
    m.accept(&view).unwrap();
    assert!(m.request().unwrap().is_none());
    assert!(!m.writer_input().unwrap().contains("香草"));
    assert!(m.authoritative_input().unwrap().contains("自己找早餐"));
    assert_eq!(m.state.draws.len(), 1);
}

#[test]
fn invalid_phase_or_unconsumed_draw_does_not_mutate_machine() {
    let mut m = PlannerMachine::new(
        ActivityState::default(),
        catalog(),
        context(6),
        String::new(),
        "seed".into(),
    )
    .unwrap();
    let mut initial = output(Phase::Reconcile, 6, vec![], &["香草", "巧克力"]);
    initial.target_time = Some(at(6));
    m.accept(&initial).unwrap();
    let before = m.state.clone();
    assert!(m.accept(&output(Phase::Plan, 6, vec![], &[])).is_err());
    assert_eq!(m.state, before);
    assert_eq!(*m.phase(), Phase::Plan);
}

#[test]
fn same_boundary_draws_are_deterministic_and_player_is_not_sampled() {
    let mut c = context(6);
    c.session.player_character = "香草".into();
    let mut a = PlannerMachine::new(
        ActivityState::default(),
        catalog(),
        c.clone(),
        String::new(),
        "seed".into(),
    )
    .unwrap();
    let mut b = PlannerMachine::new(
        ActivityState::default(),
        catalog(),
        c,
        String::new(),
        "seed".into(),
    )
    .unwrap();
    let mut initial = output(Phase::Reconcile, 6, vec![], &["巧克力"]);
    initial.target_time = Some(at(6));
    assert_eq!(a.accept(&initial).unwrap(), b.accept(&initial).unwrap());
    assert_eq!(a.state.draws.len(), 1);
    assert_eq!(a.state.draws[0].actor, "巧克力");
}

#[test]
fn overdue_offscreen_checkpoints_are_caught_up_before_current_input() {
    let mut state = ActivityState {
        through_time: Some(at(6)),
        ..ActivityState::default()
    };
    state.activities.push(activity("香草", "v", 7));
    state.activities.push(activity("巧克力", "c", 10));
    let mut m = PlannerMachine::new(
        state,
        catalog(),
        context(8),
        "嘉祥喊香草".into(),
        "seed".into(),
    )
    .unwrap();
    assert_eq!(*m.phase(), Phase::Tick);
    let mut sleep = m.state.activities[0].clone();
    sleep.next_check_at = at(9);
    m.accept(&output(Phase::Tick, 7, vec![sleep], &[])).unwrap();
    assert_eq!(*m.phase(), Phase::Reconcile);
}

#[test]
fn tick_cannot_complete_player_dependent_invitation() {
    let mut state = ActivityState {
        through_time: Some(at(6)),
        ..ActivityState::default()
    };
    let mut waiting = activity("香草", "waiting", 7);
    waiting.status = ActivityStatus::Waiting;
    waiting.player_dependency = Some("嘉祥接受邀请".into());
    state.activities = vec![waiting.clone(), activity("巧克力", "c", 10)];
    let mut m =
        PlannerMachine::new(state, catalog(), context(8), String::new(), "seed".into()).unwrap();
    waiting.status = ActivityStatus::Completed;
    assert!(
        m.accept(&output(Phase::Tick, 7, vec![waiting], &["香草"]))
            .is_err()
    );
}
